mod keychain;
mod pipeline;

use std::path::Path;

use collection::{
    Assertion, Auth, AuthField, AuthSource, Collection, Environment, HttpDetails, Item, ItemKind,
    RequestFile, ScriptPlan,
};
use engine::{Options, Tls, Variables};

pub use keychain::Keychain;
pub use pipeline::{Outcome, execute};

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
    pub label: String,
    pub prepared: Result<Prepared, String>,
}

impl Job {
    pub fn set_tls(&mut self, tls: &Tls) {
        if let Ok(prepared) = &mut self.prepared {
            prepared.options.tls = tls.clone();
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RunState {
    pub runtime: Variables,
    pub env_changes: Variables,
}

pub fn unsupported_kind(file: &RequestFile) -> Option<&str> {
    let kind = file.info.as_ref()?.other.get("type")?.as_str()?;
    match kind {
        "http" => None,
        "graphql" => Some("GraphQL"),
        "grpc" => Some("gRPC"),
        "websocket" => Some("WebSocket"),
        other => Some(other),
    }
}

pub fn auth_name(auth: &AuthField) -> &str {
    match auth {
        AuthField::Known(Auth::Basic { .. }) => "Basic",
        AuthField::Known(Auth::Bearer { .. }) => "Bearer",
        AuthField::Known(Auth::Apikey { .. }) => "API key",
        AuthField::Known(Auth::Oauth2(_)) => "OAuth 2",
        AuthField::Keyword(word) => word,
        AuthField::Unsupported(value) => value
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("unknown"),
    }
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
            auth_name(auth)
        ));
    }
    http.auth = auth;
    let mut variables = collection.variables(path, environment, file);
    variables.extend(runtime.clone());
    Ok(Prepared {
        http,
        options: Options {
            config: collection
                .root_file
                .other
                .get("config")
                .cloned()
                .unwrap_or_default(),
            ..Options::new(
                variables,
                Some(&collection.settings(path, file.settings.as_ref()).settings),
            )
        },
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
    fn walk<'a>(
        items: &'a [Item],
        prefix: &str,
        out: &mut Vec<(&'a Item, String, &'a RequestFile)>,
    ) {
        for item in items {
            let label = format!("{prefix}{}", item.name);
            match &item.kind {
                ItemKind::Folder(children, _) => walk(children, &format!("{label}/"), out),
                ItemKind::Request(file) => out.push((item, label, file)),
            }
        }
    }
    let mut requests = Vec::new();
    walk(&collection.items, "", &mut requests);
    requests
        .into_iter()
        .filter(|(item, ..)| item.path.starts_with(scope))
        .map(|(item, label, file)| Job {
            name: item.name.clone(),
            label,
            prepared: prepare(collection, &item.path, file, environment, runtime),
        })
        .collect()
}

pub fn run_job(job: Job, base_dir: &Path, state: &mut RunState) -> Result<Outcome, String> {
    let mut prepared = job.prepared?;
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
    let outcome = execute(&prepared, base_dir);
    state.runtime.extend(outcome.runtime.clone());
    state.env_changes.extend(outcome.env_changes.clone());
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use collection::load_collection;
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
        let outcome = run_job(all.into_iter().next().unwrap(), dir.path(), &mut state).unwrap();
        mock.assert();
        assert_eq!(outcome.status(), "200 OK");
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
        let outcome = run_job(all.into_iter().next().unwrap(), dir.path(), &mut state).unwrap();
        mock.assert();
        assert_eq!(outcome.status(), "200 OK");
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
        let outcome = run_job(job, dir.path(), &mut RunState::default()).unwrap();
        assert_eq!(outcome.status(), "200 OK. Script error (request, tests): x");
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
        let outcome = run_job(
            Job {
                name: "Get current user".into(),
                label: "Users/Get current user".into(),
                prepared: Ok(prepared),
            },
            &collection.root,
            &mut RunState::default(),
        )
        .unwrap();
        mock.assert();
        assert_eq!(outcome.status(), "200 OK");
    }
}
