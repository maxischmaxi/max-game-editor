//! Operations about the operations: for clients that list only some of them.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Mode, OpError, OpResult, OpSpec, Outcome, Reply, object, parse};

pub const GROUP: &str = "ops";
pub const LIST: &str = "ops_list";
pub const DESCRIBE: &str = "ops_describe";
pub const CALL: &str = "ops_call";

/// The groups a server lists when it is asked for its core.
pub const CORE: &[&str] = &[
    "state",
    "schema",
    "doc",
    "entity",
    "component",
    "prefab",
    "history",
    GROUP,
];

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: LIST,
        group: GROUP,
        verb: "list",
        title: "List operations",
        description: "Every operation of the editor with its group and marks, also those this \
                      server does not offer as tools. Read one with ops_describe and run it \
                      with ops_call.",
        input_schema: || {
            object(
                json!({
                    "group": {"type": "string", "description": "Only this group, e.g. terrain."},
                    "query": {"type": "string", "description": "Only operations whose name, title or description has these words."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: |ctx, args| Outcome::Done(list(ctx.mode, args)),
    },
    OpSpec {
        name: DESCRIBE,
        group: GROUP,
        verb: "describe",
        title: "Describe an operation",
        description: "What an operation does and the json schema of its arguments.",
        input_schema: || {
            object(
                json!({"name": {"type": "string", "description": "Name of the operation, e.g. terrain_edit."}}),
                &["name"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: |ctx, args| Outcome::Done(describe(ctx.mode, args)),
    },
    OpSpec {
        name: CALL,
        group: GROUP,
        verb: "call",
        title: "Call an operation",
        description: "Runs any operation by name, for those this server does not offer as tools.",
        input_schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "Name of the operation."},
                    "arguments": {"type": "object", "description": "Its arguments, see ops_describe."},
                }),
                &["name"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: true,
        run: |ctx, args| match unwrap(CALL, args) {
            Ok((name, args)) => super::start(ctx, &name, args),
            Err(error) => Outcome::Done(Err(error)),
        },
    },
];

/// Whether the operation needs no project.
pub fn standalone(name: &str) -> bool {
    matches!(name, LIST | DESCRIBE | super::docs::SCHEMA)
}

/// Answers an operation that is [`standalone`].
pub fn answer(name: &str, mode: Mode, args: Value) -> OpResult {
    match name {
        LIST => list(mode, args),
        DESCRIBE => describe(mode, args),
        super::docs::SCHEMA => super::docs::schema(args),
        _ => Err(OpError::invalid(format!("{name} needs a project"))),
    }
}

/// The operation an `ops_call` stands for, any other one as it is.
pub fn unwrap(name: &str, mut args: Value) -> Result<(String, Value), OpError> {
    let mut name = name.to_owned();
    while name == CALL {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Call {
            name: String,
            #[serde(default)]
            arguments: Value,
        }
        let call: Call = parse(args)?;
        if super::find(&call.name).is_none() {
            return Err(OpError {
                code: OpError::UNKNOWN,
                message: format!("there is no operation named {:?}, see ops_list", call.name),
            });
        }
        name = call.name;
        args = call.arguments;
    }
    Ok((name, args))
}

fn marks(spec: &OpSpec, mode: Mode) -> Value {
    json!({
        "name": spec.name,
        "command": format!("{} {}", spec.group, spec.verb),
        "title": spec.title,
        "window": spec.live_only,
        "usable": !spec.live_only || mode == Mode::Live,
        "reads": spec.read_only,
        "destroys": spec.destructive,
    })
}

fn list(mode: Mode, args: Value) -> OpResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Args {
        group: Option<String>,
        query: Option<String>,
    }
    let Args { group, query } = parse(args)?;
    if let Some(group) = &group
        && !super::groups().contains(&group.as_str())
    {
        return Err(OpError::not_found(format!(
            "there is no group {group:?}, there are {}",
            super::groups().join(", ")
        )));
    }
    let words: Vec<String> = query
        .iter()
        .flat_map(|query| query.split_whitespace())
        .map(str::to_lowercase)
        .collect();
    let found: Vec<Value> = super::all()
        .filter(|spec| group.as_deref().is_none_or(|group| spec.group == group))
        .filter(|spec| {
            let text = format!("{} {} {}", spec.name, spec.title, spec.description).to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .map(|spec| marks(spec, mode))
        .collect();
    let lines: Vec<String> = found
        .iter()
        .map(|op| {
            format!(
                "{} · {}",
                op["name"].as_str().unwrap_or_default(),
                op["title"].as_str().unwrap_or_default()
            )
        })
        .collect();
    Ok(Reply::said(
        lines.join("\n"),
        json!({"operations": found, "groups": super::groups()}),
    ))
}

fn describe(mode: Mode, args: Value) -> OpResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Args {
        name: String,
    }
    let Args { name } = parse(args)?;
    let spec = super::find(&name).ok_or_else(|| {
        OpError::not_found(format!(
            "there is no operation named {name:?}, see ops_list"
        ))
    })?;
    let mut data = marks(spec, mode);
    data["description"] = json!(spec.description);
    data["input_schema"] = (spec.input_schema)();
    Ok(Reply::data(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn the_table_is_read_and_called_by_name() {
        let listed = list(Mode::Headless, json!({"group": "terrain"})).unwrap();
        let names: Vec<&str> = listed.structured["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|op| op["name"].as_str())
            .collect();
        assert!(names.contains(&"terrain_edit"), "{names:?}");

        let found = list(Mode::Headless, json!({"query": "undo"})).unwrap();
        assert!(
            !found.structured["operations"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        let described = describe(Mode::Headless, json!({"name": "entity_get"})).unwrap();
        assert_eq!(described.structured["input_schema"]["type"], "object");
        assert!(describe(Mode::Headless, json!({"name": "nope"})).is_err());

        let (mut editor, root) = editor("meta_call");
        let called = run(
            &mut editor,
            CALL,
            json!({"name": "editor_state", "arguments": {}}),
        )
        .unwrap();
        assert!(called.structured.is_object());
        let error = run(&mut editor, CALL, json!({"name": "nope"}))
            .err()
            .unwrap();
        assert_eq!(error.code, OpError::UNKNOWN);
        let _ = std::fs::remove_dir_all(root);
    }
}
