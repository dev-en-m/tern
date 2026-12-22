use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, CaughtError, Coerced, Context as JsContext, Ctx, Runtime};
use serde_json::{Value, json};

pub type Map = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub time_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Log,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    pub level: Level,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Context {
    pub request: Request,
    pub response: Option<Response>,
    pub runtime: Map,
    pub environment: Option<Map>,
    pub env_changes: Map,
    pub process_env: Map,
    pub console: Vec<ConsoleLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptError {
    pub line: Option<u32>,
    pub message: String,
}

pub const TIME_LIMIT: Duration = Duration::from_secs(5);

pub fn run(code: &str, context: &mut Context) -> Result<(), ScriptError> {
    run_with_limit(code, context, TIME_LIMIT)
}

const PRELUDE: &str = r#"
const __s = JSON.parse(__input);
const __text = (v) => (typeof v === "string" ? v : JSON.stringify(v));
const __parse = (t) => { try { return JSON.parse(t); } catch (e) { return t; } };
const __print = (level) => (...a) => { __s.console.push([level, a.map(__text).join(" ")]); };
globalThis.console = { log: __print("log"), info: __print("log"), warn: __print("warn"), error: __print("error") };
globalThis.bru = {
  getVar: (n) => __s.vars[n],
  setVar: (n, v) => { __s.vars[n] = __text(v); },
  getEnvVar: (n) => (__s.env ? __s.env[n] : undefined),
  setEnvVar: (n, v) => {
    if (!__s.env) throw new Error("No environment is selected.");
    __s.env[n] = __text(v);
    __s.envChanges[n] = __text(v);
  },
  getProcessEnv: (n) => __s.process[n],
};
const __find = (n) => __s.req.headers.findIndex((h) => h[0].toLowerCase() === String(n).toLowerCase());
globalThis.req = {
  getUrl: () => __s.req.url,
  setUrl: (u) => { __s.req.url = String(u); },
  getMethod: () => __s.req.method,
  setMethod: (m) => { __s.req.method = String(m).toUpperCase(); },
  getHeader: (n) => { const i = __find(n); return i < 0 ? undefined : __s.req.headers[i][1]; },
  setHeader: (n, v) => {
    const i = __find(n);
    if (i < 0) __s.req.headers.push([String(n), String(v)]); else __s.req.headers[i][1] = String(v);
  },
  getBody: (o) => (__s.req.body === null ? undefined : o && o.raw ? __s.req.body : __parse(__s.req.body)),
  setBody: (b) => { __s.req.body = __text(b); },
};
if (__s.res) {
  const r = __s.res;
  globalThis.res = {
    status: r.status, headers: r.headers, body: __parse(r.body), responseTime: r.time,
    getStatus: () => r.status,
    getHeader: (n) => r.headers[String(n).toLowerCase()],
    getHeaders: () => r.headers,
    getBody: () => __parse(r.body),
    getResponseTime: () => r.time,
  };
}
"#;

fn pairs(list: &[(String, String)]) -> Value {
    Value::Array(list.iter().map(|(k, v)| json!([k, v])).collect())
}

fn input(context: &Context) -> String {
    let response = context.response.as_ref().map(|r| {
        let headers: serde_json::Map<String, Value> = r
            .headers
            .iter()
            .map(|(k, v)| (k.to_lowercase(), Value::String(v.clone())))
            .collect();
        json!({"status": r.status, "headers": headers, "body": r.body, "time": r.time_ms})
    });
    json!({
        "req": {
            "method": context.request.method,
            "url": context.request.url,
            "headers": pairs(&context.request.headers),
            "body": context.request.body,
        },
        "res": response,
        "vars": context.runtime,
        "env": context.environment,
        "envChanges": context.env_changes,
        "process": context.process_env,
        "console": [],
    })
    .to_string()
}

fn strings(value: &Value) -> Map {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
        .collect()
}

fn apply(state: &Value, context: &mut Context) {
    let request = &state["req"];
    context.request.method = request["method"].as_str().unwrap_or_default().into();
    context.request.url = request["url"].as_str().unwrap_or_default().into();
    context.request.headers = request["headers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| {
            (
                h[0].as_str().unwrap_or_default().into(),
                h[1].as_str().unwrap_or_default().into(),
            )
        })
        .collect();
    context.request.body = request["body"].as_str().map(String::from);
    context.runtime = strings(&state["vars"]);
    context.environment = state["env"].is_object().then(|| strings(&state["env"]));
    context.env_changes = strings(&state["envChanges"]);
    context.console.extend(
        state["console"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|line| ConsoleLine {
                level: match line[0].as_str() {
                    Some("warn") => Level::Warn,
                    Some("error") => Level::Error,
                    _ => Level::Log,
                },
                text: line[1].as_str().unwrap_or_default().into(),
            }),
    );
}

fn line_of(stack: &str) -> Option<u32> {
    let rest = &stack[stack.find("script:")? + 7..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn error_of(error: CaughtError<'_>, limit: Duration, timed_out: bool) -> ScriptError {
    if timed_out {
        return ScriptError {
            line: None,
            message: format!(
                "The script ran longer than {} seconds.",
                limit.as_secs_f64()
            ),
        };
    }
    match error {
        CaughtError::Exception(exception) => {
            let name: Option<String> = exception.get("name").ok();
            let message = exception.message().unwrap_or_default();
            ScriptError {
                line: exception.stack().as_deref().and_then(line_of),
                message: format!("{}: {message}", name.unwrap_or_else(|| "Error".into())),
            }
        }
        CaughtError::Value(value) => ScriptError {
            line: None,
            message: value
                .get::<Coerced<String>>()
                .map(|text| text.0)
                .unwrap_or_default(),
        },
        CaughtError::Error(error) => ScriptError {
            line: None,
            message: error.to_string(),
        },
    }
}

fn evaluate(ctx: &Ctx<'_>, code: &str) -> rquickjs::Result<()> {
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options.filename = Some("script".into());
    ctx.eval_with_options::<(), _>(code, options)
}

pub fn run_with_limit(
    code: &str,
    context: &mut Context,
    limit: Duration,
) -> Result<(), ScriptError> {
    let runtime = Runtime::new().expect("QuickJS starts");
    runtime.set_memory_limit(64 * 1024 * 1024);
    let deadline = Instant::now() + limit;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let js = JsContext::full(&runtime).expect("QuickJS context starts");
    js.with(|ctx| {
        ctx.globals()
            .set("__input", input(context))
            .expect("input is set");
        ctx.eval::<(), _>(PRELUDE).expect("prelude runs");
        let result = evaluate(&ctx, code)
            .catch(&ctx)
            .map_err(|e| error_of(e, limit, Instant::now() > deadline));
        let state: String = ctx.eval("JSON.stringify(__s)").expect("state is JSON");
        apply(
            &serde_json::from_str(&state).expect("state is JSON"),
            context,
        );
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_errors_have_a_message() {
        let error = error_of(
            CaughtError::Error(rquickjs::Error::Unknown),
            TIME_LIMIT,
            false,
        );
        assert_eq!(
            error,
            ScriptError {
                line: None,
                message: rquickjs::Error::Unknown.to_string()
            }
        );
    }
}
