mod native;

use std::cell::Cell;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use collection::{Changes, Scopes, ValueChanges};
use rquickjs::context::EvalOptions;
use rquickjs::{
    CatchResultExt, CaughtError, Coerced, Context as JsContext, Ctx, Function, Promise, Runtime,
};
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub timeout_ms: u64,
    pub max_redirects: Option<u64>,
    pub raw_response: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub bytes: Rc<[u8]>,
    pub time_ms: u64,
    pub size: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub name: String,
    pub tags: Vec<String>,
    pub auth: String,
    pub mode: String,
    pub path_params: Vec<(String, String)>,
    pub environment: Option<String>,
    pub collection: String,
    pub folder: String,
    pub iteration: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Log,
    Warn,
    Error,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    pub level: Level,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flow {
    pub skip: bool,
    pub stop: bool,
    pub next: Option<Option<String>>,
}

pub type Host = Rc<dyn Fn(&str, &Value) -> Result<Value, String>>;

#[derive(Clone, Default)]
pub struct Context {
    pub host: Option<Host>,
    pub info: Info,
    pub request: Request,
    pub response: Option<Response>,
    pub scopes: Scopes,
    pub changes: Changes,
    pub console: Vec<ConsoleLine>,
    pub tests: Vec<Check>,
    pub phase_start: usize,
    pub assertions: Vec<Value>,
    pub flow: Flow,
    pub visuals: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assertion {
    pub expression: String,
    pub operator: String,
    pub expected: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    Unsupported,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub detail: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptError {
    pub line: Option<u32>,
    pub message: String,
}

pub const TIME_LIMIT: Duration = Duration::from_secs(5);
const SLEEP_LIMIT: Duration = Duration::from_secs(60);

const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

const SHOWN: usize = 200;

const CHAI: &str = include_str!("../vendor/chai.js");

const LIBRARIES: &str = include_str!("../vendor/libraries.js");

const STATE: &str = "JSON.stringify(__s, (_, v) => (typeof v === 'string' ? v.toWellFormed() : v))";

const FUNCTIONS: &str = include_str!("functions.js");

const CHECKS: &str = r#"
const literal = (t) => {
  t = t.trim();
  if (t === "") return "";
  if (!isNaN(t)) return Number(t) > Number.MAX_SAFE_INTEGER ? t : Number(t);
  const words = { __proto__: null, true: true, false: false, null: null, undefined: undefined };
  if (t in words) return words[t];
  return /^(["']).*\1$/s.test(t) ? t.slice(1, -1) : t;
};
const list = (t) => t.replace(/^\[(.*)\]$/s, "$1").split(",").map(literal);
const pattern = (t) => new RegExp(t.replace(/^\/(.*)\/$/s, "$1"));
const matches = (a, b) => { const p = pattern(b); return a !== undefined && p.test(a); };
const is = (ok) => expect(ok).to.equal(true);
const operators = {
  __proto__: null,
  eq: (a, b) => expect(a).to.equal(literal(b)),
  neq: (a, b) => expect(a).to.not.equal(literal(b)),
  gt: (a, b) => expect(a).to.be.greaterThan(literal(b)),
  gte: (a, b) => expect(a).to.be.at.least(literal(b)),
  lt: (a, b) => expect(a).to.be.lessThan(literal(b)),
  lte: (a, b) => expect(a).to.be.at.most(literal(b)),
  in: (a, b) => expect(a).to.be.oneOf(list(b)),
  notIn: (a, b) => expect(a).to.not.be.oneOf(list(b)),
  contains: (a, b) => expect(a).to.include(literal(b)),
  notContains: (a, b) => expect(a).to.not.include(literal(b)),
  length: (a, b) => expect(a).to.have.lengthOf(literal(b)),
  matches: (a, b) => is(matches(a, b)),
  notMatches: (a, b) => is(!matches(a, b)),
  startsWith: (a, b) => is(typeof a === "string" && a.startsWith(literal(b))),
  endsWith: (a, b) => is(typeof a === "string" && a.endsWith(literal(b))),
  between: (a, b) => expect(a).to.be.within(...list(b)),
  isEmpty: (a) => expect(a).to.be.empty,
  isNotEmpty: (a) => expect(a).to.not.be.empty,
  isNull: (a) => is(a === null),
  isUndefined: (a) => is(a === undefined),
  isDefined: (a) => is(a !== undefined),
  isTruthy: (a) => is(a === true),
  isFalsy: (a) => is(a === false),
  isJson: (a) => is(typeof a === "object" && a !== null),
  isNumber: (a) => is(typeof a === "number"),
  isString: (a) => is(typeof a === "string"),
  isBoolean: (a) => is(typeof a === "boolean"),
  isArray: (a) => is(Array.isArray(a)),
};
for (const [expression, operator, expected] of JSON.parse(__assertions)) {
  const name = [expression, operator, expected].filter((t) => t !== "").join(" ");
  const add = (detail, outcome) => __s.tests.push([name, detail, outcome]);
  if (!(operator in operators)) { add("", "unsupported"); continue; }
  let actual;
  try {
    const header = expression.match(/^res\.headers\.([\w-]+)$/);
    actual = header ? res.getHeader(header[1]) : (0, eval)(expression);
  } catch (e) {
    if (!(e instanceof TypeError)) { add(String(e), "failed"); continue; }
  }
  const detail = "Actual: " + __short(String(__text(actual)));
  try { operators[operator](actual, expected); add(detail, "passed"); } catch (e) { add(detail, "failed"); }
}
"#;

pub fn check(assertions: &[Assertion], context: &Context) -> Result<Vec<Check>, ScriptError> {
    if assertions.is_empty() {
        return Ok(Vec::new());
    }
    let list: Vec<_> = assertions
        .iter()
        .map(|a| [&a.expression, &a.operator, &a.expected])
        .collect();
    let mut context = Context {
        tests: Vec::new(),
        ..context.clone()
    };
    Machine::new(&context, &json!(list).to_string(), TIME_LIMIT).run(CHECKS, &mut context)?;
    Ok(context.tests)
}

pub fn run(code: &str, context: &mut Context) -> Result<(), ScriptError> {
    run_with_limit(code, context, TIME_LIMIT)
}

const PRELUDE: &str = r#"
const __s = JSON.parse(__input);
const __text = (v) => (typeof v === "string" ? v : JSON.stringify(v));
const __parse = (t) => { try { return JSON.parse(t); } catch (e) { return t; } };
const __short = (t) => { const c = [...t]; return c.length > __shown ? c.slice(0, __shown).join("") + "…" : t; };
const __name = (n) => {
  if (!n) throw new Error("A variable needs a name.");
  if (!/^[\w-.]*$/.test(n)) {
    throw new Error(`Variable name: "${n}" contains invalid characters! Names must only contain alpha-numeric characters, "-", "_", "."`);
  }
};
const __show = (v) => {
  if (typeof v === "string") return v;
  if (typeof v === "bigint") return `${v}n`;
  if (typeof v === "number") return String(v);
  if (v instanceof Error) return String(v);
  try { return JSON.stringify(v, (_, x) => (typeof x === "bigint" ? `${x}n` : x)) ?? String(v); } catch (e) { return String(v); }
};
const __print = (level) => (...a) => { __s.console.push([level, a.map(__show).join(" ")]); };
globalThis.console = { log: __print("log"), info: __print("log"), warn: __print("warn"), error: __print("error") };
globalThis.bru = {};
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
const __chai = () => {
  delete globalThis.expect;
  delete globalThis.assert;
  (0, eval)(__chaiSource);
  globalThis.expect = chai.expect;
  globalThis.assert = chai.assert;
  chai.use(__checks);
};
for (const name of ["expect", "assert"]) {
  Object.defineProperty(globalThis, name, { configurable: true, get: () => { __chai(); return globalThis[name]; } });
}
globalThis.test = async (name, fn) => {
  try {
    await fn();
    __s.tests.push([String(name), "", "passed"]);
  } catch (e) {
    __s.tests.push([String(name), String(e && e.message !== undefined ? e.message : e), "failed"]);
  }
};
"#;

fn pairs(list: &[(String, String)]) -> Value {
    Value::Array(list.iter().map(|(k, v)| json!([k, v])).collect())
}

fn input(context: &Context) -> String {
    let response = context.response.as_ref().map(|r| {
        json!({
            "status": r.status,
            "statusText": r.status_text,
            "url": r.url,
            "headers": pairs(&r.headers),
            "body": r.body,
            "time": r.time_ms,
            "size": r.size,
        })
    });
    let info = &context.info;
    let scopes = &context.scopes;
    let earlier = context.tests.iter().skip(context.phase_start);
    let earlier: Vec<_> = earlier
        .map(|test| json!([test.name, test.detail, test.outcome.word()]))
        .collect();
    json!({
        "info": {
            "name": info.name,
            "tags": info.tags,
            "auth": info.auth,
            "mode": info.mode,
            "pathParams": pairs(&info.path_params),
            "environment": info.environment,
            "collection": info.collection,
            "folder": info.folder,
            "iteration": info.iteration,
        },
        "req": {
            "method": context.request.method,
            "url": context.request.url,
            "headers": pairs(&context.request.headers),
            "body": context.request.body,
            "timeout": context.request.timeout_ms,
            "maxRedirects": context.request.max_redirects,
            "raw": context.request.raw_response,
        },
        "res": response,
        "scopes": {
            "process": scopes.process_env,
            "global": scopes.global,
            "collection": scopes.collection,
            "environment": scopes.environment,
            "folder": scopes.folder,
            "request": scopes.request,
            "runtime": scopes.runtime,
            "iteration": scopes.iteration,
            "prompts": scopes.prompts,
        },
        "changes": { "runtime": {}, "global": {}, "environment": {}, "collection": {}, "iteration": {} },
        "console": [],
        "tests": [],
        "earlier": earlier,
        "assertions": context.assertions,
        "visuals": context.visuals,
        "flow": {
            "skip": context.flow.skip,
            "stop": context.flow.stop,
            "next": context.flow.next.as_ref().map(|name| [name]),
        },
    })
    .to_string()
}

fn value_changes(changes: &Value) -> ValueChanges {
    let changes = changes.as_object().into_iter().flatten();
    changes
        .map(|(name, value)| (name.clone(), value.get(0).cloned()))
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
    context.request.timeout_ms = request["timeout"].as_u64().unwrap_or_default();
    context.request.max_redirects = request["maxRedirects"].as_u64();
    context.request.raw_response = request["raw"] == Value::Bool(true);
    if let Some(response) = &mut context.response {
        response.body = state["res"]["body"].as_str().unwrap_or_default().into();
    }
    let changes = Changes {
        runtime: value_changes(&state["changes"]["runtime"]),
        global: value_changes(&state["changes"]["global"]),
        environment: value_changes(&state["changes"]["environment"]),
        collection: value_changes(&state["changes"]["collection"]),
        iteration: value_changes(&state["changes"]["iteration"]),
    };
    changes.apply(&mut context.scopes);
    context.changes.extend(changes);
    let visuals = state["visuals"].as_array();
    context.visuals = visuals.cloned().unwrap_or_default();
    let flow = &state["flow"];
    context.flow = Flow {
        skip: flow["skip"] == true,
        stop: flow["stop"] == true,
        next: flow["next"]
            .as_array()
            .map(|name| name[0].as_str().map(String::from)),
    };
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
    context.tests.extend(
        state["tests"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| Check {
                name: row[0].as_str().unwrap_or_default().into(),
                detail: row[1].as_str().unwrap_or_default().into(),
                outcome: match row[2].as_str() {
                    Some("passed") => Outcome::Passed,
                    Some("failed") => Outcome::Failed,
                    _ => Outcome::Unsupported,
                },
            }),
    );
}

fn line_of(stack: &str) -> Option<u32> {
    let place = stack.split_once("(script:");
    let (_, rest) = place.or_else(|| stack.split_once(" script:"))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn too_long(limit: Duration) -> ScriptError {
    ScriptError {
        line: None,
        message: format!(
            "The script ran longer than {} seconds.",
            limit.as_secs_f64()
        ),
    }
}

fn error_of(error: CaughtError<'_>, limit: Duration, timed_out: bool) -> ScriptError {
    if timed_out {
        return too_long(limit);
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
        CaughtError::Error(rquickjs::Error::WouldBlock) => ScriptError {
            line: None,
            message: "The script waits for a result that never comes.".into(),
        },
        CaughtError::Error(error) => ScriptError {
            line: None,
            message: error.to_string(),
        },
    }
}

fn evaluate<'js>(ctx: &Ctx<'js>, code: &str) -> rquickjs::Result<Promise<'js>> {
    let mut options = EvalOptions::default();
    options.global = true;
    options.strict = false;
    options.filename = Some("script".into());
    ctx.eval_with_options(format!("(async () => {{{code}\n}})()"), options)
}

pub fn run_with_limit(
    code: &str,
    context: &mut Context,
    limit: Duration,
) -> Result<(), ScriptError> {
    Machine::new(context, "[]", limit).run(code, context)
}

pub struct FailHandler(Machine);

pub fn run_before(code: &str, context: &mut Context) -> Result<Option<FailHandler>, ScriptError> {
    let machine = Machine::new(context, "[]", TIME_LIMIT);
    machine.run(code, context)?;
    let is_set: bool = machine
        .js
        .with(|ctx| ctx.eval("typeof __s.fail === 'function'"))
        .expect("the handler is checked");
    Ok(is_set.then_some(FailHandler(machine)))
}

impl FailHandler {
    pub fn call(&self, message: &str, context: &mut Context) -> Result<(), ScriptError> {
        let machine = &self.0;
        machine.js.with(|ctx| {
            ctx.globals()
                .set("__input", input(context))
                .expect("input is set");
            ctx.eval::<(), _>("__s.refresh(__input)")
                .expect("the state is new");
        });
        let code = format!("await __s.fail(new Error({}));", Value::from(message));
        machine.deadline.set(Instant::now() + machine.limit);
        machine.run(&code, context)
    }
}

fn reply(answer: Result<Value, String>) -> String {
    match answer {
        Ok(value) => json!({ "value": value }),
        Err(error) => json!({ "error": error }),
    }
    .to_string()
}

struct Machine {
    js: JsContext,
    runtime: Runtime,
    deadline: Rc<Cell<Instant>>,
    limit: Duration,
}

impl Machine {
    fn new(context: &Context, assertions: &str, limit: Duration) -> Self {
        let runtime = Runtime::new().expect("QuickJS starts");
        let body = context.response.as_ref().map_or(0, |r| r.body.len());
        let bodies = body + context.request.body.as_ref().map_or(0, String::len);
        runtime.set_memory_limit(MEMORY_LIMIT + 32 * bodies);
        runtime.set_max_stack_size(1024 * 1024);
        let deadline = Rc::new(Cell::new(Instant::now() + limit));
        let clock = deadline.clone();
        let host_clock = deadline.clone();
        let host = context.host.clone();
        let ask = move |call: String, input: String| {
            let start = Instant::now();
            let input = serde_json::from_str(&input).unwrap_or_default();
            let answer = match &host {
                Some(host) => host(&call, &input),
                None => Err("This function is not available here.".into()),
            };
            host_clock.set(host_clock.get() + start.elapsed());
            reply(answer)
        };
        let root = context.info.folder.clone();
        let response = context.response.clone();
        let native = move |call: String, input: String| {
            let input = serde_json::from_str(&input).unwrap_or_default();
            reply(native::call(&call, &input, &root, response.as_ref()))
        };
        let left = Cell::new(SLEEP_LIMIT);
        let sleep = move |ms: f64| {
            let wanted = Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default();
            let allowed = wanted <= left.get();
            if allowed {
                thread::sleep(wanted);
                left.set(left.get() - wanted);
                clock.set(clock.get() + wanted);
            }
            allowed
        };
        let fill = |text: String, variables: String| {
            let variables = serde_json::from_str(&variables).unwrap_or_default();
            engine::interpolate_text(&text, &variables)
        };
        let js = JsContext::full(&runtime).expect("QuickJS context starts");
        js.with(|ctx| {
            let globals = ctx.globals();
            globals
                .set("__input", input(context))
                .expect("input is set");
            globals.set("__shown", SHOWN).expect("limit is set");
            globals.set("__chaiSource", CHAI).expect("Chai is set");
            globals
                .set("__assertions", assertions)
                .expect("assertions are set");
            globals
                .set("__sleep", Function::new(ctx.clone(), sleep))
                .expect("sleep is set");
            globals
                .set("__ask", Function::new(ctx.clone(), ask))
                .expect("the host is set");
            globals
                .set("__native", Function::new(ctx.clone(), native))
                .expect("the functions are set");
            globals
                .set("__libraries", LIBRARIES)
                .expect("the libraries are set");
            globals
                .set("__fill", Function::new(ctx.clone(), fill))
                .expect("fill is set");
            ctx.eval::<(), _>(PRELUDE).expect("prelude runs");
            ctx.eval::<(), _>(FUNCTIONS).expect("functions run");
        });
        Self {
            js,
            runtime,
            deadline,
            limit,
        }
    }

    fn run(&self, code: &str, context: &mut Context) -> Result<(), ScriptError> {
        let limit = self.limit;
        let clock = self.deadline.clone();
        let late = move || Instant::now() > clock.get();
        self.runtime
            .set_interrupt_handler(Some(Box::new(late.clone())));
        let started = self.js.with(|ctx| {
            evaluate(&ctx, code)
                .and_then(|promise| ctx.globals().set("__promise", promise))
                .catch(&ctx)
                .map_err(|e| error_of(e, limit, late()))
        });
        loop {
            self.js.with(|ctx| drop(ctx.drain_jobs()));
            let more = self.js.with(|ctx| ctx.eval("__s.tick()"));
            if late() || !more.unwrap_or(false) {
                break;
            }
        }
        let timed_out = late();
        self.runtime.set_interrupt_handler(None);
        self.js.with(|ctx| {
            let state: rquickjs::Result<String> = ctx.eval(STATE);
            let state = state.catch(&ctx).map_err(|e| error_of(e, limit, false))?;
            apply(
                &serde_json::from_str(&state).expect("state is JSON"),
                context,
            );
            started?;
            if timed_out {
                return Err(too_long(limit));
            }
            let promise: Promise = ctx.globals().get("__promise").expect("promise is set");
            promise
                .result::<()>()
                .unwrap_or(Err(rquickjs::Error::WouldBlock))
                .catch(&ctx)
                .map_err(|e| error_of(e, limit, timed_out))
        })
    }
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
