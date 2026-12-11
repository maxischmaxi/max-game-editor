//! The operations of the editor as commands: `mge_editor <group> <verb> [--key value]…`.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{Map, Value, json};

use crate::{
    headless::{OpenError, Session},
    mcp::{
        self, Docked, bridge,
        bridge::Lost,
        discovery::{self, Instance},
    },
    ops::{self, OpError, OpSpec, Reply},
    project::Project,
};

/// The operation failed.
pub const FAILED: i32 = 1;
/// The command line is wrong.
pub const USAGE: i32 = 2;
/// There is no project, or it cannot be opened.
pub const NO_PROJECT: i32 = 3;
/// The operation needs an editor with a window.
pub const LIVE_ONLY: i32 = 4;
pub const TIMEOUT: i32 = 5;

/// Seconds a command may take unless `--timeout` says otherwise.
const PATIENCE: u64 = 600;

const GLOBALS: &str = "\
  --project <folder>   the project, default: the one the current folder is in
  --headless           open the project here even when an editor has it open
  --json               print the answer as json
  --args <json|@file>  the arguments as one json object, flags come on top
  --no-save            leave what changed unsaved (it is lost without a window)
  --out <file.png>     where a picture of the answer goes
  --timeout <seconds>  give up after this long, default 600
  --help               explain the group or the command";

/// Runs the command line when it names a command, and answers with the exit code.
pub fn try_run(args: &[String]) -> Option<i32> {
    let first = args.get(1)?.as_str();
    if matches!(first, "help" | "--help" | "-h") {
        println!("{}", overview());
        return Some(0);
    }
    if first == "docs-site" {
        let Some(folder) = args.get(2) else {
            eprintln!("mge_editor docs-site <folder>: writes the documentation site");
            return Some(USAGE);
        };
        return Some(match crate::docs_site::write(Path::new(folder)) {
            Ok(pages) => {
                println!("{pages} pages in {folder}, open {folder}/index.html");
                0
            }
            Err(error) => {
                eprintln!("{folder}: {error}");
                FAILED
            }
        });
    }
    if first == "mcp" {
        return Some(crate::mcp::run(&args[2..]));
    }
    if first == "agents" {
        return Some(crate::agents::cli::agents(&args[2..]));
    }
    if first == "skill" {
        return Some(crate::agents::cli::skill(&args[2..]));
    }
    if !ops::groups().contains(&first) {
        // `editor state` would open a new project named editor
        let swapped = (args.get(2)).and_then(|group| {
            ops::all().find(|spec| spec.group == group.as_str() && spec.verb == first)
        });
        if let Some(spec) = swapped
            && !Path::new(first).exists()
        {
            eprintln!(
                "the group comes first: mge_editor {} {}",
                spec.group, spec.verb
            );
            return Some(USAGE);
        }
        // `undo --project x` would open a new project named undo
        let verbs: Vec<_> = ops::all().filter(|spec| spec.verb == first).collect();
        let flags = args[2..].iter().any(|word| word.starts_with("--"));
        if !verbs.is_empty() && flags && !Path::new(first).exists() {
            let names: Vec<String> = (verbs.iter())
                .map(|spec| format!("mge_editor {} {}", spec.group, spec.verb))
                .collect();
            eprintln!("{first} is not a project, meant was {}", names.join(" or "));
            return Some(USAGE);
        }
        return None;
    }
    Some(match command(first, &args[2..]) {
        Ok(()) => 0,
        Err(failure) => {
            if !failure.text.is_empty() {
                eprintln!("{}", failure.text);
            }
            failure.code
        }
    })
}

struct Failure {
    code: i32,
    text: String,
}

fn usage(text: impl Into<String>) -> Failure {
    Failure {
        code: USAGE,
        text: format!("error: {}", text.into()),
    }
}

/// What the command line says next to the arguments of the operation.
#[derive(Default)]
struct Options {
    project: Option<PathBuf>,
    json: bool,
    headless: bool,
    no_save: bool,
    out: Option<PathBuf>,
    timeout: Option<u64>,
}

