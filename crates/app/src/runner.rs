use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use collection::{
    Assertion, AuthField, AuthSource, Collection, Environment, HttpDetails, Item, ItemKind,
    RequestFile, ScriptPlan,
};
use eframe::egui;
use engine::{Options, Variables};
use script::{Check, Outcome};

use crate::app::unsupported_kind;
use crate::{editor, pipeline, response};

pub struct Prepared {
    pub http: HttpDetails,
    pub options: Options,
    pub assertions: Vec<Assertion>,
    pub scripts: ScriptPlan,
    pub environment: Option<Variables>,
    pub process_env: Variables,
    pub runtime: Variables,
}

pub struct Job {
    pub name: String,
    pub prepared: Result<Prepared, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub status: String,
    pub time: String,
    pub tests: Vec<Check>,
    pub runtime: Variables,
    pub env_changes: Variables,
}

#[derive(Debug, Clone, Default)]
pub struct RunState {
    pub runtime: Variables,
    pub env_changes: Variables,
}

pub fn prepare(
    collection: &Collection,
    path: &Path,
    file: &RequestFile,
    environment: Option<&Environment>,
    runtime: &Variables,
) -> Result<Prepared, String> {
    if let Some(kind) = unsupported_kind(file) {
        return Err(format!("{kind} requests are not supported."));
    }
    let mut http = file.http.clone().unwrap_or_default();
    let (auth, source) = collection.auth(path, http.auth.as_ref());
    if let (
        AuthSource::Folder(_) | AuthSource::Collection,
        Some(auth @ (AuthField::Unsupported(_) | AuthField::Keyword(_))),
    ) = (&source, &auth)
    {
        return Err(format!(
            "The inherited auth type {} is not supported.",
            editor::auth_name(auth)
        ));
    }
    http.auth = auth;
    let mut variables = collection.variables(path, environment, file);
    variables.extend(runtime.clone());
    Ok(Prepared {
        http,
        options: Options::new(
            variables,
            Some(&collection.settings(path, file.settings.as_ref()).settings),
        ),
        scripts: collection.scripts(path, file),
        environment: environment.map(|e| {
            e.variables
                .iter()
                .filter(|v| v.disabled != Some(true))
                .filter_map(|v| Some((v.name.clone()?, v.text()?)))
                .collect()
        }),
        process_env: collection.process_env.clone(),
        runtime: runtime.clone(),
        assertions: file
            .runtime
            .as_ref()
            .map(|r| r.assertions.clone())
            .unwrap_or_default(),
    })
}

pub fn jobs(
    collection: &Collection,
    scope: &Path,
    environment: Option<&Environment>,
    runtime: &Variables,
) -> Vec<Job> {
    fn walk<'a>(items: &'a [Item], out: &mut Vec<(&'a Item, &'a RequestFile)>) {
        for item in items {
            match &item.kind {
                ItemKind::Folder(children, _) => walk(children, out),
                ItemKind::Request(file) => out.push((item, file)),
            }
        }
    }
    let mut requests = Vec::new();
    walk(&collection.items, &mut requests);
    requests
        .into_iter()
        .filter(|(item, _)| item.path.starts_with(scope))
        .map(|(item, file)| Job {
            name: item.name.clone(),
            prepared: prepare(collection, &item.path, file, environment, runtime),
        })
        .collect()
}

