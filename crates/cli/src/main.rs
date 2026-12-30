mod mask;
mod report;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use std::{env, fs, io, thread};

use collection::{Environment, Variable, load_collection};
use engine::{Cookies, Tls};
use runner::{JUMP_LIMIT, Keychain, RunState};
use script::Level;

use mask::Mask;
use report::{Entry, Totals};

const USAGE: &str = "Usage: tern run <collection> [folder or request] [options]

Options:
  --env <name>             Use this environment.
  --env-var <NAME=value>   Replace one environment variable. Can be used more than once.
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
        if ["--bail", "--insecure", "--disable-cookies"].contains(&flag.as_str()) {
            if inline.is_some() {
                return Err(format!("{flag} takes no value."));
            }
            args.bail |= flag == "--bail";
            args.tls.insecure |= flag == "--insecure";
            args.disable_cookies |= flag == "--disable-cookies";
            continue;
        }
        if ![
            "--env",
            "--env-var",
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
    let mut variables: Vec<Variable> = Vec::new();
    for (name, value) in replaced {
        let same = |v: &Variable| v.name.as_deref() == Some(name.as_str());
        let secret = environment.variables.iter().find(|v| same(v));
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
    if let Some(name) = name {
        environment = collection.resolved_environment(name).unwrap_or(environment);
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
        let level = match line.level {
            Level::Log => "log",
            Level::Warn => "warn",
            Level::Error => "error",
        };
        say(&format!("  {level}: {}", line.text));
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
    let (environment, warning) = environment(&mut collection, args.env.as_deref(), args.env_vars)?;
    if let Some(warning) = warning {
        say(&format!("warning: {warning}"));
    }
    let mut mask = Mask::new(&environment);
    let mut jobs = runner::jobs(&collection, &scope, Some(&environment), &Default::default());
    if jobs.is_empty() {
        return Err("No requests to run.".into());
    }
    let cookies = (!args.disable_cookies).then(Cookies::default);
    jobs.iter_mut()
        .for_each(|job| job.set_network(&args.tls, cookies.as_ref()));
    let mut state = RunState {
        in_command: true,
        ..Default::default()
    };
    let mut entries: Vec<Entry> = Vec::new();
    let mut next = Some(0);
    while let Some(index) = next {
        let job = &jobs[index];
        if !entries.is_empty() {
            thread::sleep(args.delay);
        }
        let label = job.label.clone();
        let warning = runner::unused_message(job.unused());
        let result = runner::run_job(job, &root, &mut state);
        mask.add_changes(&state.changes.environment);
        let flow = result.as_ref().map(|outcome| outcome.flow.clone());
        let step = runner::next_job(&jobs, index, &flow.unwrap_or_default(), &mut state);
        let entry = Entry::new(label, result, &mask);
        show(&entry);
        for warning in [warning, step.warning].into_iter().flatten() {
            say(&format!("  warning: {}", mask.apply(&warning)));
        }
        next = step.index.filter(|_| !(args.bail && entry.failed()));
        entries.push(entry);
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
