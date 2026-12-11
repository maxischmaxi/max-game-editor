//! Emitters of a particle effect, changed one by one instead of as a whole.

use mge_format::EmitterDef;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, object, parse, patched};
use crate::{project::EffectDoc, vfx_edit as edit};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "effect_edit",
    group: "effect",
    verb: "edit",
    title: "Change the emitters of an effect",
    description: "Changes the emitters of a particle effect step by step, all steps are one step \
                  of undo and none stays when one fails. A step is an object with `do`: add \
                  {name, patch} adds an emitter behind the others, set {emitter, patch} changes \
                  one with a merge patch of how doc_get shows it, duplicate {emitter, name}, \
                  delete {emitter} (one stays at least), rename {emitter, to} (sub emitters that \
                  name it follow), move {emitter, to} puts it at that place. Emitters are named by \
                  name or index. A sub emitter is {\"emitter\": name, \"on\": event, \"count\": \
                  range, \"inherit\": 0.5}, the emitter it names should have rate 0 and no bursts. \
                  doc_create can start an effect from a starter.",
    input_schema: || {
        let emitter = json!({"type": ["string", "integer"], "description": "Name or index."});
        object(
            json!({
                "name": {"type": "string", "description": "The effect."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": ["add", "set", "duplicate", "delete", "rename", "move"]},
                            "emitter": emitter,
                            "name": {"type": "string"},
                            "to": {"type": ["string", "integer"], "description": "New name, or new place counted from 0."},
                            "patch": {"type": "object"},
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
    run: done!(effect_edit),
}];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EffectEdit {
    name: String,
    steps: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    Add {
        name: Option<String>,
        patch: Option<Value>,
    },
    Set {
        emitter: Value,
        patch: Value,
    },
    Duplicate {
        emitter: Value,
        name: Option<String>,
    },
    Delete {
        emitter: Value,
    },
    Rename {
        emitter: Value,
        to: String,
    },
    Move {
        emitter: Value,
        to: usize,
    },
}

fn emitter_at(doc: &EffectDoc, value: &Value) -> Result<usize, OpError> {
    let at = match value {
        Value::Number(number) => number.as_u64().map(|at| at as usize),
        Value::String(name) => doc.def.emitters.iter().position(|e| e.name == *name),
        _ => None,
    };
    at.filter(|at| *at < doc.def.emitters.len()).ok_or_else(|| {
        let names: Vec<&str> = doc.def.emitters.iter().map(|e| e.name.as_str()).collect();
        OpError::not_found(format!(
            "no emitter {value}, there are: {}",
            names.join(", ")
        ))
    })
}

fn rename(doc: &mut EffectDoc, at: usize, to: &str) -> Result<(), OpError> {
    if doc.def.emitters[at].name == to || edit::rename_emitter(doc, at, to) {
        return Ok(());
    }
    Err(OpError::invalid(format!(
        "the emitter {to:?} is empty or taken"
    )))
}

/// Changes an emitter with a merge patch, a new name goes through [`rename`].
fn set(doc: &mut EffectDoc, at: usize, patch: &Value) -> Result<(), OpError> {
    let before = &doc.def.emitters[at];
    let mut after: EmitterDef = patched(before, patch, "emitter")?;
    let name = std::mem::replace(&mut after.name, before.name.clone());
    doc.def.emitters[at] = after;
    rename(doc, at, &name)
}

fn step(doc: &mut EffectDoc, step: Step) -> Result<(), OpError> {
    match step {
        Step::Add { name, patch } => {
            let at = edit::add_emitter(doc);
            if let Some(name) = name {
                rename(doc, at, &name)?;
            }
            if let Some(patch) = patch {
                set(doc, at, &patch)?;
            }
        }
        Step::Set { emitter, patch } => {
            let at = emitter_at(doc, &emitter)?;
            set(doc, at, &patch)?;
        }
        Step::Duplicate { emitter, name } => {
            let at = emitter_at(doc, &emitter)?;
            let copy = edit::duplicate_emitter(doc, at).unwrap_or(at);
            if let Some(name) = name {
                rename(doc, copy, &name)?;
            }
        }
        Step::Delete { emitter } => {
            let at = emitter_at(doc, &emitter)?;
            if !edit::delete_emitter(doc, at) {
                return Err(OpError::invalid("an effect keeps one emitter at least"));
            }
        }
        Step::Rename { emitter, to } => {
            let at = emitter_at(doc, &emitter)?;
            rename(doc, at, &to)?;
        }
        Step::Move { emitter, to } => {
            let at = emitter_at(doc, &emitter)?;
            let count = doc.def.emitters.len();
            // move_emitter puts it in front of `to`, behind the last one at count
            let before = if to > at { to + 1 } else { to };
            edit::move_emitter(doc, at, before.min(count));
        }
    }
    Ok(())
}

fn effect_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: EffectEdit = parse(args)?;
    super::docs::load(&mut ctx.editor.project, "effect", &args.name);
    let doc = (ctx.editor.project.effects.iter())
        .find(|doc| doc.name == args.name)
        .ok_or_else(|| OpError::not_found(format!("there is no effect {:?}", args.name)))?;
    let mut scratch = EffectDoc::new(doc.name.clone(), doc.path.clone(), doc.def.clone());
    for (number, next) in args.steps.into_iter().enumerate() {
        let at = |mut error: OpError| {
            error.message = format!("step {number}: {}", error.message);
            error
        };
        let next: Step = parse(next).map_err(at)?;
        step(&mut scratch, next).map_err(at)?;
    }
    // a sub emitter that names nothing is a slip
    let names: Vec<&str> = scratch
        .def
        .emitters
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    for emitter in &scratch.def.emitters {
        for sub in &emitter.sub_emitters {
            if !names.contains(&sub.emitter.as_str()) {
                return Err(OpError::invalid(format!(
                    "{:?} emits into {:?}, there is no such emitter",
                    emitter.name, sub.emitter
                )));
            }
        }
    }
    let emitters: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    let value = serde_json::to_value(&scratch.def)
        .map_err(|error| OpError::failed(format!("the effect could not be written: {error}")))?;
    let changed = put(ctx.editor, "effect", &args.name, value)?;
    let text = format!(
        "{} the effect {:?}, emitters: {}",
        if changed {
            "changed"
        } else {
            "nothing changed in"
        },
        args.name,
        emitters.join(", ")
    );
    Ok(Reply::said(
        text,
        json!({"name": args.name, "changed": changed, "emitters": emitters}),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn emitters_are_added_renamed_and_moved() {
        let (mut editor, root) = editor("effect_edit");
        let made = run(
            &mut editor,
            "doc_create",
            json!({"kind": "effect", "name": "boom", "starter": "smoke"}),
        )
        .unwrap();
        assert_eq!(made.structured["name"], "boom");
        let first = editor
            .project
            .effects
            .iter()
            .find(|d| d.name == "boom")
            .unwrap()
            .def
            .emitters[0]
            .name
            .clone();
        let steps = json!([
            {"do": "add", "name": "sparks", "patch": {"rate": 0.0, "max_particles": 64}},
            {"do": "set", "emitter": first, "patch": {"sub_emitters": [{"emitter": "sparks", "on": "Death", "count": {"min": 2.0, "max": 4.0}, "inherit": 0.5}]}},
            {"do": "rename", "emitter": "sparks", "to": "embers"},
            {"do": "move", "emitter": "embers", "to": 0},
        ]);
        let reply = run(
            &mut editor,
            "effect_edit",
            json!({"name": "boom", "steps": steps}),
        )
        .unwrap();
        assert_eq!(reply.structured["emitters"][0], "embers");
        let def = &editor
            .project
            .effects
            .iter()
            .find(|d| d.name == "boom")
            .unwrap()
            .def;
        assert_eq!(def.emitters[1].sub_emitters[0].emitter, "embers");
        assert_eq!(def.emitters[0].max_particles, 64);

        // a sub emitter into nothing is refused
        let wrong = json!([{"do": "delete", "emitter": "embers"}, {"do": "set", "emitter": 0, "patch": {"sub_emitters": [{"emitter": "ghost", "on": "Death", "count": {"min": 1.0, "max": 1.0}, "inherit": 0.0}]}}]);
        assert!(
            run(
                &mut editor,
                "effect_edit",
                json!({"name": "boom", "steps": wrong})
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
