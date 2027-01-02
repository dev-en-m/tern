mod data;
mod html;
mod import;
mod mask;
mod report;

use std::io::Write;
use std::iter::Enumerate;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::vec::IntoIter;
use std::{env, fs, io, thread};

use collection::{
    Environment, Values, Variable, Workspace, environment_chain, load_collection, load_environment,
    load_workspace,
};
use engine::{Cookies, Tls};
use runner::{JUMP_LIMIT, Job, Keychain, RunState};

use html::Head;
use mask::Mask;
use report::{Entry, Skip, Totals};

const PARALLEL_LIMIT: usize = 16;

const USAGE: &str = "Usage: tern run <collection> [folder or request] [options]
       tern import [bru, opencollection, postman, insomnia, openapi or wsdl] --source <file or folder> --output <folder>

Options of tern import:
  --source <file>          Import this Postman, Insomnia, OpenAPI or WSDL file.
  --output <folder>        Create the folder of the collection in this folder.
  --collection-name <name> Use this name for the collection.
  --env <file>             Import this Postman environment too. Can be used more than once.
  --group-by <tags or path>
                           Make the folders from the tags or the paths (OpenAPI).
  --auth-placement <request or collection>
                           Write the authentication to this place (OpenAPI).
  --request-name-source <summary, operationId, description or path>
                           Name the requests after this field (OpenAPI).

