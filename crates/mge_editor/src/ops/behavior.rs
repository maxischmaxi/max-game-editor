//! Nodes and keys of a behavior tree, changed one by one instead of as a whole.

use bevy::math::Vec2;
use mge_format::{BehaviorDef, BehaviorKind, BehaviorNodeDef, KeyDef, KeyKind};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, merge_patch, object, parse,
};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "behavior_edit",
    group: "behavior",
    verb: "edit",
    title: "Change nodes and keys of a behavior tree",
    description: "Changes a behavior tree step by step, all steps are one step of undo and none \
                  stays when one fails. A step is an object with `do`: add {kind, parent, name} \
                  adds a node as the last child of parent, link {parent, node} moves a node under \
                  another, unlink {node}, order {parent, children} gives the children their \
                  order, set {node, kind, name} where kind is a merge patch of the kind the node \
                  has or a new kind, remove {node} (nodes after it move down one, what was under \
                  it stays without a parent), root {node}, key_add {name, kind}, key_set {key, \
                  kind}, key_rename {key, to} (nodes follow), key_remove {key}. Nodes are named by \
                  index, \"$2\" for the node step 2 added, or \"root\". A node kind is a name like \
                  \"Sequence\", \"Selector\", \"Wait\", \"MoveTo\" with its default values, or an \
                  object like {\"Wait\": {\"seconds\": 2.0}}; schema_describe BehaviorKind lists \
                  them. A key kind is {\"Bool\": false}, {\"Int\": 0}, {\"Float\": 0.0}, {\"Text\": \"\"}, \
                  {\"Point\": null} or \"Entity\". The tree has to be able to run in the end.",
    input_schema: || {
        let node =
            json!({"type": ["integer", "string"], "description": "Index, \"$n\" or \"root\"."});
        object(
            json!({
                "name": {"type": "string", "description": "The behavior tree."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": DOINGS},
                            "kind": {},
                            "node": node,
                            "parent": node,
                            "children": {"type": "array", "items": node},
                            "name": {"type": "string"},
                            "key": {"type": "string"},
                            "to": {"type": "string"},
                        },
                        "required": ["do"],
                    },
                },
            }),
            &["name", "steps"],
        )
    },
    live_only: false,
    read_only: false,
    destructive: false,
    run: done!(behavior_edit),
}];

const DOINGS: &[&str] = &[
    "add",
    "link",
    "unlink",
    "order",
    "set",
    "remove",
    "root",
    "key_add",
    "key_set",
    "key_rename",
    "key_remove",
];

/// How far below its parent a child sits, and how far beside the one before.
const STEP: Vec2 = Vec2::new(180.0, 84.0);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BehaviorEdit {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Add {
        kind: Value,
        parent: Option<Value>,
        name: Option<String>,
    },
    Link {
        parent: Value,
        node: Value,
    },
    Unlink {
        node: Value,
    },
    Order {
        parent: Value,
        children: Vec<Value>,
    },
    Set {
        node: Value,
        kind: Option<Value>,
        name: Option<String>,
    },
    Remove {
        node: Value,
    },
    Root {
        node: Value,
    },
    KeyAdd {
        name: String,
        kind: Value,
    },
    KeySet {
        key: String,
        kind: Value,
    },
    KeyRename {
        key: String,
        to: String,
    },
    KeyRemove {
        key: String,
    },
}

/// The variant name serde writes for a kind.
fn variant(value: &Value) -> Option<&str> {
    match value {
        Value::String(name) => Some(name),
        Value::Object(map) if map.len() == 1 => map.keys().next().map(String::as_str),
        _ => None,
    }
}

