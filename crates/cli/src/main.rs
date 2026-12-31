mod data;
mod mask;
mod report;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use std::{env, fs, io, thread};

use collection::{Environment, Values, Variable, load_collection, load_environment};
use engine::{Cookies, Tls};
use runner::{JUMP_LIMIT, Job, Keychain, RunState};

use mask::Mask;
use report::{Entry, Totals};

const USAGE: &str = "Usage: tern run <collection> [folder or request] [options]

Options:
  --env <name>             Use this environment.
  --env-file <file>        Use the environment in this file.
  --env-var <NAME=value>   Replace one environment variable. Can be used more than once.
  --tags <a,b>             Run only the requests with one of these tags.
  --exclude-tags <a,b>     Do not run the requests with one of these tags.
  --tests-only             Run only the requests with a test or an assertion.
  --iteration-count <n>    Run the requests this number of times.
  --csv-file-path <file>   Run the requests one time for each row of this file.
  --json-file-path <file>  Run the requests one time for each item of this file.
  --bail                   Stop after the first failure.
  --delay <ms>             Wait between requests.
  --cacert <file>          Trust the CA certificates in this PEM file.
  --insecure               Do not check TLS certificates.
  --disable-cookies        Do not store and send cookies.
  --reporter-junit <file>  Write a JUnit report.
  --reporter-json <file>   Write a JSON report.
  -h, --help               Show this text.
  --version                Show the version.

Exit codes: 0 all pass, 1 a request, script, assertion or test fails,
2 the arguments or the collection are not valid.";

#[derive(Default)]
struct Args {
    collection: String,
    scope: Option<String>,
    env: Option<String>,
    env_file: Option<String>,
    tags: Vec<String>,
    exclude_tags: Vec<String>,
    tests_only: bool,
    iterations: Option<usize>,
    data: Option<(String, bool)>,
    env_vars: Vec<(String, String)>,
    bail: bool,
    delay: Duration,
    tls: Tls,
    disable_cookies: bool,
    junit: Option<String>,
    json: Option<String>,
}

fn parse(mut words: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    let mut places = Vec::new();
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            if places.len() == 2 {
                return Err(format!("Unknown argument: {word}"));
            }
            places.push(word);
            continue;
        }
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) => (flag.to_string(), Some(value.to_string())),
            None => (word, None),
        };
        if ["--bail", "--insecure", "--disable-cookies", "--tests-only"].contains(&flag.as_str()) {
            if inline.is_some() {
                return Err(format!("{flag} takes no value."));
            }
            args.bail |= flag == "--bail";
            args.tls.insecure |= flag == "--insecure";
            args.disable_cookies |= flag == "--disable-cookies";
            args.tests_only |= flag == "--tests-only";
            continue;
        }
        if ![
            "--env",
            "--env-file",
            "--env-var",
            "--tags",
            "--exclude-tags",
            "--iteration-count",
            "--csv-file-path",
            "--json-file-path",
            "--delay",
            "--cacert",
            "--reporter-junit",
            "--reporter-json",
        ]
        .contains(&flag.as_str())
        {
            return Err(format!("Unknown argument: {flag}"));
        }
        let value = inline
            .or_else(|| words.next())
            .ok_or_else(|| format!("{flag} needs a value."))?;
        match flag.as_str() {
            "--env" => args.env = Some(value),
            "--env-file" => args.env_file = Some(value),
            "--tags" => args.tags.extend(tags(&value)),
            "--exclude-tags" => args.exclude_tags.extend(tags(&value)),
            "--iteration-count" => {
                let count = value.parse().ok().filter(|count| *count > 0);
                args.iterations = Some(count.ok_or("--iteration-count needs a number above 0.")?);
            }
            "--csv-file-path" | "--json-file-path" => {
                if args.data.is_some() {
                    return Err("Use only one data file.".into());
                }
                args.data = Some((value, flag == "--csv-file-path"));
            }
            "--env-var" => {
                let (name, value) = value.split_once('=').ok_or("--env-var needs NAME=value.")?;
                args.env_vars.push((name.into(), value.into()));
            }
            "--delay" => {
                let ms = value
                    .parse()
                    .map_err(|_| "--delay needs a number of milliseconds.")?;
                args.delay = Duration::from_millis(ms);
            }
            "--cacert" => args.tls.ca_certificate = Some(value.into()),
            "--reporter-junit" => args.junit = Some(value),
            _ => args.json = Some(value),
        }
    }
    let mut places = places.into_iter();
    args.collection = places.next().ok_or(USAGE)?;
    args.scope = places.next();
    Ok(args)
}