fn command(group: &str, rest: &[String]) -> Result<(), Failure> {
    let verb = rest
        .first()
        .map(String::as_str)
        .filter(|word| !word.starts_with("--"));
    let Some(verb) = verb else {
        println!("{}", group_help(group));
        return Ok(());
    };
    let Some(spec) = ops::all().find(|spec| spec.group == group && spec.verb == verb) else {
        return Err(usage(format!(
            "{group} has no command {verb:?}\n\n{}",
            group_help(group)
        )));
    };
    let rest = &rest[1..];
    if rest
        .iter()
        .any(|word| matches!(word.as_str(), "--help" | "-h"))
    {
        println!("{}", command_help(spec));
        return Ok(());
    }
    let (args, options) = arguments(spec, rest)?;
    // a call by name is the operation it names
    let (name, args) =
        ops::meta::unwrap(spec.name, args).map_err(|error| failure(USAGE, &error, &options))?;
    let spec = ops::find(&name).unwrap_or(spec);
    if ops::meta::standalone(spec.name) {
        let reply = ops::meta::answer(spec.name, ops::Mode::Headless, args)
            .map_err(|error| failure(FAILED, &error, &options))?;
        return show(&reply, &options);
    }
    if spec.name == ops::project::CREATE {
        let reply =
            ops::project::create(args).map_err(|error| failure(FAILED, &error, &options))?;
        return show(&reply, &options);
    }
    let root = match &options.project {
        Some(root) => root.clone(),
        None => nearest_project().ok_or_else(|| Failure {
            code: NO_PROJECT,
            text: "error: the current folder is in no project, name one with --project".to_owned(),
        })?,
    };
    let timeout = Duration::from_secs(options.timeout.unwrap_or(PATIENCE));
    if !options.headless {
        match mcp::dock(&root, None) {
            // the editor that has it open does the work, and saves when it is told to
            Some(Docked::To(instance)) => {
                let reply = remote(&instance, spec.name, args, timeout, &options)?;
                return show(&reply, &options);
            }
            Some(Docked::Closed(why)) => {
                return Err(Failure {
                    code: NO_PROJECT,
                    text: format!("error: {why}"),
                });
            }
            None => {}
        }
    }
    let mut session = Session::open(&root).map_err(|error| Failure {
        code: NO_PROJECT,
        text: match error {
            OpenError::NoProject(text) | OpenError::Broken(text) => format!("error: {text}"),
        },
    })?;
    let reply = call(&mut session, spec.name, args, timeout, &options)?;
    // without a window nothing else would ever write it
    if !spec.read_only && !options.no_save && spec.name != "save" {
        call(&mut session, "save", json!({}), timeout, &options)?;
    }
    show(&reply, &options)
}

fn call(
    session: &mut Session,
    op: &str,
    args: Value,
    timeout: Duration,
    options: &Options,
) -> Result<Reply, Failure> {
    let result = session
        .call(op, args, Some(timeout))
        .map_err(|_| late(op, timeout, options))?;
    answered(result, options)
}

fn late(op: &str, timeout: Duration, options: &Options) -> Failure {
    let error = OpError {
        code: "timeout",
        message: format!("{op} took longer than {} seconds", timeout.as_secs()),
    };
    failure(TIMEOUT, &error, options)
}

/// Runs an operation in the editor that has the project open.
fn remote(
    instance: &Instance,
    op: &str,
    args: Value,
    timeout: Duration,
    options: &Options,
) -> Result<Reply, Failure> {
    let result = bridge::call(instance, op, args, timeout).map_err(|lost| match lost {
        Lost::TimedOut => late(op, timeout, options),
        Lost::Unreachable(why) => {
            discovery::forget(instance);
            Failure {
                code: NO_PROJECT,
                text: format!("error: could not reach the editor that has the project open: {why}"),
            }
        }
    })?;
    answered(result, options)
}

fn answered(result: ops::OpResult, options: &Options) -> Result<Reply, Failure> {
    result.map_err(|error| {
        let code = match error.code {
            OpError::LIVE_ONLY => LIVE_ONLY,
            _ => FAILED,
        };
        failure(code, &error, options)
    })
}