/// A kind from a name, an object, or a patch of the kind that is there.
fn kind_of(value: &Value, now: Option<&BehaviorKind>) -> Result<BehaviorKind, OpError> {
    let wrong = |error: String| OpError::invalid(format!("{value} is no node kind: {error}"));
    let name = variant(value).ok_or_else(|| wrong("give a name or {name: {..}}".into()))?;
    let now = now.and_then(|now| serde_json::to_value(now).ok());
    let base = match now.filter(|now| variant(now) == Some(name)) {
        Some(now) => now,
        None => {
            let all = BehaviorKind::all().into_iter();
            let mut values = all.filter_map(|kind| serde_json::to_value(kind).ok());
            values
                .find(|kind| variant(kind) == Some(name))
                .ok_or_else(|| {
                    let names: Vec<String> = (BehaviorKind::all().iter())
                        .filter_map(|kind| serde_json::to_value(kind).ok())
                        .filter_map(|kind| variant(&kind).map(str::to_owned))
                        .collect();
                    wrong(format!("there are {}", names.join(", ")))
                })?
        }
    };
    let mut kind = base;
    if let Value::Object(_) = value {
        // a unit variant is a string, its patch only names it
        if kind.is_object() {
            merge_patch(&mut kind, value);
        }
    }
    serde_json::from_value(kind).map_err(|error| wrong(error.to_string()))
}

fn node_of(def: &BehaviorDef, made: &[Option<u32>], value: &Value) -> Result<u32, OpError> {
    let index = match value {
        Value::Number(number) => number.as_u64().map(|index| index as u32),
        Value::String(text) if text == "root" => Some(def.root),
        Value::String(text) => (text.strip_prefix('$'))
            .and_then(|step| step.parse::<usize>().ok())
            .and_then(|step| made.get(step).copied().flatten()),
        _ => None,
    };
    let index = index.ok_or_else(|| OpError::invalid(format!("{value} names no node")))?;
    match def.nodes.get(index as usize) {
        Some(_) => Ok(index),
        None => Err(OpError::not_found(format!("the tree has no node {index}"))),
    }
}

fn key_at(def: &BehaviorDef, name: &str) -> Result<usize, OpError> {
    def.key(name)
        .ok_or_else(|| OpError::not_found(format!("the tree has no key {name:?}")))
}

fn key_kind(value: Value) -> Result<KeyKind, OpError> {
    serde_json::from_value(value.clone())
        .map_err(|error| OpError::invalid(format!("{value} is no key kind: {error}")))
}

/// Moves a node with everything under it.
fn shift(def: &mut BehaviorDef, node: u32, by: Vec2) {
    let mut moved = vec![node];
    let mut next = 0;
    while next < moved.len() && next <= def.nodes.len() {
        if let Some(node) = def.nodes.get(moved[next] as usize) {
            moved.extend(node.children.iter().copied());
        }
        next += 1;
    }
    for index in moved {
        if let Some(node) = def.nodes.get_mut(index as usize) {
            node.position += by;
        }
    }
}

/// Puts a node right of the last child of `parent`, so it is asked last.
fn place_last(def: &mut BehaviorDef, parent: u32, node: u32) {
    let above = &def.nodes[parent as usize];
    let right = (above.children.iter())
        .filter(|child| **child != node)
        .filter_map(|child| def.nodes.get(*child as usize))
        .map(|child| child.position.x)
        .reduce(f32::max);
    let to = match right {
        Some(right) => Vec2::new(right + STEP.x, above.position.y + STEP.y),
        None => above.position + Vec2::new(0.0, STEP.y),
    };
    let by = to - def.nodes[node as usize].position;
    shift(def, node, by);
}

fn link(def: &mut BehaviorDef, parent: u32, node: u32) -> Result<(), OpError> {
    if def.is_under(parent, node) {
        return Err(OpError::invalid("a node can not sit under itself"));
    }
    place_last(def, parent, node);
    def.link(parent, node).map_err(OpError::invalid)?;
    def.order(parent);
    Ok(())
}

