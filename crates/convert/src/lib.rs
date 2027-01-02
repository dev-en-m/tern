use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use collection::Environment;
use rquickjs::prelude::Func;
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Exception, Function, Promise, Runtime};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

const CONVERTERS: &str = include_str!("../vendor/converters.js");
const TIME_LIMIT: Duration = Duration::from_secs(300);
const FILE_LIMIT: u64 = 10 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct Import {
    pub collection: Option<Value>,
    pub environments: Vec<Environment>,
    pub notes: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Postman {
    pub file: String,
    pub notes: Vec<String>,
}

pub fn to_postman(document: &Value) -> Result<Postman, String> {
    start(&document.to_string(), None, Some("postman"), TIME_LIMIT)
}

pub fn read(path: &Path, options: &Value) -> Result<Import, String> {
    fs::read(path)
        .and_then(|bytes| Ok((bytes, path.canonicalize()?)))
        .map_err(|e| e.to_string())
        .and_then(|(bytes, path)| {
            let text = String::from_utf8_lossy(&bytes);
            let options = (!options.is_null()).then(|| options.to_string());
            start(&text, Some(&path), options.as_deref(), TIME_LIMIT)
        })
        .map_err(|message| format!("cannot import {}: {message}", path.display()))
}

pub fn convert(text: &str) -> Result<Import, String> {
    convert_within(text, TIME_LIMIT)
}

pub fn convert_within(text: &str, limit: Duration) -> Result<Import, String> {
    start(text, None, None, limit)
}

fn start<T: DeserializeOwned + Send>(
    text: &str,
    source: Option<&Path>,
    options: Option<&str>,
    limit: Duration,
) -> Result<T, String> {
    let text = text.trim_start_matches('\u{feff}');
    thread::scope(|scope| {
        let thread = thread::Builder::new().stack_size(16 * 1024 * 1024);
        let work = thread.spawn_scoped(scope, || run(text, source, options, limit));
        work.expect("the thread starts")
            .join()
            .expect("the conversion ends")
    })
}

fn run<T: DeserializeOwned>(
    text: &str,
    source: Option<&Path>,
    options: Option<&str>,
    limit: Duration,
) -> Result<T, String> {
    let runtime = Runtime::new().expect("QuickJS starts");
    runtime.set_memory_limit(512 * 1024 * 1024);
    runtime.set_max_stack_size(8 * 1024 * 1024);
    let context = Context::full(&runtime).expect("QuickJS context starts");
    context.with(|ctx| {
        ctx.eval::<(), _>(CONVERTERS).expect("the converters load");
    });
    let end = Instant::now() + limit;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > end)));
    context.with(|ctx| {
        let call = call(&ctx, text, source, options);
        let json = call.catch(&ctx).map_err(|e| match e {
            CaughtError::Exception(e) if Instant::now() <= end => e.message().unwrap_or_default(),
            _ => "The conversion takes too long.".into(),
        })?;
        serde_json::from_str(&json).map_err(|e| e.to_string())
    })
}

fn call(
    ctx: &Ctx,
    text: &str,
    source: Option<&Path>,
    options: Option<&str>,
) -> rquickjs::Result<String> {
    let folder = source.and_then(Path::parent).map(Path::to_path_buf);
    let reader = move |ctx: Ctx, base: String, names: Vec<String>| {
        open(folder.as_deref(), Path::new(&base), &names)
            .map_err(|message| Exception::throw_message(&ctx, &message))
    };
    let source = source.map(|path| path.to_string_lossy().into_owned());
    let convert: Function = ctx.globals().get("convert")?;
    convert
        .call::<_, Promise>((text, source, options, Func::from(reader)))?
        .finish()
}

fn open(folder: Option<&Path>, base: &Path, names: &[String]) -> Result<Vec<String>, String> {
    let near = base.parent().unwrap_or(base);
    let mut paths = names.iter().map(|name| near.join(name).canonicalize());
    let path = paths.find_map(Result::ok);
    let path = path.ok_or("the file does not exist")?;
    let is_schema = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xsd") || e.eq_ignore_ascii_case("wsdl"));
    if !is_schema && !folder.is_some_and(|folder| path.starts_with(folder)) {
        return Err("the file is outside the folder of the specification".into());
    }
    let size = fs::metadata(&path).map_or(0, |data| data.len());
    if size > FILE_LIMIT {
        return Err("the file is larger than 10 MB".into());
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}').to_string();
    Ok(vec![path.to_string_lossy().into_owned(), text])
}
