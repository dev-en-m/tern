use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use collection::{Environment, SecretStore, import_collection};
use rquickjs::prelude::Func;
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Exception, Function, Promise, Runtime};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

const CONVERTERS: &str = include_str!("../vendor/converters.js");
const TIME_LIMIT: Duration = Duration::from_secs(300);
const FILE_LIMIT: u64 = 10 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct Import {
    pub collection: Option<Value>,
    pub environments: Vec<Environment>,
    pub notes: Vec<String>,
    #[serde(default)]
    files: Vec<(PathBuf, String)>,
    #[serde(skip)]
    copies: Vec<PathBuf>,
    #[serde(skip)]
    source: PathBuf,
}

impl Import {
    pub fn save(&self, parent: &Path, store: &dyn SecretStore) -> Result<PathBuf, String> {
        let document = self.collection.as_ref().ok_or("There is no collection.")?;
        let is_inside = |parent: PathBuf| parent.starts_with(&self.source);
        if self.source.is_absolute() && parent.canonicalize().is_ok_and(is_inside) {
            return Err("Select a folder that is not in the .bru collection.".into());
        }
        let root = import_collection(parent, document, &self.environments, store)
            .map_err(|e| e.to_string())?;
        self.write(&root).map_err(|e| {
            let _ = fs::remove_dir_all(&root);
            format!("cannot write {}: {e}", root.display())
        })?;
        Ok(root)
    }

    fn write(&self, root: &Path) -> io::Result<()> {
        for path in &self.copies {
            let source = self.source.join(path);
            if source.is_dir() {
                fs::create_dir(root.join(path))?;
            } else {
                fs::copy(&source, root.join(path))?;
            }
        }
        for (path, text) in &self.files {
            fs::write(root.join(path), text)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Found {
    files: Vec<(String, String)>,
    copies: Vec<PathBuf>,
    left: Vec<String>,
}

fn walk(root: &Path, folder: &Path, ignore: &[Value], found: &mut Found) -> io::Result<()> {
    let mut entries = fs::read_dir(root.join(folder))?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = folder.join(entry.file_name());
        let in_root = folder == Path::new("");
        if [".git", "node_modules"].contains(&&*name) || (in_root && name == "bruno.json") {
            continue;
        }
        let source = entry.path();
        let is_link = entry.file_type()?.is_symlink();
        let is_bru = name.ends_with(".bru");
        if ignore.iter().any(|item| *item == name)
            || name.ends_with(".yml")
            || (name == "collection.bru" && !in_root)
            || (is_link && !source.is_file())
        {
            found.left.push(path.display().to_string());
        } else if source.is_dir() {
            found.copies.push(path.clone());
            walk(root, &path, ignore, found)?;
        } else if is_bru {
            let bytes = fs::read(&source)?;
            let text = String::from_utf8_lossy(&bytes);
            let text = text.trim_start_matches('\u{feff}').to_string();
            found
                .files
                .push((path.to_string_lossy().into_owned(), text));
        } else {
            found.copies.push(path);
        }
    }
    Ok(())
}

fn read_bru(root: &Path) -> Result<Import, String> {
    let config =
        fs::read_to_string(root.join("bruno.json")).map_err(|e| format!("bruno.json: {e}"))?;
    let config: Map<String, Value> = serde_json::from_str(config.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("bruno.json: {e}"))?;
    let ignore = config.get("ignore").and_then(Value::as_array);
    let mut found = Found::default();
    walk(
        root,
        Path::new(""),
        ignore.map_or(&[], Vec::as_slice),
        &mut found,
    )
    .map_err(|e| e.to_string())?;
    let input = json!([config, found.files]).to_string();
    let mut import: Import = start(&input, None, Some("bru"), TIME_LIMIT)?;
    if !found.left.is_empty() {
        let note = format!("Not copied: {}.", found.left.join(", "));
        import.notes.push(note);
    }
    import.copies = found.copies;
    import.source = root.to_path_buf();
    Ok(import)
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
    if path.is_dir() {
        let root = path.canonicalize().map_err(|e| e.to_string());
        return root
            .and_then(|root| read_bru(&root))
            .map_err(|message| format!("cannot import {}: {message}", path.display()));
    }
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
