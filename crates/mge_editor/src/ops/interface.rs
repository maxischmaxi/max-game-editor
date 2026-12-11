//! Nodes and styles of an interface, changed one by one instead of as a whole.

use mge_format::{UiLookDef, UiNodeDef, UiStyleDef};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, object, parse, patched};
use crate::{project::UiDoc, ui, ui_edit as edit};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "ui_edit",
    group: "ui",
    verb: "edit",
    title: "Change nodes and styles of an interface",
    description: "Changes an interface step by step, all steps are one step of undo and none \
                  stays when one fails. A step is an object with `do`: add {widget, parent, \
                  before, name, patch} adds a node, set {node, patch} changes one with a json \
                  merge patch of how doc_get shows it, move {node, parent, before}, delete \
                  {node}, duplicate {node}, wrap {node} puts a panel around it, style_add \
                  {name, look}, style_set {style, look} (a merge patch), style_rename {style, \
                  to}, style_delete {style}. Nodes are named by id, or by \"$2\" for the node \
                  step 2 made; a parent of null is the top. Widgets: Panel, Text, Image, Button, \
                  Bar, List, Slider, Toggle, Instance, Slot, Input, Tabs; only panels, buttons, \
                  lists and tabs hold nodes, a list exactly one. Answers with the ids the steps \
                  made and what is wrong with the interface.",
    input_schema: || {
        let node = json!({"type": ["integer", "string", "null"], "description": "Id, or \"$n\" for the node step n made."});
        object(
            json!({
                "name": {"type": "string", "description": "The interface."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": DOINGS},
                            "widget": {"type": "string", "enum": edit::KINDS},
                            "node": node,
                            "parent": node,
                            "before": node,
                            "name": {"type": "string"},
                            "patch": {"type": "object"},
                            "style": {"type": "string"},
                            "to": {"type": "string"},
                            "look": {"type": "object"},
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
    run: done!(ui_edit),
}];

const DOINGS: &[&str] = &[
    "add",
    "set",
    "move",
    "delete",
    "duplicate",
    "wrap",
    "style_add",
    "style_set",
    "style_rename",
    "style_delete",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UiEdit {
    name: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Add {
        widget: Option<String>,
        #[serde(default)]
        parent: Value,
        #[serde(default)]
        before: Value,
        name: Option<String>,
        patch: Option<Value>,
    },
    Set {
        node: Value,
        patch: Value,
    },
    Move {
        node: Value,
        #[serde(default)]
        parent: Value,
        #[serde(default)]
        before: Value,
    },
    Delete {
        node: Value,
    },
    Duplicate {
        node: Value,
    },
    Wrap {
        node: Value,
    },
    StyleAdd {
        name: Option<String>,
        look: Option<Value>,
    },
    StyleSet {
        style: String,
        look: Value,
    },
    StyleRename {
        style: String,
        to: String,
    },
    StyleDelete {
        style: String,
    },
}

/// A node named by its id or by the step that made it, `None` for null.
fn node_of(doc: &UiDoc, made: &[Option<u32>], value: &Value) -> Result<Option<u32>, OpError> {
    let id = match value {
        Value::Null => return Ok(None),
        Value::Number(number) => number.as_u64().map(|id| id as u32),
        Value::String(text) => (text.strip_prefix('$'))
            .and_then(|step| step.parse::<usize>().ok())
            .and_then(|step| made.get(step).copied().flatten()),
        _ => None,
    };
    let id = id.ok_or_else(|| OpError::invalid(format!("{value} names no node")))?;
    match doc.def.node(id) {
        Some(_) => Ok(Some(id)),
        None => Err(OpError::not_found(format!(
            "the interface has no node {id}"
        ))),
    }
}

fn some_node(doc: &UiDoc, made: &[Option<u32>], value: &Value) -> Result<u32, OpError> {
    node_of(doc, made, value)?.ok_or_else(|| OpError::invalid("which node is missing"))
}

fn style_at(doc: &UiDoc, name: &str) -> Result<usize, OpError> {
    (doc.def.styles.iter().position(|style| style.name == name))
        .ok_or_else(|| OpError::not_found(format!("the interface has no style {name:?}")))
}

fn refused(reason: &'static str) -> OpError {
    OpError::invalid(reason)
}

/// Changes a node with a merge patch, its id and place stay.
fn set_node(doc: &mut UiDoc, id: u32, patch: &Value) -> Result<(), OpError> {
    let at = (doc.def.nodes.iter().position(|node| node.id == id))
        .ok_or_else(|| OpError::not_found(format!("the interface has no node {id}")))?;
    let before = &doc.def.nodes[at];
    let mut after: UiNodeDef = patched(before, patch, "node")?;
    (after.id, after.parent) = (before.id, before.parent);
    let below = doc.def.children(Some(id)).count();
    if below > 0 && !edit::holds_children(&after.widget) {
        return Err(refused("the node holds nodes, this widget cannot"));
    }
    if after != *before {
        doc.checkpoint(false);
        doc.def.nodes[at] = after;
        doc.touch();
    }
    Ok(())
}

fn step(doc: &mut UiDoc, made: &[Option<u32>], step: Step) -> Result<Option<u32>, OpError> {
    Ok(match step {
        Step::Add {
            widget,
            parent,
            before,
            name,
            patch,
        } => {
            let kind = match widget.as_deref() {
                None => 0,
                Some(widget) => (edit::KINDS.iter().position(|kind| *kind == widget))
                    .ok_or_else(|| OpError::invalid(format!("no widget {widget:?}")))?,
            };
            let parent = node_of(doc, made, &parent)?;
            let before = node_of(doc, made, &before)?;
            // a new node goes to the end of its parent, then where it is asked to
            let into = match parent {
                Some(parent) if !edit::holds_children(&doc.def.node(parent).unwrap().widget) => {
                    return Err(refused("only panels, buttons, lists and tabs hold nodes"));
                }
                Some(parent) => Some(parent),
                None => None,
            };
            let id = match into {
                Some(parent) => edit::add_node(doc, Some(parent), edit::widget_of(kind)),
                None => {
                    // without a selection it lands at the top
                    edit::add_node(doc, None, edit::widget_of(kind))
                }
            }
            .map_err(refused)?;
            if before.is_some() {
                edit::move_node(doc, id, parent, before).map_err(refused)?;
            }
            if let Some(name) = name {
                set_node(doc, id, &json!({"name": name}))?;
            }
            if let Some(patch) = patch {
                set_node(doc, id, &patch)?;
            }
            Some(id)
        }
        Step::Set { node, patch } => {
            let id = some_node(doc, made, &node)?;
            set_node(doc, id, &patch)?;
            Some(id)
        }
        Step::Move {
            node,
            parent,
            before,
        } => {
            let id = some_node(doc, made, &node)?;
            let parent = node_of(doc, made, &parent)?;
            let before = node_of(doc, made, &before)?;
            edit::move_node(doc, id, parent, before).map_err(refused)?;
            Some(id)
        }
        Step::Delete { node } => {
            let id = some_node(doc, made, &node)?;
            edit::delete_node(doc, id);
            None
        }
        Step::Duplicate { node } => {
            let id = some_node(doc, made, &node)?;
            Some(edit::duplicate_node(doc, id).map_err(refused)?)
        }
        Step::Wrap { node } => {
            let id = some_node(doc, made, &node)?;
            edit::wrap_node(doc, id)
        }
        Step::StyleAdd { name, look } => {
            let given = edit::add_style(doc);
            if let Some(name) = name
                && !edit::rename_style(doc, &given, &name)
            {
                return Err(OpError::invalid(format!(
                    "the style {name:?} is empty or taken"
                )));
            }
            if let Some(look) = look {
                let at = doc.def.styles.len() - 1;
                let after: UiLookDef = patched(&doc.def.styles[at].look, &look, "look")?;
                doc.def.styles[at].look = after;
            }
            None
        }
        Step::StyleSet { style, look } => {
            let at = style_at(doc, &style)?;
            let UiStyleDef { look: before, .. } = &doc.def.styles[at];
            let after: UiLookDef = patched(before, &look, "look")?;
            if after != *before {
                doc.checkpoint(false);
                doc.def.styles[at].look = after;
                doc.touch();
            }
            None
        }
        Step::StyleRename { style, to } => {
            style_at(doc, &style)?;
            if style != to && !edit::rename_style(doc, &style, &to) {
                return Err(OpError::invalid(format!(
                    "the style {to:?} is empty or taken"
                )));
            }
            None
        }
        Step::StyleDelete { style } => {
            style_at(doc, &style)?;
            edit::delete_style(doc, &style);
            None
        }
    })
}

fn ui_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: UiEdit = parse(args)?;
    super::docs::load(&mut ctx.editor.project, "interface", &args.name);
    let project = &ctx.editor.project;
    let index = (project
        .interfaces
        .iter()
        .position(|doc| doc.name == args.name))
    .ok_or_else(|| OpError::not_found(format!("there is no interface {:?}", args.name)))?;
    let doc = &project.interfaces[index];
    let mut scratch = UiDoc::new(doc.name.clone(), doc.path.clone(), doc.def.clone());
    let mut made = Vec::new();
    for (number, next) in args.steps.into_iter().enumerate() {
        let id = step(&mut scratch, &made, next).map_err(|mut error| {
            error.message = format!("step {number}: {}", error.message);
            error
        })?;
        made.push(id);
    }
    let value = serde_json::to_value(&scratch.def)
        .map_err(|error| OpError::failed(format!("the interface could not be written: {error}")))?;
    let changed = put(ctx.editor, "interface", &args.name, value)?;
    let doc = &ctx.editor.project.interfaces[index];
    let problems: Vec<String> = (ui::ui_nodes::problems(ctx.editor, doc).into_iter())
        .map(|(node, text)| match node {
            Some(node) => format!("node {node}: {text}"),
            None => text,
        })
        .collect();
    let mut text = match changed {
        true => format!("changed the interface {:?}", args.name),
        false => format!("the interface {:?} already is that way", args.name),
    };
    text.push_str(&format!(", made {made:?}"));
    for problem in &problems {
        text.push_str(&format!("\n{problem}"));
    }
    Ok(Reply::said(
        text,
        json!({
            "name": args.name,
            "changed": changed,
            "made": made,
            "nodes": doc.def.nodes.len(),
            "problems": problems,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn an_interface_is_built_node_by_node() {
        let (mut editor, root) = editor("ui_edit");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "interface", "name": "hud"}),
        )
        .unwrap();
        let before = editor
            .project
            .interfaces
            .iter()
            .find(|d| d.name == "hud")
            .unwrap()
            .def
            .nodes
            .len();
        let steps = json!([
            {"do": "add", "widget": "Panel", "name": "bar"},
            {"do": "add", "widget": "Text", "parent": "$0", "patch": {"widget": {"Text": {"text": "Gold"}}}},
            {"do": "add", "widget": "Button", "parent": "$0", "before": "$1"},
            {"do": "style_add", "name": "title", "look": {"opacity": 0.5}},
            {"do": "set", "node": "$1", "patch": {"look": {"style": "title"}}},
        ]);
        let reply = run(
            &mut editor,
            "ui_edit",
            json!({"name": "hud", "steps": steps}),
        )
        .unwrap();
        let made = &reply.structured["made"];
        let (bar, text, button) = (
            made[0].as_u64().unwrap() as u32,
            made[1].as_u64().unwrap() as u32,
            made[2].as_u64().unwrap() as u32,
        );
        let def = &editor
            .project
            .interfaces
            .iter()
            .find(|d| d.name == "hud")
            .unwrap()
            .def;
        assert_eq!(def.nodes.len(), before + 3);
        let children: Vec<u32> = def.children(Some(bar)).map(|node| node.id).collect();
        assert_eq!(children, vec![button, text]);
        let node = def.node(text).unwrap();
        assert_eq!(node.look.style, "title");
        assert!(matches!(&node.widget, mge_format::UiWidgetDef::Text { text } if text == "Gold"));

        // a text holds no nodes, nothing of the steps stays
        let wrong = json!([
            {"do": "delete", "node": button},
            {"do": "add", "parent": text},
        ]);
        assert!(
            run(
                &mut editor,
                "ui_edit",
                json!({"name": "hud", "steps": wrong})
            )
            .is_err()
        );
        let def = &editor
            .project
            .interfaces
            .iter()
            .find(|d| d.name == "hud")
            .unwrap()
            .def;
        assert!(def.node(button).is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