fn failure(code: i32, error: &OpError, options: &Options) -> Failure {
    let text = match options.json {
        true => json!({"error": {"code": error.code, "message": error.message}}).to_string(),
        false => format!("error: {}", error.message),
    };
    Failure { code, text }
}

fn show(reply: &Reply, options: &Options) -> Result<(), Failure> {
    let mut written = None;
    if let Some(picture) = reply.images.first() {
        match &options.out {
            Some(out) => {
                std::fs::write(out, &picture.0).map_err(|error| Failure {
                    code: FAILED,
                    text: format!("error: could not write {}: {error}", out.display()),
                })?;
                written = Some(out);
            }
            None => eprintln!("the answer has a picture, --out <file.png> keeps it"),
        }
    }
    if options.json {
        let text = serde_json::to_string_pretty(&reply.structured).unwrap_or_default();
        println!("{text}");
    } else {
        if !reply.text.is_empty() {
            println!("{}", reply.text);
        }
        if let Some(out) = written {
            println!("wrote {}", out.display());
        }
    }
    Ok(())
}

/// The project the current folder is in.
pub fn nearest_project() -> Option<PathBuf> {
    let here = std::env::current_dir().ok()?;
    here.ancestors()
        .find(|folder| Project::is_project(folder))
        .map(Path::to_path_buf)
}

/// Splits `--key value` and `--key=value` into the arguments of the operation and the rest.
fn arguments(spec: &OpSpec, words: &[String]) -> Result<(Value, Options), Failure> {
    let schema = (spec.input_schema)();
    let none = Map::new();
    let properties = schema["properties"].as_object().unwrap_or(&none);
    let mut options = Options::default();
    let mut base = Map::new();
    let mut args = Map::new();
    let mut words = words.iter().map(String::as_str).peekable();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else {
            return Err(usage(format!(
                "{word:?} belongs to no flag, arguments are written --key value"
            )));
        };
        let (flag, mut inline) = match flag.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (flag, None),
        };
        // the value of a flag, the next word unless it was written with =
        let mut value = |what: &str| -> Result<String, Failure> {
            if let Some(value) = inline.take() {
                return Ok(value.to_owned());
            }
            words
                .next()
                .map(str::to_owned)
                .ok_or_else(|| usage(format!("--{flag} needs {what}")))
        };
        match flag {
            "project" => options.project = Some(PathBuf::from(value("a folder")?)),
            "out" => options.out = Some(PathBuf::from(value("a file")?)),
            "timeout" => {
                let text = value("seconds")?;
                let seconds = text
                    .parse()
                    .map_err(|_| usage(format!("--timeout {text:?} is no number of seconds")))?;
                options.timeout = Some(seconds);
            }
            "args" => {
                let text = value("json or @file")?;
                match json_of(&text).map_err(|error| usage(format!("--args: {error}")))? {
                    Value::Object(fields) => base = fields,
                    _ => return Err(usage("--args is a json object")),
                }
            }
            "headless" => options.headless = true,
            "json" => options.json = true,
            "no-save" => options.no_save = true,
            _ => {
                let key = flag.replace('-', "_");
                let Some(property) = properties.get(&key) else {
                    return Err(usage(format!(
                        "{} {} has no --{flag}\n\n{}",
                        spec.group,
                        spec.verb,
                        command_help(spec)
                    )));
                };
                let kinds = kinds_of(property);
                let typed = if kinds == ["boolean"] {
                    // a switch stands alone, or says =false or false after it
                    let after = (inline.is_none())
                        .then(|| words.next_if(|word| matches!(*word, "true" | "false")))
                        .flatten();
                    match inline.take().or(after) {
                        None => Value::Bool(true),
                        Some("true") => Value::Bool(true),
                        Some("false") => Value::Bool(false),
                        Some(other) => {
                            return Err(usage(format!("--{flag} is true or false, not {other:?}")));
                        }
                    }
                } else {
                    let text = value("a value")?;
                    typed(&text, property).map_err(|error| usage(format!("--{flag}: {error}")))?
                };
                args.insert(key, typed);
            }
        }
    }
    base.extend(args);
    Ok((Value::Object(base), options))
}