fn tags(value: &str) -> impl Iterator<Item = String> {
    let tags = value.split(',').map(str::trim);
    tags.filter(|tag| !tag.is_empty()).map(String::from)
}

impl Args {
    fn selects(&self, job: &Job) -> bool {
        let has = |tags: &[String]| tags.iter().any(|tag| job.tags.contains(tag));
        (self.tags.is_empty() || has(&self.tags))
            && !has(&self.exclude_tags)
            && (job.has_tests || !self.tests_only)
    }

    fn rows(&self) -> Result<Vec<Values>, String> {
        match &self.data {
            Some((path, is_csv)) => data::rows(path, *is_csv),
            None => Ok(vec![Values::new(); self.iterations.unwrap_or(1)]),
        }
    }
}

fn find_scope(root: &Path, scope: Option<&str>) -> Result<PathBuf, String> {
    let Some(scope) = scope else {
        return Ok(root.to_path_buf());
    };
    [root.join(scope), PathBuf::from(scope)]
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .find(|path| path.starts_with(root))
        .ok_or_else(|| format!("{scope} is not in the collection."))
}

fn environment(
    collection: &mut collection::Collection,
    name: Option<&str>,
    file: Option<Environment>,
    replaced: Vec<(String, String)>,
) -> Result<(Environment, Option<String>), String> {
    let mut environment = Environment {
        name: String::new(),
        variables: Vec::new(),
        path: PathBuf::new(),
        other: Default::default(),
    };
    let mut warning = None;
    if let Some(name) = name {
        let (chain, broken) = collection.environment_chain(name);
        if chain.is_empty() {
            return Err(format!("The collection has no environment \"{name}\"."));
        }
        collection.environments = chain.into_iter().cloned().collect();
        environment = collection.resolved_environment(name).unwrap_or(environment);
        warning = broken;
    }
    let has_file = file.is_some();
    collection.environments.extend(file);
    let mut variables: Vec<Variable> = Vec::new();
    for (name, value) in replaced {
        let same = |v: &Variable| v.name.as_deref() == Some(name.as_str());
        let mut known = environment.variables.iter();
        let mut all = collection.environments.iter().flat_map(|e| &e.variables);
        let secret = known.find(|v| same(v)).or_else(|| all.find(|v| same(v)));
        let secret = secret.and_then(|v| v.secret);
        variables.retain(|v| !same(v));
        for environment in &mut collection.environments {
            environment.variables.retain(|v| !same(v));
        }
        variables.push(Variable {
            secret,
            name: Some(name),
            value: Some(value.into()),
            disabled: None,
            other: Default::default(),
        });
    }
    collection.load_secrets(&Keychain);
    let file = has_file.then(|| collection.environments.pop()).flatten();
    if let Some(name) = name {
        environment = collection.resolved_environment(name).unwrap_or(environment);
    }
    if let Some(file) = file {
        let own = environment.variables.clone();
        let is_new = |v: &Variable| own.iter().all(|other| other.name != v.name);
        let more = file.variables.into_iter().filter(is_new);
        environment.variables.extend(more);
        if environment.name.is_empty() {
            environment.name = file.name;
        }
    }
    environment.variables.extend(variables);
    Ok((environment, warning))
}

fn say(text: &str) {
    let _ = writeln!(io::stdout(), "{text}");
}

fn show(entry: &Entry) {
    let time = entry
        .duration
        .map(|d| format!(" ({} ms)", d.as_millis()))
        .unwrap_or_default();
    say(&format!("{}: {}{time}", entry.label, entry.status));
    for line in &entry.console {
        say(&format!("  {}: {}", line.level.word(), line.text));
    }
    for test in &entry.tests {
        match &test.failure {
            None => say(&format!("  ✓ {}", test.name)),
            Some(message) => say(&format!("  ✗ {}. {message}", test.name)),
        }
    }
}