pub fn run_job(job: Job, base_dir: &Path, state: &mut RunState) -> Row {
    let mut prepared = match job.prepared {
        Ok(prepared) => prepared,
        Err(reason) => {
            return Row {
                name: job.name,
                status: format!("Skipped: {reason}"),
                time: String::new(),
                tests: Vec::new(),
                runtime: Variables::new(),
                env_changes: Variables::new(),
            };
        }
    };
    for (name, value) in &state.env_changes {
        let original = prepared.environment.as_ref().and_then(|e| e.get(name));
        if prepared.options.variables.get(name) == original {
            prepared
                .options
                .variables
                .insert(name.clone(), value.clone());
        }
        if let Some(environment) = &mut prepared.environment {
            environment.insert(name.clone(), value.clone());
        }
    }
    prepared.runtime.extend(state.runtime.clone());
    prepared.options.variables.extend(state.runtime.clone());
    let outcome = pipeline::execute(&prepared, base_dir);
    state.runtime.extend(outcome.runtime.clone());
    state.env_changes.extend(outcome.env_changes.clone());
    let view = outcome.view;
    let (mut status, time) = match &view.result {
        Ok(r) => (
            format!("{} {}", r.status, r.status_text).trim().to_string(),
            response::format_duration(r.duration),
        ),
        Err(e) => (e.to_string(), String::new()),
    };
    if let Some(error) = &view.script_error {
        status = format!("{status}. {error}");
    }
    Row {
        name: job.name,
        status,
        time,
        tests: view.tests,
        runtime: outcome.runtime,
        env_changes: outcome.env_changes,
    }
}

pub struct Runner {
    pub title: String,
    pub total: usize,
    pub rows: Vec<Row>,
    pub running: bool,
    pub changes: Vec<(Variables, Variables)>,
    receiver: Receiver<Row>,
    stop: Arc<AtomicBool>,
}

impl Runner {
    pub fn start(title: String, jobs: Vec<Job>, base_dir: PathBuf, ctx: egui::Context) -> Self {
        let (sender, receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let total = jobs.len();
        let stopped = stop.clone();
        thread::spawn(move || {
            let mut state = RunState::default();
            for job in jobs {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let _ = sender.send(run_job(job, &base_dir, &mut state));
                ctx.request_repaint();
            }
        });
        Self {
            title,
            total,
            rows: Vec::new(),
            running: true,
            changes: Vec::new(),
            receiver,
            stop,
        }
    }

    pub fn poll(&mut self) {
        loop {
            match self.receiver.try_recv() {
                Ok(row) => {
                    self.changes
                        .push((row.runtime.clone(), row.env_changes.clone()));
                    self.rows.push(row);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.running = false;
                    return;
                }
            }
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn progress(&self) -> String {
        let state = if self.running {
            "Running"
        } else if self.rows.len() < self.total {
            "Stopped"
        } else {
            "Done"
        };
        format!("{state}: {} of {} requests", self.rows.len(), self.total)
    }
}

pub fn show(ui: &mut egui::Ui, runner: &mut Runner) -> bool {
    runner.poll();
    ui.strong(&runner.title);
    ui.label(runner.progress());
    let all: Vec<Check> = runner.rows.iter().flat_map(|r| r.tests.clone()).collect();
    ui.label(format!("Tests: {}", response::summary(&all)));
    egui::ScrollArea::vertical()
        .max_height(400.0)
        .show(ui, |ui| {
            egui::Grid::new("runner").striped(true).show(ui, |ui| {
                for title in ["Name", "Status", "Time", "Tests"] {
                    ui.strong(title);
                }
                ui.end_row();
                for row in &runner.rows {
                    ui.label(&row.name);
                    ui.label(&row.status);
                    ui.label(&row.time);
                    let failed = row.tests.iter().any(|t| t.outcome == Outcome::Failed);
                    let color = response::status_color(if failed { 500 } else { 200 });
                    if row.tests.is_empty() {
                        ui.weak(response::summary(&row.tests));
                    } else {
                        ui.colored_label(color, response::summary(&row.tests));
                    }
                    ui.end_row();
                }
            });
        });
    let mut close = false;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(runner.running, egui::Button::new("Stop"))
            .clicked()
        {
            runner.stop();
        }
        close = ui.button("Close").clicked();
    });
    if close {
        runner.stop();
    }
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    use collection::load_collection;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use httpmock::prelude::*;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/collections")
            .join(name)
    }

    fn names(jobs: &[Job]) -> Vec<&str> {
        jobs.iter().map(|j| j.name.as_str()).collect()
    }