/// The types a property of a schema allows.
pub(crate) fn kinds_of(property: &Value) -> Vec<&str> {
    match &property["type"] {
        Value::String(kind) => vec![kind.as_str()],
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// Json from a word, or from the file `@file` names.
fn json_of(text: &str) -> Result<Value, String> {
    let read;
    let text = match text.strip_prefix('@') {
        Some(file) => {
            read = std::fs::read_to_string(file)
                .map_err(|error| format!("could not read {file}: {error}"))?;
            read.as_str()
        }
        None => text,
    };
    serde_json::from_str(text).map_err(|error| format!("that is not json: {error}"))
}

/// A word of the command line as the value its property takes.
fn typed(text: &str, property: &Value) -> Result<Value, String> {
    let kinds = kinds_of(property);
    if kinds.contains(&"null") && matches!(text, "null" | "none") {
        return Ok(Value::Null);
    }
    if kinds.contains(&"integer")
        && let Ok(number) = text.parse::<i64>()
    {
        return Ok(json!(number));
    }
    if kinds.contains(&"number")
        && let Ok(number) = text.parse::<f64>()
    {
        return Ok(json!(number));
    }
    if kinds.contains(&"boolean")
        && let Ok(flag) = text.parse::<bool>()
    {
        return Ok(json!(flag));
    }
    if kinds.contains(&"array") {
        if text.trim_start().starts_with('[') || text.starts_with('@') {
            return json_of(text);
        }
        // a list may be written a,b,c
        return text
            .split(',')
            .map(|item| typed(item.trim(), &property["items"]))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array);
    }
    if kinds.contains(&"object") {
        return json_of(text);
    }
    if kinds.contains(&"string") {
        return Ok(json!(text));
    }
    if kinds.is_empty() {
        // anything goes: json when it is some, text when not
        let looks_like_json = text.starts_with('@') || text.starts_with(['{', '[', '"']);
        return match looks_like_json {
            true => json_of(text),
            false => Ok(serde_json::from_str(text).unwrap_or_else(|_| json!(text))),
        };
    }
    Err(format!("{text:?} is no {}", kinds.join(" or ")))
}

fn overview() -> String {
    let mut text = String::from(
        "mge_editor                          the launcher\n\
         mge_editor <project>                the editor on a project\n\
         mge_editor <group> <command> […]    one operation on a project, without a window\n\
         mge_editor mcp                      the operations as tools for an agent, see mcp --help\n\
         mge_editor agents                   the coding agents found, see agents --help\n\
         mge_editor skill write <folder>     writes the skill for agents into a folder\n\
         mge_editor docs-site <folder>       writes the documentation site\n\n\
         groups:\n",
    );
    for group in ops::groups() {
        let verbs: Vec<&str> = ops::all()
            .filter(|spec| spec.group == group)
            .map(|spec| spec.verb)
            .collect();
        text.push_str(&format!("  {group:<10} {}\n", verbs.join(", ")));
    }
    text.push_str(
        "\nmge_editor <group> --help lists the commands of a group.\n\nflags of every command:\n",
    );
    text.push_str(GLOBALS);
    text
}

fn group_help(group: &str) -> String {
    let mut text = format!("commands of {group}:\n");
    for spec in ops::all().filter(|spec| spec.group == group) {
        text.push_str(&format!("  {:<12} {}\n", spec.verb, spec.title));
    }
    text.push_str(&format!(
        "\nmge_editor {group} <command> --help explains one."
    ));
    text
}

fn command_help(spec: &OpSpec) -> String {
    let schema = (spec.input_schema)();
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut text = format!(
        "mge_editor {} {}   ({})\n\n{}\n",
        spec.group, spec.verb, spec.name, spec.description
    );
    if spec.live_only {
        text.push_str("Needs an editor with a window on the project.\n");
    }
    let none = Map::new();
    let properties = schema["properties"].as_object().unwrap_or(&none);
    if !properties.is_empty() {
        text.push_str("\narguments:\n");
    }
    for (name, property) in properties {
        let kinds = kinds_of(property);
        let kind = match kinds.as_slice() {
            [] => "json".to_owned(),
            ["boolean"] => String::new(),
            ["array"] => "a,b,c".to_owned(),
            ["object"] => "json|@file".to_owned(),
            kinds => kinds
                .iter()
                .filter(|kind| **kind != "null")
                .copied()
                .collect::<Vec<_>>()
                .join("|"),
        };
        let flag = format!(
            "--{} {}",
            name.replace('_', "-"),
            match kind.is_empty() {
                true => String::new(),
                false => format!("<{kind}>"),
            }
        );
        let mut about = property["description"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if required.contains(&name.as_str()) {
            about = format!("{about} (required)").trim().to_owned();
        }
        text.push_str(&format!("  {:<26} {about}\n", flag.trim_end()));
    }
    text.push_str("\nflags of every command:\n");
    text.push_str(GLOBALS);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn flags_take_the_types_of_the_schema() {
        let spec = ops::find("entity_move").unwrap();
        let line = words("--ids 3,4 --parent none --before=7 --project /tmp/x --json --no-save");
        let (args, options) = arguments(spec, &line).ok().unwrap();
        assert_eq!(args, json!({"ids": [3, 4], "parent": null, "before": 7}));
        assert_eq!(options.project.as_deref(), Some(Path::new("/tmp/x")));
        assert!(options.json && options.no_save);

        let spec = ops::find("component_set").unwrap();
        let line = vec![
            "--id".to_owned(),
            "2".to_owned(),
            "--component".to_owned(),
            r#"{"Light": {"color": [1, 1, 1]}}"#.to_owned(),
            "--merge".to_owned(),
        ];
        let (args, _) = arguments(spec, &line).ok().unwrap();
        assert_eq!(
            args,
            json!({"id": 2, "component": {"Light": {"color": [1, 1, 1]}}, "merge": true})
        );
        let spec = ops::find("overlay_set").unwrap();
        let (args, _) = arguments(spec, &words("--cells false --lod --colliders=true"))
            .ok()
            .unwrap();
        assert_eq!(
            args,
            json!({"cells": false, "lod": true, "colliders": true})
        );

        let spec = ops::find("entity_create").unwrap();
        let line = vec![
            "--args".to_owned(),
            r#"{"name": "a", "tags": ["x"]}"#.to_owned(),
            "--name".to_owned(),
            "b c".to_owned(),
            "--tags".to_owned(),
            "one, two".to_owned(),
        ];
        let (args, _) = arguments(spec, &line).ok().unwrap();
        assert_eq!(args, json!({"name": "b c", "tags": ["one", "two"]}));
    }

    #[test]
    fn a_wrong_command_line_is_a_usage_error() {
        let spec = ops::find("entity_get").unwrap();
        for line in [
            "--nope 1",
            "--id",
            "--id x",
            "stray",
            "--timeout soon",
            "--args [1]",
        ] {
            let failure = arguments(spec, &words(line)).err().unwrap();
            assert_eq!(failure.code, USAGE, "{line}");
        }
    }

    #[test]
    fn every_operation_can_be_called_and_explained() {
        let mut seen = Vec::new();
        for spec in ops::all() {
            assert!(
                !seen.contains(&(spec.group, spec.verb)),
                "{} {} twice",
                spec.group,
                spec.verb
            );
            seen.push((spec.group, spec.verb));
            let schema = (spec.input_schema)();
            assert_eq!(schema["type"], "object", "{}", spec.name);
            let properties = schema["properties"].as_object().unwrap();
            for name in schema["required"].as_array().unwrap() {
                assert!(
                    properties.contains_key(name.as_str().unwrap()),
                    "{} {name}",
                    spec.name
                );
            }
            for name in properties.keys() {
                // a flag of the command line would hide it
                let flag = name.replace('_', "-");
                let taken = [
                    "project", "out", "timeout", "args", "json", "no-save", "headless", "help",
                ];
                assert!(!taken.contains(&flag.as_str()), "{} --{flag}", spec.name);
            }
            assert!(command_help(spec).contains(spec.description));
        }
        assert!(overview().contains("entity"));
    }
}
