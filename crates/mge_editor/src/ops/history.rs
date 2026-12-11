//! Undo, redo, several operations as one step, and saving.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::Editor;

use super::{
    Ctx, OpError, OpResult, OpSpec, Outcome, Reply, doc_property, done, object, open_for_edit,
    parse, start,
};

/// Most steps one call takes back.
const MOST_STEPS: usize = 1000;

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "undo",
        group: "history",
        verb: "undo",
        title: "Undo",
        description: "Takes back the newest steps of a map or prefab, or of the project \
                      (added, renamed and deleted documents and files), whichever is newer. \
                      Tables, interfaces, cues, effects, sheets and texts have steps of their \
                      own, named as \"table:<name>\" and so on. Steps of the user count like \
                      those of an agent.",
        input_schema: steps_schema,
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(undo),
    },
    OpSpec {
        name: "redo",
        group: "history",
        verb: "redo",
        title: "Redo",
        description: "Brings back steps that undo took back.",
        input_schema: steps_schema,
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(redo),
    },
    OpSpec {
        name: "history",
        group: "history",
        verb: "list",
        title: "Steps of undo",
        description: "Lists the steps of a map or prefab and of the project in the order \
                      they were done, as the undo panel shows them: `done` can be taken \
                      back, the newest last, `undone` can be brought back, the next first. \
                      A step's `stamp` is what history_go goes to.",
        input_schema: || object(json!({"doc": doc_property()}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(history),
    },
    OpSpec {
        name: "history_go",
        group: "history",
        verb: "go",
        title: "Go to a step of undo",
        description: "Takes back or brings back steps until the step with `stamp` is the \
                      newest one done. Without a stamp every step is taken back.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "stamp": {"type": "integer", "minimum": 0, "description": "A stamp history listed."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(history_go),
    },
    OpSpec {
        name: "batch",
        group: "history",
        verb: "batch",
        title: "Several operations as one step",
        description: "Runs operations in order. The edits of one map or prefab become a \
                      single step of undo. When one fails, the edits before it are taken \
                      back and nothing stays. An argument \"$0\" stands for the id the \
                      first operation answered with, \"$1\" for the second, and so on. \
                      Changes to the project itself (documents, assets) are steps of their \
                      own, and operations that take time (save, import, build) do not run \
                      in a batch.",
        input_schema: || {
            object(
                json!({
                    "ops": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": {"type": "string", "description": "Name of the operation."},
                                "args": {"type": "object"},
                            },
                            "required": ["op"],
                            "additionalProperties": false,
                        },
                    },
                }),
                &["ops"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(batch),
    },
    OpSpec {
        name: "save",
        group: "project",
        verb: "save",
        title: "Save",
        description: "Writes everything that is unsaved to the files of the project.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run: save,
    },
];

fn steps_schema() -> Value {
    object(
        json!({
            "doc": doc_property(),
            "count": {"type": "integer", "minimum": 1, "description": "How many steps, one unless given."},
        }),
        &[],
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Steps {
    doc: Option<String>,
    count: Option<usize>,
}

/// Kinds of documents with a history of their own, beside maps and prefabs.
const OWN: [&str; 6] = ["table", "interface", "cue", "effect", "sheet", "text"];

/// The kind and name of a document with a history of its own.
fn own(doc: Option<&str>) -> Option<(&str, &str)> {
    let (kind, name) = doc?.split_once(':')?;
    OWN.contains(&kind).then_some((kind, name))
}

/// One step of undo or redo of such a document, `None` when there was none.
/// Answers the steps left to take back and to bring back.
fn own_step(
    editor: &mut Editor,
    kind: &str,
    name: &str,
    step: Option<bool>,
) -> Result<(bool, (usize, usize)), OpError> {
    macro_rules! step {
        ($docs:ident) => {{
            let doc = (editor.project.$docs.iter_mut())
                .find(|doc| doc.name == name)
                .ok_or_else(|| OpError::not_found(format!("the project has no {kind}:{name}")))?;
            let stepped = match step {
                Some(true) if doc.can_undo() => {
                    doc.undo();
                    true
                }
                Some(false) if doc.can_redo() => {
                    doc.redo();
                    true
                }
                _ => false,
            };
            (stepped, doc.depth())
        }};
    }
    Ok(match kind {
        "table" => step!(tables),
        "interface" => step!(interfaces),
        "cue" => step!(cues),
        "effect" => step!(effects),
        "sheet" => step!(sheets),
        _ => step!(texts),
    })
}

fn steps(ctx: &mut Ctx, args: Value, back: bool) -> OpResult {
    let args: Steps = parse(args)?;
    if ctx.batch {
        return Err(OpError::invalid("undo and redo do not run in a batch"));
    }
    if let Some((kind, name)) = own(args.doc.as_deref()) {
        let asked = args.count.unwrap_or(1).min(MOST_STEPS);
        let mut done = 0;
        while done < asked && own_step(ctx.editor, kind, name, Some(back))?.0 {
            done += 1;
        }
        let doc = format!("{kind}:{name}");
        let text = match (done, back) {
            (0, true) => format!("there is nothing to undo in {doc}"),
            (0, false) => format!("there is nothing to redo in {doc}"),
            (done, true) => format!("took back {done} steps in {doc}"),
            (done, false) => format!("brought back {done} steps in {doc}"),
        };
        return Ok(Reply::said(text, json!({"doc": doc, "steps": done})));
    }
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let asked = args.count.unwrap_or(1).min(MOST_STEPS);
    let mut done = 0;
    while done < asked {
        let stepped = match back {
            true => ctx.editor.undo_scene(),
            false => ctx.editor.redo_scene(),
        };
        if !stepped {
            break;
        }
        done += 1;
    }
    let word = if back { "took back" } else { "brought back" };
    Ok(Reply::said(
        match done {
            0 => format!(
                "there is nothing to {} in {doc}",
                if back { "undo" } else { "redo" }
            ),
            _ => format!("{word} {done} steps in {doc}"),
        },
        json!({"doc": doc, "steps": done}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryArgs {
    doc: Option<String>,
}

fn steps_json(steps: &[crate::history::Step]) -> Value {
    (steps.iter())
        .map(|step| json!({"stamp": step.stamp, "label": step.label, "project": step.project}))
        .collect()
}

fn history(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: HistoryArgs = parse(args)?;
    if let Some((kind, name)) = own(args.doc.as_deref()) {
        let (_, (done, undone)) = own_step(ctx.editor, kind, name, None)?;
        let doc = format!("{kind}:{name}");
        return Ok(Reply::said(
            format!("{done} steps done, {undone} undone in {doc}, undo and redo go one by one"),
            json!({"doc": doc, "done": done, "undone": undone}),
        ));
    }
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    let (done, undone) = ctx.editor.timeline();
    let mut text = format!(
        "{} steps done, {} undone in {doc}",
        done.len(),
        undone.len()
    );
    for step in &done {
        text.push_str(&format!("\n  {:>6}  {}", step.stamp, step.label));
    }
    for step in &undone {
        text.push_str(&format!("\n  {:>6}  ({}, undone)", step.stamp, step.label));
    }
    Ok(Reply::said(
        text,
        json!({"doc": doc, "done": steps_json(&done), "undone": steps_json(&undone)}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Go {
    doc: Option<String>,
    stamp: Option<u64>,
}

fn history_go(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Go = parse(args)?;
    if ctx.batch {
        return Err(OpError::invalid("history_go does not run in a batch"));
    }
    let doc = open_for_edit(ctx.editor, args.doc.as_deref())?;
    if let Some(stamp) = args.stamp {
        let (done, undone) = ctx.editor.timeline();
        if !done.iter().chain(&undone).any(|step| step.stamp == stamp) {
            return Err(OpError::invalid(format!(
                "no step {stamp} in {doc}, history lists them"
            )));
        }
    }
    let moved = ctx.editor.step_to(args.stamp);
    Ok(Reply::said(
        format!("moved {moved} steps in {doc}"),
        json!({"doc": doc, "steps": moved}),
    ))
}

fn undo(ctx: &mut Ctx, args: Value) -> OpResult {
    steps(ctx, args, true)
}

fn redo(ctx: &mut Ctx, args: Value) -> OpResult {
    steps(ctx, args, false)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    ops: Vec<Call>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    op: String,
    #[serde(default)]
    args: Value,
}

/// Puts the ids earlier operations answered with where `"$n"` stands.
fn fill(value: &mut Value, ids: &[Value]) -> Result<(), OpError> {
    match value {
        Value::String(text) => {
            let Some(index) = text.strip_prefix('$').and_then(|n| n.parse::<usize>().ok()) else {
                return Ok(());
            };
            match ids.get(index) {
                Some(id) if !id.is_null() => *value = id.clone(),
                Some(_) => {
                    return Err(OpError::invalid(format!(
                        "operation {index} answered with no id"
                    )));
                }
                None => {
                    return Err(OpError::invalid(format!(
                        "{text} names an operation that did not run yet"
                    )));
                }
            }
            Ok(())
        }
        Value::Array(values) => values.iter_mut().try_for_each(|value| fill(value, ids)),
        Value::Object(fields) => fields.values_mut().try_for_each(|value| fill(value, ids)),
        _ => Ok(()),
    }
}

/// Ops that may take time, they do not run in a batch.
const WAITS: &[&str] = &[
    "save",
    "asset_import",
    "asset_reimport",
    "game_build",
    "game_refresh_schema",
    "game_run",
    "game_stop",
    "job_wait",
    "export",
    "export_mod",
    "nav_bake",
    "light_rebake",
    "light_volume_fit",
    "release_build",
    "anim_retarget",
    "screenshot",
    "camera_focus",
    "collider_generate",
    "lod_generate",
    "impostor_bake",
];

fn batch(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Batch = parse(args)?;
    if ctx.batch {
        return Err(OpError::invalid("a batch does not run in a batch"));
    }
    if args.ops.is_empty() {
        return Err(OpError::invalid("a batch needs at least one operation"));
    }
    ctx.editor.begin_group();
    ctx.batch = true;
    let mut ids = Vec::new();
    let mut results = Vec::new();
    let mut lines = Vec::new();
    let mut failed = None;
    for (index, mut call) in args.ops.into_iter().enumerate() {
        // refused before it runs: a waiting op starts its work at once, a bake
        // or a file written would stay even though the batch fails
        let outcome = if WAITS.contains(&call.op.as_str()) {
            Outcome::Pending(Box::new(|_| None))
        } else {
            match fill(&mut call.args, &ids) {
                Ok(()) => start(ctx, &call.op, call.args),
                Err(error) => Outcome::Done(Err(error)),
            }
        };
        let result = match outcome {
            Outcome::Done(result) => result,
            Outcome::Pending(_) => Err(OpError::invalid(format!(
                "{} takes time and does not run in a batch",
                call.op
            ))),
        };
        match result {
            Ok(reply) => {
                ids.push(reply.structured.get("id").cloned().unwrap_or(Value::Null));
                lines.push(reply.text);
                results.push(reply.structured);
            }
            Err(error) => {
                failed = Some((index, call.op, error));
                break;
            }
        }
    }
    ctx.batch = false;
    if let Some((index, op, error)) = failed {
        // nothing of a failed batch stays, not as a step to redo either
        ctx.editor.drop_group();
        return Err(OpError {
            code: error.code,
            message: format!(
                "operation {index} ({op}) failed, nothing was changed: {}",
                error.message
            ),
        });
    }
    ctx.editor.end_group();
    Ok(Reply::said(
        super::capped(lines.join("\n")),
        json!({"results": results}),
    ))
}

fn save(ctx: &mut Ctx, args: Value) -> Outcome {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Nothing {}
    if let Err(error) = parse::<Nothing>(args) {
        return Outcome::Done(Err(error));
    }
    if !ctx.editor.project.is_dirty() && !ctx.editor.project.saving() {
        return Outcome::Done(Ok(Reply::said("nothing to save", json!({"saved": false}))));
    }
    ctx.editor.save();
    Outcome::Pending(Box::new(|ctx| {
        // the editor picks up the end of the save once a frame
        if ctx.editor.project.saving() {
            return None;
        }
        Some(saved(ctx))
    }))
}

fn saved(ctx: &mut Ctx) -> OpResult {
    let status = ctx.editor.status.clone();
    let failed = status.starts_with("save failed") || status.starts_with("could not save");
    // with a window the user may have gone on editing meanwhile
    let left = ctx.mode == super::Mode::Headless && ctx.editor.project.is_dirty();
    if failed || left {
        return Err(OpError::failed(match failed {
            true => status,
            false => "not everything could be saved".to_owned(),
        }));
    }
    Ok(Reply::said("saved", json!({"saved": true})))
}

#[cfg(test)]
mod tests {
    use mge_format::EntityId;

    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn a_batch_is_one_step() {
        let (mut editor, root) = editor("batch");
        let before = editor.map().def.entities.len();
        let reply = run(
            &mut editor,
            "batch",
            json!({"ops": [
                {"op": "entity_create", "args": {"name": "house"}},
                {"op": "entity_create", "args": {"name": "door", "parent": "$0"}},
                {"op": "entity_update", "args": {"id": "$1", "patch": {"tags": ["wood"]}}},
            ]}),
        )
        .unwrap();
        let house = reply.structured["results"][0]["id"].as_u64().unwrap();
        let door = reply.structured["results"][1]["id"].as_u64().unwrap();
        let entity = editor.entity(EntityId(door)).unwrap();
        assert_eq!(
            (entity.parent, entity.tags.len()),
            (Some(EntityId(house)), 1)
        );

        let undone = run(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(undone.structured["steps"], 1);
        assert_eq!(editor.map().def.entities.len(), before);
        let redone = run(&mut editor, "redo", json!({"count": 5})).unwrap();
        assert_eq!(redone.structured["steps"], 1);
        assert_eq!(editor.map().def.entities.len(), before + 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_steps_are_listed_and_gone_to() {
        let (mut editor, root) = editor("history_go");
        let mut ids = Vec::new();
        for name in ["house", "tree", "well"] {
            let reply = run(&mut editor, "entity_create", json!({"name": name})).unwrap();
            ids.push(reply.structured["id"].as_u64().unwrap());
            // steps that come quickly would join into one
            editor.seal_history();
        }
        let listed = run(&mut editor, "history", json!({})).unwrap();
        let done = listed.structured["done"].as_array().unwrap().clone();
        assert_eq!(done.len(), 3);
        assert_eq!(done[0]["label"], "Add house");
        let first = done[0]["stamp"].as_u64().unwrap();
        let last = done[2]["stamp"].as_u64().unwrap();

        let back = run(&mut editor, "history_go", json!({"stamp": first})).unwrap();
        assert_eq!(back.structured["steps"], 2);
        assert!(editor.entity(EntityId(ids[0])).is_some());
        assert!(editor.entity(EntityId(ids[1])).is_none());
        let listed = run(&mut editor, "history", json!({})).unwrap();
        assert_eq!(listed.structured["undone"][0]["label"], "Add tree");

        let forward = run(&mut editor, "history_go", json!({"stamp": last})).unwrap();
        assert_eq!(forward.structured["steps"], 2);
        assert!(editor.entity(EntityId(ids[2])).is_some());

        run(&mut editor, "history_go", json!({})).unwrap();
        assert!(editor.entity(EntityId(ids[0])).is_none());
        assert!(run(&mut editor, "history_go", json!({"stamp": 1})).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_batch_over_two_maps_leaves_both_as_they_were() {
        let (mut editor, root) = editor("failed_batch_maps");
        run(&mut editor, "entity_create", json!({"name": "kept"})).unwrap();
        let first = editor.map().name.clone();
        run(&mut editor, "map_create", json!({"name": "second"})).unwrap();
        run(
            &mut editor,
            "entity_create",
            json!({"doc": "map:second", "name": "kept too"}),
        )
        .unwrap();
        let before: Vec<_> = editor
            .project
            .maps
            .iter()
            .map(|map| map.def.clone())
            .collect();
        let error = run(
            &mut editor,
            "batch",
            json!({"ops": [
                {"op": "entity_create", "args": {"doc": format!("map:{first}"), "name": "a"}},
                {"op": "entity_create", "args": {"doc": "map:second", "name": "b"}},
                {"op": "entity_delete", "args": {"ids": [424242]}},
            ]}),
        );
        assert!(error.is_err());
        let after: Vec<_> = editor
            .project
            .maps
            .iter()
            .map(|map| map.def.clone())
            .collect();
        assert_eq!(after, before);
        for map in &editor.project.maps {
            assert!(map.history.can_undo(), "{} lost its own step", map.name);
            assert!(!map.history.can_redo());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_batch_takes_its_material_edits_back() {
        let (mut editor, root) = editor("failed_batch_material");
        let at = editor.project.add_material(Default::default()).unwrap();
        let name = editor.project.materials[at].name.clone();
        let before = editor.project.materials[at].def.clone();
        let mut changed = before.clone();
        changed.base_mut().perceptual_roughness = 0.123;
        let patch = serde_json::to_value(&changed).unwrap();
        let error = run(
            &mut editor,
            "batch",
            json!({"ops": [
                {"op": "doc_update", "args": {"kind": "material", "name": name, "patch": patch}},
                {"op": "entity_delete", "args": {"ids": [424242]}},
            ]}),
        );
        assert!(error.is_err());
        assert_eq!(editor.project.materials[at].def, before);
        assert!(editor.project_history.undo_stamp().is_none());
        assert!(editor.project_history.redo_stamp().is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn every_waiting_op_is_known() {
        for name in WAITS {
            assert!(super::super::find(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_failed_batch_changes_nothing() {
        let (mut editor, root) = editor("failed_batch");
        let before = editor.map().def.clone();
        let error = run(
            &mut editor,
            "batch",
            json!({"ops": [
                {"op": "entity_create", "args": {"name": "house"}},
                {"op": "entity_delete", "args": {"ids": [424242]}},
            ]}),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, OpError::NOT_FOUND);
        assert!(
            error.message.contains("operation 1 (entity_delete)"),
            "{}",
            error.message
        );
        assert_eq!(editor.map().def, before);
        assert!(!editor.map().history.can_redo());

        for ops in [
            json!([{"op": "save"}]),
            json!([{"op": "batch", "args": {"ops": [{"op": "undo"}]}}]),
            json!([{"op": "entity_get", "args": {"id": "$3"}}]),
            json!([]),
        ] {
            let error = run(&mut editor, "batch", json!({"ops": ops}))
                .err()
                .unwrap();
            assert_eq!(error.code, OpError::INVALID, "{}", error.message);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn steps_of_an_agent_never_grow_into_each_other() {
        let (mut editor, root) = editor("sealed");
        let id = run(&mut editor, "entity_create", json!({"name": "a"}))
            .unwrap()
            .structured["id"]
            .as_u64()
            .unwrap();
        for x in [1.0, 2.0] {
            let patch = json!({"transform": {"translation": [x, 0.0, 0.0]}});
            run(
                &mut editor,
                "entity_update",
                json!({"id": id, "patch": patch}),
            )
            .unwrap();
            // what the user drags right after is a step of its own
            let mut after = editor.entity(EntityId(id)).unwrap().clone();
            after.transform.translation.y = x;
            editor.set_entity(after, true);
        }
        // four steps and the creation
        let undone = run(&mut editor, "undo", json!({"count": 4})).unwrap();
        assert_eq!(undone.structured["steps"], 4);
        let entity = editor.entity(EntityId(id)).unwrap();
        assert_eq!(entity.transform.translation.to_array(), [0.0; 3]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn save_writes_the_files() {
        let (mut editor, root) = editor("save");
        run(
            &mut editor,
            "entity_create",
            json!({"name": "written_by_an_op"}),
        )
        .unwrap();
        assert!(editor.project.is_dirty());
        let reply = run(&mut editor, "save", json!({})).unwrap();
        assert_eq!(reply.structured["saved"], true);
        let reopened = crate::project::Project::open(&root).unwrap();
        let names = |map: &crate::project::MapDoc| {
            map.def
                .entities
                .iter()
                .any(|entity| entity.name == "written_by_an_op")
        };
        assert!(reopened.maps.iter().any(names));
        let again = run(&mut editor, "save", json!({})).unwrap();
        assert_eq!(again.structured["saved"], false);
        let _ = std::fs::remove_dir_all(root);
    }
}
