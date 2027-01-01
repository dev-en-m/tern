use std::path::Path;

use collection::{MemoryStore, import_collection};

use crate::say;

#[derive(Default)]
struct Args {
    source: Option<String>,
    output: Option<String>,
    name: Option<String>,
    environments: Vec<String>,
}

fn parse(words: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    let mut words = words.peekable();
    words.next_if(|word| ["postman", "insomnia"].contains(&word.as_str()));
    while let Some(word) = words.next() {
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (word.as_str(), None),
        };
        if !["--source", "--output", "--collection-name", "--env"].contains(&flag) {
            return Err(format!("Unknown argument: {word}"));
        }
        let value = inline
            .or_else(|| words.next())
            .ok_or_else(|| format!("{flag} needs a value."))?;
        match flag {
            "--source" => args.source = Some(value),
            "--output" => args.output = Some(value),
            "--collection-name" => args.name = Some(value),
            _ => args.environments.push(value),
        }
    }
    Ok(args)
}

pub fn import(words: impl Iterator<Item = String>) -> Result<bool, String> {
    let args = parse(words)?;
    let source = args.source.ok_or("--source is missing.")?;
    let output = args.output.ok_or("--output is missing.")?;
    let mut import = convert::read(Path::new(&source))?;
    let document = import.collection.as_mut();
    let document = document.ok_or_else(|| format!("{source} has no collection."))?;
    if let Some(name) = args.name {
        document["info"]["name"] = name.into();
    }
    for file in args.environments {
        let more = convert::read(Path::new(&file))?;
        import.environments.extend(more.environments);
    }
    let store = MemoryStore::default();
    let root = import_collection(Path::new(&output), document, &import.environments, &store)
        .map_err(|e| e.to_string())?;
    say(&format!("Created {}", root.display()));
    for note in &import.notes {
        say(&format!("  note: {note}"));
    }
    let mut variables = import.environments.iter().flat_map(|e| &e.variables);
    if variables.any(|v| v.secret == Some(true)) {
        say("  note: The values of secret variables are not saved. Set them in the window.");
    }
    Ok(true)
}
