mod keychain;
mod pipeline;

use std::path::Path;

use collection::{
    Assertion, Auth, AuthField, AuthSource, BodyField, Collection, Environment, HttpDetails, Item,
    ItemKind, RequestFile, RequestInfo, ScriptPlan, is_supported_action, variable_map,
};
use engine::{Cookies, Options, Tls, Variables};

pub use keychain::Keychain;
pub use pipeline::{Outcome, execute};
use serde_json::Value;

pub struct Prepared {
    pub http: HttpDetails,
    pub options: Options,
    pub assertions: Vec<Assertion>,
    pub scripts: ScriptPlan,
    pub actions: Vec<(String, String)>,
    pub environment: Option<Variables>,
    pub info: script::Info,
    pub process_env: Variables,
    pub runtime: Variables,
    pub unused: Vec<&'static str>,
    pub prompts: Vec<String>,
}

pub struct Job {
    pub name: String,
    pub label: String,
    pub prepared: Result<Prepared, String>,
}

impl Job {
    pub fn unused(&self) -> &[&'static str] {
        self.prepared.as_ref().map_or(&[], |p| &p.unused)
    }

    pub fn set_network(&mut self, tls: &Tls, cookies: Option<&Cookies>) {
        if let Ok(prepared) = &mut self.prepared {
            prepared.options.tls = tls.clone();
            prepared.options.cookies = cookies.cloned();
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RunState {
    pub in_command: bool,
    pub runtime: Variables,
    pub env_changes: Variables,
}

fn title(info: Option<&RequestInfo>, path: &Path) -> String {
    info.and_then(|info| info.name.clone()).unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into()
    })
}

fn tags(file: &RequestFile) -> Vec<String> {
    let tags = file.info.as_ref().and_then(|info| info.other.get("tags"));
    let tags = tags.and_then(Value::as_array).into_iter().flatten();
    tags.filter_map(|tag| tag.as_str().map(String::from))
        .collect()
}

pub fn unsupported_kind(file: &RequestFile) -> Option<&str> {
    let kind = file.info.as_ref()?.other.get("type")?.as_str()?;
    match kind {
        "http" | "graphql" => None,
        "grpc" => Some("gRPC"),
        "websocket" => Some("WebSocket"),
        other => Some(other),
    }
}

pub fn auth_name(auth: &AuthField) -> &str {
    match auth {
        AuthField::Known(Auth::Basic { .. }) => "Basic",
        AuthField::Known(Auth::Bearer { .. }) => "Bearer",
        AuthField::Known(Auth::Digest { .. }) => "Digest",
        AuthField::Known(Auth::Wsse { .. }) => "WSSE",
        AuthField::Known(Auth::Apikey { .. }) => "API key",
        AuthField::Known(Auth::Ntlm { .. }) => "NTLM",
        AuthField::Known(Auth::Oauth1(_)) => "OAuth 1",
        AuthField::Known(Auth::Oauth2(_)) => "OAuth 2",
        AuthField::Known(Auth::Awsv4(_)) => "AWS Signature 4",
        AuthField::Known(Auth::EdgeGrid(_)) => "Akamai EdgeGrid",
        AuthField::Keyword(word) => word,
        AuthField::Unsupported(value) => value
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("unknown"),
    }
}

pub fn unused_parts(
    collection: &Collection,
    path: &Path,
    file: &RequestFile,
    http: &HttpDetails,
    environment: Option<&Environment>,
) -> Vec<&'static str> {
    let has_items = |value: Option<&Value>| {
        value.and_then(Value::as_array).is_some_and(|items| {
            items
                .iter()
                .any(|item| item.get("disabled") != Some(&Value::Bool(true)))
        })
    };
    let actions = collection
        .enabled_actions(path, file)
        .into_iter()
        .any(|action| !is_supported_action(action));
    let of_environment = |key: &str| environment.and_then(|e| e.other.get(key));
    [
        (
            matches!(http.body, Some(BodyField::Unsupported(_))),
            "the body",
        ),
        (
            matches!(http.auth, Some(AuthField::Unsupported(_))),
            "the auth",
        ),
        (actions, "actions"),
        (
            has_items(of_environment("clientCertificates")),
            "the client certificates of the environment",
        ),
    ]
    .into_iter()
    .filter_map(|(used, name)| used.then_some(name))
    .collect()
}