Options of tern run:
  --env <name>             Use this environment.
  --env-file <file>        Use the environment in this file.
  --env-var <NAME=value>   Replace one environment variable. Can be used more than once.
  --global-env <name>      Use this global environment of the workspace.
  --global-env-var <NAME=value>
                           Replace one global variable. Can be used more than once.
  --workspace-path <folder>
                           Use the workspace in this folder.
  --tags <a,b>             Run only the requests with one of these tags.
  --exclude-tags <a,b>     Do not run the requests with one of these tags.
  --tests-only             Run only the requests with a test or an assertion.
  --iteration-count <n>    Run the requests this number of times.
  --csv-file-path <file>   Run the requests one time for each row of this file.
  --json-file-path <file>  Run the requests one time for each item of this file.
  --parallel               Run the iterations at the same time.
  --bail                   Stop after the first failure.
  --delay <ms>             Wait between requests.
  --cacert <file>          Trust the CA certificates in this PEM file.
  --insecure               Do not check TLS certificates.
  --disable-cookies        Do not store and send cookies.
  --reporter-junit <file>  Write a JUnit report.
  --reporter-json <file>   Write a JSON report.
  --reporter-html <file>   Write an HTML report.
  --reporter-skip-all-headers
                           Leave the headers out of the JSON and HTML reports.
  --reporter-skip-headers <a,b>
                           Leave these headers out.
  --reporter-skip-request-body, --reporter-skip-response-body, --reporter-skip-body
                           Leave the request bodies, the response bodies or both out.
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
    global_env: Option<String>,
    global_env_vars: Vec<(String, String)>,
    workspace: Option<String>,
    parallel: bool,
    bail: bool,
    delay: Duration,
    tls: Tls,
    disable_cookies: bool,
    junit: Option<String>,
    json: Option<String>,
    html: Option<String>,
    skip: Skip,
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
        let switch = match flag.as_str() {
            "--bail" => Some(&mut args.bail),
            "--parallel" => Some(&mut args.parallel),
            "--insecure" => Some(&mut args.tls.insecure),
            "--disable-cookies" => Some(&mut args.disable_cookies),
            "--tests-only" => Some(&mut args.tests_only),
            "--reporter-skip-all-headers" => Some(&mut args.skip.all_headers),
            "--reporter-skip-request-body" => Some(&mut args.skip.request_body),
            "--reporter-skip-response-body" => Some(&mut args.skip.response_body),
            "--reporter-skip-body" => Some(&mut args.skip.body),
            _ => None,
        };
        if let Some(switch) = switch {
            if inline.is_some() {
                return Err(format!("{flag} takes no value."));
            }
            *switch = true;
            continue;
        }
        if ![
            "--env",
            "--env-file",
            "--env-var",
            "--global-env",
            "--global-env-var",
            "--workspace-path",
            "--tags",
            "--exclude-tags",
            "--iteration-count",
            "--csv-file-path",
            "--json-file-path",
            "--delay",
            "--cacert",
            "--reporter-junit",
            "--reporter-json",
            "--reporter-html",
            "--reporter-skip-headers",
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
            "--global-env" => args.global_env = Some(value),
            "--workspace-path" => args.workspace = Some(value),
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
            "--env-var" | "--global-env-var" => {
                let pair = value.split_once('=');
                let (name, value) = pair.ok_or_else(|| format!("{flag} needs NAME=value."))?;
                let list = match flag.as_str() {
                    "--env-var" => &mut args.env_vars,
                    _ => &mut args.global_env_vars,
                };
                list.push((name.into(), value.into()));
            }
            "--delay" => {
                let ms = value
                    .parse()
                    .map_err(|_| "--delay needs a number of milliseconds.")?;
                args.delay = Duration::from_millis(ms);
            }
            "--cacert" => args.tls.ca_certificate = Some(value.into()),
            "--reporter-junit" => args.junit = Some(value),
            "--reporter-json" => args.json = Some(value),
            "--reporter-html" => args.html = Some(value),
            _ => args.skip.headers.extend(tags(&value)),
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

fn replace(
    environments: &mut [Environment],
    known: &[Variable],
    replaced: Vec<(String, String)>,
) -> Vec<Variable> {
    let mut variables: Vec<Variable> = Vec::new();
    for (name, value) in replaced {
        let same = |v: &Variable| v.name.as_deref() == Some(name.as_str());
        let mut all = environments.iter().flat_map(|e| &e.variables);
        let secret = known
            .iter()
            .find(|v| same(v))
            .or_else(|| all.find(|v| same(v)));
        let secret = secret.and_then(|v| v.secret);
        variables.retain(|v| !same(v));
        for environment in environments.iter_mut() {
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
    variables
}

fn global(
    found: Option<Workspace>,
    args: &Args,
) -> Result<(Option<Workspace>, Option<String>), String> {
    let found = match &args.workspace {
        Some(path) => Some(
            load_workspace(Path::new(path))
                .ok_or_else(|| format!("The folder {path} has no workspace.yml."))?,
        ),
        None => found,
    };
    let replaced = args.global_env_vars.clone();
    let mut warning = None;
    let mut workspace = match &args.global_env {
        Some(name) => {
            let workspace = found.ok_or(
                "The collection is not in a workspace. Use --workspace-path with --global-env.",
            )?;
            if !workspace.errors.is_empty() {
                return Err(workspace.errors.join("\n"));
            }
            let (chain, broken) = environment_chain(&workspace.environments, name);
            if chain.is_empty() {
                return Err(format!("The workspace has no environment \"{name}\"."));
            }
            warning = broken;
            Workspace {
                environments: chain.into_iter().cloned().collect(),
                selected: Some(name.clone()),
                ..workspace
            }
        }
        None if replaced.is_empty() => return Ok((None, None)),
        None => Workspace {
            environments: vec![no_environment()],
            selected: Some(String::new()),
            ..Default::default()
        },
    };
    let known = workspace.environment().map(|e| e.variables);
    let variables = replace(
        &mut workspace.environments,
        &known.unwrap_or_default(),
        replaced,
    );
    workspace.load_secrets(&Keychain);
    let own = workspace.environments.len() - 1;
    workspace.environments[own].variables.extend(variables);
    Ok((Some(workspace), warning))
}

fn no_environment() -> Environment {
    Environment {
        name: String::new(),
        variables: Vec::new(),
        path: PathBuf::new(),
        other: Default::default(),
    }
}

fn environment(
    collection: &mut collection::Collection,
    name: Option<&str>,
    file: Option<Environment>,
    replaced: Vec<(String, String)>,
) -> Result<(Environment, Option<String>), String> {
    let mut environment = no_environment();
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
    let known = environment.variables.clone();
    let variables = replace(&mut collection.environments, &known, replaced);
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

fn show(entry: &Entry, warnings: &[String]) {
    let time = entry
        .duration
        .map(|d| format!(" ({} ms)", d.as_millis()))
        .unwrap_or_default();
    let mut lines = vec![format!("{}: {}{time}", entry.label, entry.status)];
    for line in &entry.console {
        lines.push(format!("  {}: {}", line.level.word(), line.text));
    }
    for test in &entry.tests {
        lines.push(match &test.failure {
            None => format!("  ✓ {}", test.name),
            Some(message) => format!("  ✗ {}. {message}", test.name),
        });
    }
    lines.extend(warnings.iter().map(|text| format!("  warning: {text}")));
    say(&lines.join("\n"));
}

fn write(path: &Option<String>, text: impl Fn() -> String) -> Result<(), String> {
    match path {
        Some(path) => fs::write(path, text()).map_err(|e| format!("Could not write {path}: {e}")),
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
    let (workspace, broken) = global(collection.workspace.take(), &args)?;
    let replaced = args.env_vars.clone();
    let (environment, warning) = environment(&mut collection, args.env.as_deref(), file, replaced)?;
    collection.workspace = workspace;
    for warning in warning.into_iter().chain(broken) {
        say(&format!("warning: {warning}"));
    }
    let mut jobs = runner::jobs(&collection, &scope, Some(&environment), &Default::default());
    jobs.retain(|job| args.selects(job));
    if jobs.is_empty() {
        return Err("No requests to run.".into());
    }
    let globals = collection.workspace.as_ref();
    let globals = globals.and_then(Workspace::environment);
    let globals = globals.map(|e| e.variables).unwrap_or_default();
    let run = Run {
        args: &args,
        root: &root,
        jobs: &jobs,
        total: rows.len(),
        rows: Mutex::new(rows.into_iter().enumerate()),
        mask: Mutex::new(Mask::new(environment.variables.iter().chain(&globals))),
        stopped: AtomicBool::new(false),
        endless: AtomicBool::new(false),
    };
    let entries = run.all()?;
    let totals = Totals::new(&entries);
    say(&totals.to_string());
    let info = collection.root_file.info.as_ref();
    let head = Head {
        collection: info.and_then(|i| i.name.as_deref()).unwrap_or("Tern"),
        environment: &environment.name,
        time: &now(),
    };
    write(&args.junit, || report::junit(&entries))?;
    write(&args.json, || report::json(&entries, &totals))?;
    write(&args.html, || html::html(&entries, &totals, &head))?;
    Ok(totals.failed == 0 && totals.passed > 0 && !run.endless.into_inner())
}

fn now() -> String {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    engine::iso_timestamp(time.unwrap_or_default().as_millis() as u64)
}

struct Run<'a> {
    args: &'a Args,
    root: &'a Path,
    jobs: &'a [Job],
    total: usize,
    rows: Mutex<Enumerate<IntoIter<Values>>>,
    mask: Mutex<Mask>,
    stopped: AtomicBool,
    endless: AtomicBool,
}

impl Run<'_> {
    fn all(&self) -> Result<Vec<Entry>, String> {
        let workers = if self.args.parallel {
            self.total.min(PARALLEL_LIMIT)
        } else {
            1
        };
        let mut done = thread::scope(|scope| {
            let mut threads = Vec::new();
            for _ in 0..workers {
                let builder = thread::Builder::new().stack_size(runner::STACK_SIZE);
                let thread = builder.spawn_scoped(scope, || self.work());
                threads.push(thread.map_err(|e| e.to_string())?);
            }
            let done = threads.into_iter().flat_map(|t| t.join().unwrap());
            Ok::<Vec<_>, String>(done.collect())
        })?;
        done.sort_by_key(|(iteration, _)| *iteration);
        Ok(done.into_iter().map(|(_, entry)| entry).collect())
    }

    fn start(&self) -> (Vec<Job>, RunState) {
        let cookies = (!self.args.disable_cookies).then(Cookies::default);
        let mut jobs = self.jobs.to_vec();
        for job in &mut jobs {
            job.set_network(&self.args.tls, cookies.as_ref());
        }
        let state = RunState {
            in_command: true,
            iterations: self.total,
            ..Default::default()
        };
        (jobs, state)
    }

    fn work(&self) -> Vec<(usize, Entry)> {
        let mut entries = Vec::new();
        let (mut jobs, mut state) = self.start();
        while !self.stopped.load(Ordering::Relaxed) {
            let Some((iteration, row)) = self.rows.lock().unwrap().next() else {
                break;
            };
            if self.args.parallel {
                (jobs, state) = self.start();
            }
            state.start_iteration(iteration, row);
            let mut next = Some(0);
            while let Some(index) = next {
                if !entries.is_empty() {
                    thread::sleep(self.args.delay);
                }
                let (entry, following) = self.request(&jobs, index, &mut state);
                entries.push((iteration, entry));
                next = following.filter(|_| !self.stopped.load(Ordering::Relaxed));
            }
        }
        entries
    }

    fn request(&self, jobs: &[Job], index: usize, state: &mut RunState) -> (Entry, Option<usize>) {
        let job = &jobs[index];
        let label = match self.total {
            1 => job.label.clone(),
            total => format!("[{}/{total}] {}", state.iteration + 1, job.label),
        };
        let result = runner::run_job(job, self.root, state);
        let flow = result.as_ref().map(|outcome| outcome.flow.clone());
        let flow = flow.unwrap_or_default();
        let step = runner::next_job(jobs, index, &flow, state);
        let mut mask = self.mask.lock().unwrap();
        mask.add_changes(&state.changes.environment);
        mask.add_changes(&state.changes.global);
        let entry = Entry::new(label, result, &self.args.skip, &mask);
        let warnings = [runner::unused_message(job.unused()), step.warning];
        let warnings = warnings.into_iter().flatten();
        show(
            &entry,
            &warnings.map(|w| mask.apply(&w)).collect::<Vec<_>>(),
        );
        let endless = state.jumps > JUMP_LIMIT;
        self.endless.fetch_or(endless, Ordering::Relaxed);
        let stop = flow.stop || endless || (self.args.bail && entry.failed());
        self.stopped.fetch_or(stop, Ordering::Relaxed);
        (entry, step.index)
    }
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
        Some("import") => import::import(words),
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
