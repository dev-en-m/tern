use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use eframe::egui;
use engine::Variables;
use runner::{Job, RunState};
use script::{Check, Outcome};

use crate::response;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    pub status: String,
    pub time: String,
    pub tests: Vec<Check>,
    pub runtime: Variables,
    pub env_changes: Variables,
}

fn run_row(job: Job, base_dir: &Path, state: &mut RunState) -> Row {
    let name = job.name.clone();
    match runner::run_job(job, base_dir, state) {
        Ok(outcome) => Row {
            name,
            status: outcome.status(),
            time: outcome
                .result
                .as_ref()
                .map(|r| response::format_duration(r.duration))
                .unwrap_or_default(),
            tests: outcome.tests,
            runtime: outcome.runtime,
            env_changes: outcome.env_changes,
        },
        Err(reason) => Row {
            name,
            status: format!("Skipped: {reason}"),
            time: String::new(),
            tests: Vec::new(),
            runtime: Variables::new(),
            env_changes: Variables::new(),
        },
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
                let _ = sender.send(run_row(job, &base_dir, &mut state));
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

    use collection::{Collection, load_collection};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use httpmock::prelude::*;
    use runner::jobs;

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