fn step(
    def: &mut BehaviorDef,
    made: &mut [Option<u32>],
    step: Step,
) -> Result<Option<u32>, OpError> {
    Ok(match step {
        Step::Add { kind, parent, name } => {
            let kind = kind_of(&kind, None)?;
            let parent = parent
                .map(|parent| node_of(def, made, &parent))
                .transpose()?;
            let mut node = BehaviorNodeDef::new(kind);
            node.name = name.unwrap_or_default();
            // free nodes go below the others
            let lowest = def
                .nodes
                .iter()
                .map(|node| node.position.y)
                .reduce(f32::max);
            node.position = Vec2::new(260.0, lowest.map_or(30.0, |y| y + 2.0 * STEP.y));
            let index = def.add(node);
            if let Some(parent) = parent {
                link(def, parent, index)?;
            }
            Some(index)
        }
        Step::Link { parent, node } => {
            let parent = node_of(def, made, &parent)?;
            let node = node_of(def, made, &node)?;
            link(def, parent, node)?;
            Some(node)
        }
        Step::Unlink { node } => {
            let node = node_of(def, made, &node)?;
            def.unlink(node);
            Some(node)
        }
        Step::Order { parent, children } => {
            let parent = node_of(def, made, &parent)?;
            let children = (children.iter())
                .map(|child| node_of(def, made, child))
                .collect::<Result<Vec<_>, _>>()?;
            let mut have = def.nodes[parent as usize].children.clone();
            let mut want = children.clone();
            have.sort();
            want.sort();
            if have != want {
                return Err(OpError::invalid(format!(
                    "give all children of node {parent} once: {:?}",
                    def.nodes[parent as usize].children
                )));
            }
            let start = def.nodes[parent as usize].position.x;
            for (place, child) in children.iter().enumerate() {
                let x = start + place as f32 * STEP.x;
                let by = Vec2::new(x - def.nodes[*child as usize].position.x, 0.0);
                shift(def, *child, by);
            }
            def.order(parent);
            None
        }
        Step::Set { node, kind, name } => {
            let index = node_of(def, made, &node)?;
            if let Some(kind) = kind {
                let kind = kind_of(&kind, Some(&def.nodes[index as usize].kind))?;
                def.nodes[index as usize].kind = kind;
            }
            if let Some(name) = name {
                def.nodes[index as usize].name = name;
            }
            Some(index)
        }
        Step::Remove { node } => {
            let index = node_of(def, made, &node)?;
            def.remove(index);
            for made in made.iter_mut() {
                *made = match *made {
                    Some(at) if at == index => None,
                    Some(at) if at > index => Some(at - 1),
                    other => other,
                };
            }
            None
        }
        Step::Root { node } => {
            let node = node_of(def, made, &node)?;
            def.set_root(node);
            Some(node)
        }
        Step::KeyAdd { name, kind } => {
            if name.trim().is_empty() || def.key(&name).is_some() {
                return Err(OpError::invalid(format!(
                    "the key {name:?} is empty or taken"
                )));
            }
            def.keys.push(KeyDef {
                name,
                kind: key_kind(kind)?,
            });
            None
        }
        Step::KeySet { key, kind } => {
            let at = key_at(def, &key)?;
            def.keys[at].kind = key_kind(kind)?;
            None
        }
        Step::KeyRename { key, to } => {
            let at = key_at(def, &key)?;
            if key != to {
                if to.trim().is_empty() || def.key(&to).is_some() {
                    return Err(OpError::invalid(format!(
                        "the key {to:?} is empty or taken"
                    )));
                }
                def.rename_key(at, &to);
            }
            None
        }
        Step::KeyRemove { key } => {
            let at = key_at(def, &key)?;
            def.keys.remove(at);
            None
        }
    })
}

/// The tree as the answer shows it, one line per node from the root down.
fn drawn(def: &BehaviorDef) -> String {
    let mut lines = Vec::new();
    let mut stack = vec![(def.root, 0usize)];
    let mut seen = vec![false; def.nodes.len()];
    while let Some((index, depth)) = stack.pop() {
        let Some(node) = def.nodes.get(index as usize) else {
            continue;
        };
        if std::mem::replace(&mut seen[index as usize], true) {
            continue;
        }
        lines.push(format!("{}{index}: {}", "  ".repeat(depth), node.title()));
        stack.extend(node.children.iter().rev().map(|child| (*child, depth + 1)));
    }
    let loose: Vec<String> = (0..def.nodes.len())
        .filter(|index| !seen[*index])
        .map(|index| index.to_string())
        .collect();
    if !loose.is_empty() {
        lines.push(format!("not in the tree: {}", loose.join(", ")));
    }
    lines.join("\n")
}