pub fn unused_message(parts: &[&str]) -> Option<String> {
    (!parts.is_empty()).then(|| {
        format!(
            "Tern does not use these parts of the request: {}.",
            parts.join(", ")
        )
    })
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
    let mut http = file.request();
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
    http.body = http.body.and_then(BodyField::selected);
    http.headers = collection.headers(path, &http.headers);
    let unused = unused_parts(collection, path, file, &http, environment);
    let mut variables = collection.variables(path, environment, file);
    variables.extend(runtime.clone());
    let [collection_variables, folder_variables, request_variables] =
        collection.variable_levels(path, file);
    let prompts = engine::prompts(&http, &variables);
    Ok(Prepared {
        prompts,
        http,
        options: Options {
            config: collection
                .root_file
                .other
                .get("config")
                .cloned()
                .unwrap_or_default(),
            aws_files: engine::aws_files(|name| std::env::var(name).ok()),
            ..Options::new(
                variables,
                Some(&collection.settings(path, file.settings.as_ref()).settings),
            )
        },
        scripts: collection.scripts(path, file),
        actions: collection.actions(path, file),
        info: script::Info {
            name: title(file.info.as_ref(), path),
            tags: tags(file),
            mode: "standalone".into(),
            environment: environment
                .map(|e| e.name.clone())
                .filter(|name| !name.is_empty()),
            collection: title(collection.root_file.info.as_ref(), &collection.root),
            folder: collection.root.to_string_lossy().into_owned(),
            collection_variables,
            folder_variables,
            request_variables,
            ..Default::default()
        },
        environment: environment.map(|e| variable_map(&e.variables)),
        process_env: collection.process_env.clone(),
        runtime: runtime.clone(),
        unused,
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
    if !prepared.prompts.is_empty() {
        return Err(format!(
            "A run cannot ask for the prompt variables {}.",
            prepared.prompts.join(", ")
        ));
    }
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
    prepared.info.mode = if state.in_command { "cli" } else { "runner" }.into();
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
    fn scripts_see_and_change_inherited_headers() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.header("x-col", "v").header("x-changed", "script");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("opencollection.yml"),
            "info:\n  name: T\nrequest:\n  variables:\n    - name: n\n      value: v\n  headers:\n    - name: x-col\n      value: \"{{n}}\"\n    - name: x-changed\n      value: col\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("r.yml"),
            format!("info:\n  name: r\nhttp:\n  url: {}\nruntime:\n  scripts:\n    - type: before-request\n      code: |-\n        console.log(req.getHeader(\"x-changed\"));\n        req.setHeader(\"x-changed\", \"script\");\n", server.url("/")),
        )
        .unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let job = jobs(&collection, dir.path(), None, &Variables::new()).remove(0);
        assert!(job.unused().is_empty());
        let outcome = run_job(job, dir.path(), &mut RunState::default()).unwrap();
        assert_eq!(outcome.console[0].text, "col");
        assert_eq!(outcome.status(), "200 OK");
        mock.assert();
    }

    #[test]
    fn unused_parts_are_named() {
        let action = "actions:\n    - type: set-variable\n";
        let off = "actions:\n    - type: set-variable\n      disabled: true\n";
        let supported = "actions:\n    - type: set-variable\n      phase: after-response\n";
        for (root, folder, request, environment, expected) in [
            ("", "", "", "", vec![]),
            (off, off, off, "", vec![]),
            (action, "", "", "", vec!["actions"]),
            ("", action, "", "", vec!["actions"]),
            ("", "", action, "", vec!["actions"]),
            (supported, supported, supported, "", vec![]),
            (
                "headers:\n    - name: a\n      value: \"{{?Ask me}}\"\n",
                "",
                "",
                "extends: base\nclientCertificates:\n  - domain: a\n",
                vec!["the client certificates of the environment"],
            ),
            ("", "", "", "clientCertificates: []\n", vec![]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let section = |key: &str, text: &str| match text {
                "" => String::new(),
                text => format!("{key}:\n  {text}"),
            };
            std::fs::create_dir_all(dir.path().join("f")).unwrap();
            std::fs::create_dir_all(dir.path().join("environments")).unwrap();
            for (name, text) in [
                (
                    "opencollection.yml",
                    format!("info:\n  name: T\n{}", section("request", root)),
                ),
                (
                    "f/folder.yml",
                    format!("info:\n  name: f\n{}", section("request", folder)),
                ),
                (
                    "f/r.yml",
                    format!(
                        "info:\n  name: r\nhttp:\n  url: u\n{}",
                        section("runtime", request)
                    ),
                ),
                ("environments/e.yml", format!("name: e\n{environment}")),
            ] {
                std::fs::write(dir.path().join(name), text).unwrap();
            }
            let collection = load_collection(dir.path()).unwrap();
            assert!(collection.errors.is_empty(), "{:?}", collection.errors);
            let jobs = jobs(
                &collection,
                dir.path(),
                collection.environment("e"),
                &Variables::new(),
            );
            assert_eq!(jobs[0].unused(), expected);
        }
        let skipped = Job {
            name: String::new(),
            label: String::new(),
            prepared: Err("x".into()),
        };
        assert!(skipped.unused().is_empty());
    }

    #[test]
    fn a_run_skips_a_request_with_a_prompt() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        let text = "info:\n  name: r\nhttp:\n  url: http://127.0.0.1:1/{{?User}}/{{?Id}}\n";
        std::fs::write(dir.path().join("r.yml"), text).unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let job = jobs(&collection, dir.path(), None, &Variables::new()).remove(0);
        assert!(job.unused().is_empty());
        assert_eq!(
            run_job(job, dir.path(), &mut RunState::default())
                .err()
                .unwrap(),
            "A run cannot ask for the prompt variables Id, User."
        );
    }

    #[test]
    fn a_body_or_auth_that_is_not_supported_is_named() {
        for (http, expected) in [
            ("body: {type: new, data: x}", vec!["the body"]),
            ("body: [{title: A, body: {type: text, data: x}}]", vec![]),
            ("body: {type: file}", vec![]),
            ("auth: {type: hawk, username: a}", vec!["the auth"]),
            ("auth: {type: digest, username: a}", vec![]),
            ("auth: inherit", vec![]),
            ("body: {type: text, data: x}", vec![]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let text = format!("info:\n  name: r\nhttp:\n  url: u\n  {http}\n");
            std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
            std::fs::write(dir.path().join("r.yml"), text).unwrap();
            let collection = load_collection(dir.path()).unwrap();
            let jobs = jobs(&collection, dir.path(), None, &Variables::new());
            assert_eq!(jobs[0].unused(), expected, "{http}");
        }
    }

    #[test]
    fn the_selected_variant_is_sent() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.header("content-type", "application/sparql-query")
                .body("SELECT 2");
            then.status(200);
        });
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "info:\n  name: r\nhttp:\n  method: POST\n  url: {}\n  body:\n    - {{title: A, body: {{type: text, data: a}}}}\n    - {{title: B, selected: true, body: {{type: sparql, data: SELECT 1}}}}\nruntime:\n  scripts:\n    - type: before-request\n      code: req.setBody(req.getBody().replace('1', '2'))\n",
            server.base_url()
        );
        std::fs::write(dir.path().join("opencollection.yml"), "info:\n  name: T\n").unwrap();
        std::fs::write(dir.path().join("r.yml"), text).unwrap();
        let collection = load_collection(dir.path()).unwrap();
        let job = jobs(&collection, dir.path(), None, &Variables::new()).remove(0);
        run_job(job, dir.path(), &mut RunState::default()).unwrap();
        mock.assert();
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
