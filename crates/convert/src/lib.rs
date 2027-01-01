use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use collection::Environment;
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Function, Promise, Runtime};
use serde::Deserialize;
use serde_json::Value;

const CONVERTERS: &str = include_str!("../vendor/converters.js");
const TIME_LIMIT: Duration = Duration::from_secs(300);

#[derive(Debug, Deserialize)]
pub struct Import {
    pub collection: Option<Value>,
    pub environments: Vec<Environment>,
    pub notes: Vec<String>,
}

pub fn read(path: &Path) -> Result<Import, String> {
    fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| convert(&String::from_utf8_lossy(&bytes)))
        .map_err(|message| format!("cannot import {}: {message}", path.display()))
}

pub fn convert(text: &str) -> Result<Import, String> {
    convert_within(text, TIME_LIMIT)
}

pub fn convert_within(text: &str, limit: Duration) -> Result<Import, String> {
    let text = text.trim_start_matches('\u{feff}');
    thread::scope(|scope| {
        let thread = thread::Builder::new().stack_size(16 * 1024 * 1024);
        let work = thread.spawn_scoped(scope, || run(text, limit));
        work.expect("the thread starts")
            .join()
            .expect("the conversion ends")
    })
}

fn run(text: &str, limit: Duration) -> Result<Import, String> {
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
        let json = call(&ctx, text).catch(&ctx).map_err(|e| match e {
            CaughtError::Exception(e) if Instant::now() <= end => e.message().unwrap_or_default(),
            _ => "The conversion takes too long.".into(),
        })?;
        serde_json::from_str(&json).map_err(|e| e.to_string())
    })
}

fn call(ctx: &Ctx, text: &str) -> rquickjs::Result<String> {
    let convert: Function = ctx.globals().get("convert")?;
    convert.call::<_, Promise>((text,))?.finish()
}