fn behavior_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: BehaviorEdit = parse(args)?;
    super::docs::load(&mut ctx.editor.project, "behavior", &args.name);
    let doc = (ctx.editor.project.behaviors.iter())
        .find(|doc| doc.is(&args.name))
        .ok_or_else(|| OpError::not_found(format!("there is no behavior {:?}", args.name)))?;
    let mut def = doc.def.clone();
    let mut made: Vec<Option<u32>> = Vec::new();
    for (number, next) in args.steps.into_iter().enumerate() {
        let id = step(&mut def, &mut made, next).map_err(|mut error| {
            error.message = format!("step {number}: {}", error.message);
            error
        })?;
        made.push(id);
    }
    def.check()
        .map_err(|error| OpError::invalid(format!("the tree can not run: {error}")))?;
    let tree = drawn(&def);
    let warnings = def.warnings();
    let value = serde_json::to_value(&def)
        .map_err(|error| OpError::failed(format!("the tree could not be written: {error}")))?;
    let changed = put(ctx.editor, "behavior", &args.name, value)?;
    let mut text = format!(
        "{} the behavior {:?}, added {made:?}\n{tree}",
        if changed {
            "changed"
        } else {
            "nothing changed in"
        },
        args.name,
    );
    for warning in &warnings {
        text.push_str(&format!("\n{warning}"));
    }
    Ok(Reply::said(
        text,
        json!({
            "name": args.name,
            "changed": changed,
            "made": made,
            "tree": tree,
            "warnings": warnings,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use mge_format::BehaviorKind;
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn a_tree_is_grown_node_by_node() {
        let (mut editor, root) = editor("behavior_edit");
        let made = run(
            &mut editor,
            "doc_create",
            json!({"kind": "behavior", "name": "guard"}),
        )
        .unwrap();
        let name = made.structured["name"]
            .as_str()
            .unwrap_or("guard")
            .to_owned();
        let before = (editor
            .project
            .behaviors
            .iter()
            .find(|d| d.is(&name))
            .unwrap()
            .def
            .nodes
            .len()) as u64;
        let steps = json!([
            {"do": "add", "kind": "Selector"},
            {"do": "root", "node": "$0"},
            {"do": "add", "kind": {"Wait": {"seconds": 2.0}}, "parent": "$0"},
            {"do": "add", "kind": "Wait", "parent": "$0", "name": "short"},
            {"do": "order", "parent": "$0", "children": ["$3", "$2"]},
            {"do": "key_add", "name": "alert", "kind": {"Bool": false}},
            {"do": "set", "node": "$2", "kind": {"Wait": {"seconds": 3.0}}},
        ]);
        let reply = run(
            &mut editor,
            "behavior_edit",
            json!({"name": name, "steps": steps}),
        )
        .unwrap();
        let def = &editor
            .project
            .behaviors
            .iter()
            .find(|d| d.is(&name))
            .unwrap()
            .def;
        let (selector, long, short) = (before as u32, before as u32 + 1, before as u32 + 2);
        assert_eq!(def.root, selector);
        assert_eq!(def.nodes[selector as usize].children, vec![short, long]);
        assert!(
            matches!(def.nodes[long as usize].kind, BehaviorKind::Wait { seconds, .. } if seconds == 3.0)
        );
        assert!(def.key("alert").is_some());
        assert!(reply.text.contains("short"), "{}", reply.text);

        // a node under itself is refused, nothing stays
        let wrong = json!([
            {"do": "key_remove", "key": "alert"},
            {"do": "link", "parent": short, "node": selector},
        ]);
        assert!(
            run(
                &mut editor,
                "behavior_edit",
                json!({"name": name, "steps": wrong})
            )
            .is_err()
        );
        let def = &editor
            .project
            .behaviors
            .iter()
            .find(|d| d.is(&name))
            .unwrap()
            .def;
        assert!(def.key("alert").is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