    #[test]
    fn env_changes_carry_to_the_next_request() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/9");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        std::fs::create_dir(dir.path().join("environments")).unwrap();
        std::fs::write(
            dir.path().join("environments/local.yml"),
            "name: local\nvariables:\n  - name: id\n    value: \"1\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("r.yml"),
            format!(
                "info:\n  name: r\nhttp:\n  url: \"{}/{{{{id}}}}\"\n",
                server.base_url()
            ),
        )
        .unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let all = jobs(
            &collection,
            dir.path(),
            collection.environment("local"),
            &Variables::new(),
        );
        let mut state = RunState {
            env_changes: Variables::from([("id".to_string(), "9".to_string())]),
            ..Default::default()
        };
        let row = run_job(all.into_iter().next().unwrap(), dir.path(), &mut state);
        mock.assert();
        assert_eq!(row.status, "200 OK");
    }

    #[test]
    fn env_changes_keep_runtime_values_without_environment() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.path("/2");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        std::fs::write(
            dir.path().join("r.yml"),
            format!(
                "info:\n  name: r\nhttp:\n  url: \"{}/{{{{id}}}}\"\n",
                server.base_url()
            ),
        )
        .unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let runtime = Variables::from([("id".to_string(), "2".to_string())]);
        let all = jobs(&collection, dir.path(), None, &runtime);
        let mut state = RunState {
            env_changes: Variables::from([("id".to_string(), "9".to_string())]),
            ..Default::default()
        };
        let row = run_job(all.into_iter().next().unwrap(), dir.path(), &mut state);
        mock.assert();
        assert_eq!(row.status, "200 OK");
    }

    #[test]
    fn script_errors_show_in_the_status() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.any_request();
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        std::fs::write(
            dir.path().join("r.yml"),
            format!(
                "info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  scripts:\n    - type: tests\n      code: throw 'x'\n",
                server.base_url()
            ),
        )
        .unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let job = jobs(&collection, dir.path(), None, &Variables::new()).remove(0);
        let row = run_job(job, dir.path(), &mut RunState::default());
        assert_eq!(row.status, "200 OK. Script error (request, tests): x");
    }

    #[test]
    fn runtime_variables_come_first() {
        let collection = load_collection(&fixture("bruno-env")).unwrap();
        let runtime = Variables::from([("baseUrl".to_string(), "http://runtime".to_string())]);
        let local = collection.environment("local");
        let all = jobs(&collection, &collection.root, local, &runtime);
        let prepared = all[0].prepared.as_ref().unwrap();
        assert_eq!(
            prepared
                .options
                .variables
                .get("baseUrl")
                .map(String::as_str),
            Some("http://runtime")
        );
    }

    #[test]
    fn jobs_follow_tree_order_and_scope() {
        let collection = load_collection(&fixture("bruno-env")).unwrap();
        let local = collection.environment("local");
        let all = jobs(&collection, &collection.root, local, &Variables::new());
        assert_eq!(
            names(&all),
            ["Get user", "Stats", "Daily report", "Old orders"]
        );
        assert_eq!(
            all[3].prepared.as_ref().err().map(String::as_str),
            Some("The inherited auth type oauth2 is not supported.")
        );
        let daily = all[2].prepared.as_ref().ok().unwrap();
        assert_eq!(daily.options.timeout, std::time::Duration::from_secs(20));
        let stats = all[1].prepared.as_ref().ok().unwrap();
        assert_eq!(stats.options.variables["adminUser"], "root");
        assert!(matches!(
            stats.http.auth,
            Some(AuthField::Known(collection::Auth::Basic { .. }))
        ));
        let admin = jobs(
            &collection,
            &fixture("bruno-env/admin"),
            local,
            &Variables::new(),
        );
        assert_eq!(names(&admin), ["Stats", "Daily report"]);
    }

    fn collection_with(server: &MockServer) -> (tempfile::TempDir, Collection) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        fs::write(
            root.join("a.yml"),
            format!(
                "info:\n  name: A\n  seq: 1\nhttp:\n  url: {}/a\nruntime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"200\"\n",
                server.base_url()
            ),
        )
        .unwrap();
        fs::write(
            root.join("b.yml"),
            "info:\n  name: B\n  seq: 2\nhttp:\n  url: http://127.0.0.1:1\n",
        )
        .unwrap();
        fs::write(
            root.join("c.yml"),
            "info:\n  name: C\n  seq: 3\n  type: graphql\n",
        )
        .unwrap();
        let collection = load_collection(root).unwrap();
        (dir, collection)
    }

    fn finish(runner: &mut Runner) {
        for _ in 0..500 {
            runner.poll();
            if !runner.running {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the run did not end");
    }

    #[test]
    fn runs_every_request_in_order() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.path("/a");
            then.status(200);
        });
        let (_dir, collection) = collection_with(&server);
        let jobs = jobs(&collection, &collection.root, None, &Variables::new());
        let mut runner = Runner::start(
            "T".into(),
            jobs,
            collection.root.clone(),
            egui::Context::default(),
        );
        finish(&mut runner);
        assert_eq!(runner.rows.len(), 3);
        assert_eq!(runner.rows[0].status, "200 OK");
        assert_eq!(runner.rows[0].tests[0].outcome, Outcome::Passed);
        assert!(runner.rows[1].status.starts_with("Could not connect"));
        assert_eq!(
            runner.rows[2].status,
            "Skipped: GraphQL requests are not supported."
        );
        assert_eq!(runner.progress(), "Done: 3 of 3 requests");
    }

    #[test]
    fn stop_ends_the_run_early() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(200).delay(Duration::from_millis(200));
        });
        let (_dir, collection) = collection_with(&server);
        let jobs = jobs(&collection, &collection.root, None, &Variables::new());
        let mut runner = Runner::start(
            "T".into(),
            jobs,
            collection.root.clone(),
            egui::Context::default(),
        );
        runner.stop();
        assert!(runner.progress().starts_with("Running"));
        finish(&mut runner);
        assert!(runner.rows.len() < 3);
        assert!(runner.progress().starts_with("Stopped"));
    }

    #[test]
    fn real_bruno_collection_sends_with_inherited_auth_and_variables() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(GET)
                .path("/api/users/me")
                .header("authorization", "Bearer t0k");
            then.status(200).body("{}");
        });
        let collection = load_collection(&fixture("kumo")).unwrap();
        let path = fixture("kumo/Users/Get current user.yml");
        let file = collection.find(&path).unwrap();
        let mut prepared = prepare(
            &collection,
            &path,
            file,
            collection.environment("Localhost"),
            &Variables::new(),
        )
        .unwrap();
        assert_eq!(
            prepared.options.variables["url"],
            "http://localhost:3001/api"
        );
        prepared
            .options
            .variables
            .insert("url".into(), server.url("/api"));
        prepared
            .options
            .variables
            .insert("token".into(), "t0k".into());
        let row = run_job(
            Job {
                name: "Get current user".into(),
                prepared: Ok(prepared),
            },
            &collection.root,
            &mut RunState::default(),
        );
        mock.assert();
        assert_eq!(row.status, "200 OK");
    }

    #[test]
    fn window_shows_rows_and_buttons() {
        let server = MockServer::start();
        server.mock(|_, then| {
            then.status(404);
        });
        let (_dir, collection) = collection_with(&server);
        let jobs = jobs(&collection, &collection.root, None, &Variables::new());
        let mut runner = Runner::start(
            "Run T".into(),
            jobs,
            collection.root.clone(),
            egui::Context::default(),
        );
        finish(&mut runner);
        let mut harness = Harness::new_ui_state(
            |ui, (runner, closed): &mut (Runner, bool)| *closed |= show(ui, runner),
            (runner, false),
        );
        for label in [
            "Run T",
            "Done: 3 of 3 requests",
            "Tests: 0 passed, 1 failed",
            "404 Not Found",
            "0 passed, 1 failed",
            "No tests",
        ] {
            harness.get_all_by_label(label).next().unwrap();
        }
        assert!(harness.get_by_label("Stop").accesskit_node().is_disabled());
        harness.get_by_label("Close").click();
        harness.run();
        assert!(harness.state().1);
    }
}