fn write(path: Option<String>, text: impl Fn() -> String) -> Result<(), String> {
    match path {
        Some(path) => fs::write(&path, text()).map_err(|e| format!("Could not write {path}: {e}")),
        None => Ok(()),
    }
}

fn run(args: Args) -> Result<bool, String> {
    let root = Path::new(&args.collection)
        .canonicalize()
        .map_err(|e| format!("Could not open {}: {e}", args.collection))?;
    let mut collection = load_collection(&root).map_err(|e| e.to_string())?;
    if !collection.errors.is_empty() {
        let errors: Vec<String> = collection.errors.iter().map(|e| e.to_string()).collect();
        return Err(errors.join("\n"));
    }
    let scope = find_scope(&root, args.scope.as_deref())?;
    let rows = args.rows()?;
    let file = args.env_file.as_deref().map(Path::new);
    let file = file.map(load_environment).transpose();
    let file = file.map_err(|e| e.to_string())?;
    let replaced = args.env_vars.clone();
    let (environment, warning) = environment(&mut collection, args.env.as_deref(), file, replaced)?;
    if let Some(warning) = warning {
        say(&format!("warning: {warning}"));
    }
    let mut mask = Mask::new(&environment);
    let mut jobs = runner::jobs(&collection, &scope, Some(&environment), &Default::default());
    jobs.retain(|job| args.selects(job));
    if jobs.is_empty() {
        return Err("No requests to run.".into());
    }
    let cookies = (!args.disable_cookies).then(Cookies::default);
    jobs.iter_mut()
        .for_each(|job| job.set_network(&args.tls, cookies.as_ref()));
    let mut state = RunState {
        in_command: true,
        iterations: rows.len(),
        ..Default::default()
    };
    let mut entries: Vec<Entry> = Vec::new();
    let total = rows.len();
    for (iteration, row) in rows.into_iter().enumerate() {
        state.start_iteration(iteration, row);
        let mut next = Some(0);
        let mut stop = false;
        while let Some(index) = next {
            let job = &jobs[index];
            if !entries.is_empty() {
                thread::sleep(args.delay);
            }
            let label = match total {
                1 => job.label.clone(),
                _ => format!("[{}/{total}] {}", iteration + 1, job.label),
            };
            let warning = runner::unused_message(job.unused());
            let result = runner::run_job(job, &root, &mut state);
            mask.add_changes(&state.changes.environment);
            let flow = result.as_ref().map(|outcome| outcome.flow.clone());
            let flow = flow.unwrap_or_default();
            let step = runner::next_job(&jobs, index, &flow, &mut state);
            let entry = Entry::new(label, result, &mask);
            show(&entry);
            for warning in [warning, step.warning].into_iter().flatten() {
                say(&format!("  warning: {}", mask.apply(&warning)));
            }
            stop = flow.stop || (args.bail && entry.failed()) || state.jumps > JUMP_LIMIT;
            next = step.index.filter(|_| !stop);
            entries.push(entry);
        }
        if stop {
            break;
        }
    }
    let totals = Totals::new(&entries);
    say(&totals.to_string());
    write(args.junit, || report::junit(&entries))?;
    write(args.json, || report::json(&entries, &totals))?;
    Ok(totals.failed == 0 && totals.passed > 0 && state.jumps <= JUMP_LIMIT)
}

fn main() -> ExitCode {
    let words: Vec<String> = env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    if words.iter().any(|word| word == "-h" || word == "--help") {
        say(USAGE);
        return ExitCode::SUCCESS;
    }
    let mut words = words.into_iter();
    let result = match words.next().as_deref() {
        Some("--version") => {
            say(concat!("tern ", env!("CARGO_PKG_VERSION")));
            return ExitCode::SUCCESS;
        }
        Some("run") => parse(words).and_then(run),
        Some(other) => Err(format!("Unknown command: {other}\n\n{USAGE}")),
        None => Err(USAGE.into()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            let _ = writeln!(io::stderr(), "{message}");
            ExitCode::from(2)
        }
    }
}
