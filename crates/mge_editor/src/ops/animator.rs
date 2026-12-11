//! Clips, parameters, layers, states and transitions of an animator, changed one by one.

use bevy::math::Vec2;
use mge_format::{
    AnimatorDef, AssetRef, ConditionDef, FoundState, LayerDef, LevelDef, LevelDefMut, MotionDef,
    NamedRef, ParamDef, ParamKind, StateDef, SubMachineDef, TransitionDef, TransitionFrom,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, OpError, OpResult, OpSpec, Reply, doc_edit::put, done, object, parse, patched};

pub const OPS: &[OpSpec] = &[OpSpec {
    name: "animator_edit",
    group: "animator",
    verb: "edit",
    title: "Change states and transitions of an animator",
    description: "Changes an animator step by step, all steps are one step of undo and none \
                  stays when one fails. A step is an object with `do`: clip_add {name, path}, \
                  clip_remove {clip}, param_add {name, kind}, param_set {param, kind}, \
                  param_rename {param, to} (users follow), param_remove {param}, layer_add {name}, \
                  layer_set {layer, patch} (name, weight, additive, mask), layer_remove {layer}, \
                  state_add {name, clip | motion | machine, inside}, state_set {state, patch} \
                  (name, speed, speed_param, motion), state_remove {state}, default {state}, \
                  transition_add {from, to, when, duration, exit_time, offset, interruptible}, \
                  transition_set {from, index, patch}, transition_remove {from, index}. \
                  Steps work on the first layer unless they name one with `layer`. States are \
                  named by name, \"machine/state\" inside a machine; from is a state or \"any\". \
                  A param kind is {\"Float\": 0.0}, {\"Int\": 0}, {\"Bool\": false} or \"Trigger\". \
                  `when` lists conditions like {\"param\": \"speed\", \"test\": {\"Greater\": 0.1}}, \
                  tests are Greater, Less, Equals, NotEquals, Is and \"Trigger\". A motion is \
                  {\"Clip\": index}, {\"Blend1d\": {\"param\": .., \"children\": [[at, motion]]}} or \
                  Blend2d; clip takes a clip name. The animator has to be playable in the end, \
                  the answer draws its states and transitions.",
    input_schema: || {
        let name = json!({"type": ["string", "integer"]});
        object(
            json!({
                "name": {"type": "string", "description": "The animator."},
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": {"type": "string", "enum": DOINGS},
                            "name": {"type": "string"},
                            "path": {"type": "string"},
                            "clip": name,
                            "param": {"type": "string"},
                            "kind": {},
                            "to": {"type": "string"},
                            "layer": name,
                            "state": {"type": "string"},
                            "inside": {"type": "string", "description": "The machine state a new state goes into."},
                            "motion": {},
                            "machine": {"type": "boolean"},
                            "from": {"type": "string"},
                            "index": {"type": "integer", "minimum": 0},
                            "when": {"type": "array", "items": {"type": "object"}},
                            "duration": {"type": "number"},
                            "exit_time": {"type": "number"},
                            "offset": {"type": "number"},
                            "interruptible": {"type": "boolean"},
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
    run: done!(animator_edit),
}];

const DOINGS: &[&str] = &[
    "clip_add",
    "clip_remove",
    "param_add",
    "param_set",
    "param_rename",
    "param_remove",
    "layer_add",
    "layer_set",
    "layer_remove",
    "state_add",
    "state_set",
    "state_remove",
    "default",
    "transition_add",
    "transition_set",
    "transition_remove",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnimatorEdit {
    name: String,
    steps: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    ClipAdd {
        name: String,
        path: String,
    },
    ClipRemove {
        clip: Value,
    },
    ParamAdd {
        name: String,
        kind: ParamKind,
    },
    ParamSet {
        param: String,
        kind: ParamKind,
    },
    ParamRename {
        param: String,
        to: String,
    },
    ParamRemove {
        param: String,
    },
    LayerAdd {
        name: String,
    },
    LayerSet {
        layer: Value,
        patch: Value,
    },
    LayerRemove {
        layer: Value,
    },
    StateAdd {
        layer: Option<Value>,
        name: String,
        clip: Option<Value>,
        motion: Option<MotionDef>,
        #[serde(default)]
        machine: bool,
        inside: Option<String>,
    },
    StateSet {
        layer: Option<Value>,
        state: String,
        patch: Value,
    },
    StateRemove {
        layer: Option<Value>,
        state: String,
    },
    Default {
        layer: Option<Value>,
        state: String,
    },
    TransitionAdd {
        layer: Option<Value>,
        from: String,
        to: String,
        #[serde(default)]
        when: Vec<ConditionDef>,
        duration: Option<f32>,
        exit_time: Option<f32>,
        offset: Option<f32>,
        interruptible: Option<bool>,
    },
    TransitionSet {
        layer: Option<Value>,
        from: String,
        index: usize,
        patch: Value,
    },
    TransitionRemove {
        layer: Option<Value>,
        from: String,
        index: usize,
    },
}

fn layer_at(def: &AnimatorDef, layer: Option<&Value>) -> Result<usize, OpError> {
    let at = match layer {
        None => (!def.layers.is_empty()).then_some(0),
        Some(Value::Number(number)) => number.as_u64().map(|at| at as usize),
        Some(Value::String(name)) => def.layers.iter().position(|layer| layer.name == *name),
        Some(_) => None,
    };
    at.filter(|at| *at < def.layers.len()).ok_or_else(|| {
        let names: Vec<&str> = def.layers.iter().map(|layer| layer.name.as_str()).collect();
        OpError::not_found(format!("no such layer, there are: {}", names.join(", ")))
    })
}

fn clip_at(def: &AnimatorDef, clip: &Value) -> Result<u32, OpError> {
    let at = match clip {
        Value::Number(number) => number.as_u64().map(|at| at as usize),
        Value::String(name) => def.clips.iter().position(|clip| clip.name == *name),
        _ => None,
    };
    at.filter(|at| *at < def.clips.len())
        .map(|at| at as u32)
        .ok_or_else(|| {
            let names: Vec<&str> = def.clips.iter().map(|clip| clip.name.as_str()).collect();
            OpError::not_found(format!("no clip {clip}, there are: {}", names.join(", ")))
        })
}

fn param_at(def: &AnimatorDef, name: &str) -> Result<usize, OpError> {
    def.param(name)
        .ok_or_else(|| OpError::not_found(format!("the animator has no parameter {name:?}")))
}

/// The path of a state, by its full name or the end of it.
fn state_path(layer: &LayerDef, name: &str) -> Result<Vec<usize>, OpError> {
    match layer.level().find(name) {
        FoundState::At(path) => Ok(path),
        FoundState::Unknown => Err(OpError::not_found(format!(
            "the layer {:?} has no state {name:?}",
            layer.name
        ))),
        FoundState::Unclear(names) => Err(OpError::invalid(format!(
            "{name:?} could be {}",
            names.join(" or ")
        ))),
    }
}

/// The level a state is in, with its index there.
fn level_of<'a>(
    layer: &'a mut LayerDef,
    path: &[usize],
) -> Result<(LevelDefMut<'a>, u32), OpError> {
    let (last, above) = path
        .split_last()
        .ok_or_else(|| OpError::invalid("no state"))?;
    let level =
        (layer.level_mut().at(above)).ok_or_else(|| OpError::failed("the state is gone"))?;
    Ok((level, *last as u32))
}

fn taken(what: &str, name: &str) -> OpError {
    OpError::invalid(format!("the {what} {name:?} is empty or taken"))
}

fn step(def: &mut AnimatorDef, step: Step) -> Result<(), OpError> {
    match step {
        Step::ClipAdd { name, path } => {
            if name.trim().is_empty() || def.clips.iter().any(|clip| clip.name == name) {
                return Err(taken("clip", &name));
            }
            let path = AssetRef::new(path.as_str());
            def.clips.push(NamedRef { name, path });
        }
        Step::ClipRemove { clip } => {
            let at = clip_at(def, &clip)?;
            if !def.remove_clip(at) {
                return Err(OpError::invalid(format!(
                    "a state still plays the clip {clip}"
                )));
            }
        }
        Step::ParamAdd { name, kind } => {
            if name.trim().is_empty() || def.param(&name).is_some() {
                return Err(taken("parameter", &name));
            }
            def.params.push(ParamDef { name, kind });
        }
        Step::ParamSet { param, kind } => {
            let at = param_at(def, &param)?;
            def.params[at].kind = kind;
        }
        Step::ParamRename { param, to } => {
            let at = param_at(def, &param)?;
            if param != to {
                if to.trim().is_empty() || def.param(&to).is_some() {
                    return Err(taken("parameter", &to));
                }
                def.rename_param(at, &to);
            }
        }
        Step::ParamRemove { param } => {
            let at = param_at(def, &param)?;
            def.remove_param(at);
        }
        Step::LayerAdd { name } => {
            if name.trim().is_empty() || def.layers.iter().any(|layer| layer.name == name) {
                return Err(taken("layer", &name));
            }
            def.layers.push(LayerDef::new(&name));
        }
        Step::LayerSet { layer, patch } => {
            let at = layer_at(def, Some(&layer))?;
            let layer = &mut def.layers[at];
            let mut after: LayerDef = patched(layer, &patch, "layer")?;
            (after.states, after.transitions, after.default_state) = (
                layer.states.clone(),
                layer.transitions.clone(),
                layer.default_state,
            );
            *layer = after;
        }
        Step::LayerRemove { layer } => {
            let at = layer_at(def, Some(&layer))?;
            def.layers.remove(at);
        }
        Step::StateAdd {
            layer,
            name,
            clip,
            motion,
            machine,
            inside,
        } => {
            if def.layers.is_empty() {
                def.layers.push(LayerDef::new("base"));
            }
            let at = layer_at(def, layer.as_ref())?;
            let motion = match (clip, motion, machine) {
                (Some(clip), None, false) => MotionDef::Clip(clip_at(def, &clip)?),
                (None, Some(motion), false) => motion,
                (None, None, true) => MotionDef::Machine(Box::<SubMachineDef>::default()),
                _ => return Err(OpError::invalid("give one of clip, motion or machine")),
            };
            let layer = &mut def.layers[at];
            let path = match &inside {
                Some(inside) => {
                    let path = state_path(layer, inside)?;
                    match layer.level().state_at(&path).map(|state| &state.motion) {
                        Some(MotionDef::Machine(_)) => path,
                        _ => return Err(OpError::invalid(format!("{inside:?} is no machine"))),
                    }
                }
                None => Vec::new(),
            };
            let level = (layer.level_mut().at(&path)).ok_or_else(|| OpError::failed("no level"))?;
            if name.trim().is_empty() || name.contains('/') || level.get().state(&name).is_some() {
                return Err(taken("state", &name));
            }
            let lowest = level
                .states
                .iter()
                .map(|state| state.position.y)
                .reduce(f32::max);
            let mut state = StateDef::new(&name, motion);
            state.position = Vec2::new(0.0, lowest.map_or(0.0, |y| y + 70.0));
            level.states.push(state);
        }
        Step::StateSet {
            layer,
            state,
            patch,
        } => {
            let at = layer_at(def, layer.as_ref())?;
            let path = state_path(&def.layers[at], &state)?;
            let (level, index) = level_of(&mut def.layers[at], &path)?;
            let before = &level.states[index as usize];
            let after: StateDef = patched(before, &patch, "state")?;
            let renamed = after.name != before.name;
            if renamed && (after.name.contains('/') || level.get().state(&after.name).is_some()) {
                return Err(taken("state", &after.name));
            }
            level.states[index as usize] = after;
        }
        Step::StateRemove { layer, state } => {
            let at = layer_at(def, layer.as_ref())?;
            let path = state_path(&def.layers[at], &state)?;
            let (mut level, index) = level_of(&mut def.layers[at], &path)?;
            level.remove_state(index);
        }
        Step::Default { layer, state } => {
            let at = layer_at(def, layer.as_ref())?;
            let path = state_path(&def.layers[at], &state)?;
            let (level, index) = level_of(&mut def.layers[at], &path)?;
            *level.default_state = index;
        }
        Step::TransitionAdd {
            layer,
            from,
            to,
            when,
            duration,
            exit_time,
            offset,
            interruptible,
        } => {
            let at = layer_at(def, layer.as_ref())?;
            let target = state_path(&def.layers[at], &to)?;
            let start = match from.as_str() {
                "any" => None,
                from => Some(state_path(&def.layers[at], from)?),
            };
            if let Some(start) = &start
                && start[..start.len() - 1] != target[..target.len() - 1]
            {
                return Err(OpError::invalid("a transition stays inside one machine"));
            }
            let (level, to) = level_of(&mut def.layers[at], &target)?;
            let from = match start {
                Some(start) => TransitionFrom::State(*start.last().unwrap() as u32),
                None => TransitionFrom::Any,
            };
            let mut transition = TransitionDef::new(from, to);
            transition.conditions = when;
            transition.duration = duration.unwrap_or(transition.duration);
            transition.exit_time = exit_time;
            transition.offset = offset.unwrap_or_default();
            transition.interruptible = interruptible.unwrap_or(transition.interruptible);
            level.transitions.push(transition);
        }
        Step::TransitionSet {
            layer,
            from,
            index,
            patch,
        } => {
            let (level, at) = transition_at(def, layer.as_ref(), &from, index)?;
            let before = &level.transitions[at];
            let mut after: TransitionDef = patched(before, &patch, "transition")?;
            (after.from, after.to) = (before.from, before.to);
            level.transitions[at] = after;
        }
        Step::TransitionRemove { layer, from, index } => {
            let (level, at) = transition_at(def, layer.as_ref(), &from, index)?;
            level.transitions.remove(at);
        }
    }
    Ok(())
}

/// The `index`th transition out of a state, or out of any state of the top level.
fn transition_at<'a>(
    def: &'a mut AnimatorDef,
    layer: Option<&Value>,
    from: &str,
    index: usize,
) -> Result<(LevelDefMut<'a>, usize), OpError> {
    let at = layer_at(def, layer)?;
    let (level, from) = match from {
        "any" => (def.layers[at].level_mut(), TransitionFrom::Any),
        name => {
            let path = state_path(&def.layers[at], name)?;
            let (level, state) = level_of(&mut def.layers[at], &path)?;
            (level, TransitionFrom::State(state))
        }
    };
    let found = (level.transitions.iter().enumerate())
        .filter(|(_, transition)| transition.from == from)
        .nth(index)
        .map(|(at, _)| at);
    match found {
        Some(found) => Ok((level, found)),
        None => Err(OpError::not_found(format!(
            "{from:?} has no transition {index}, count from 0"
        ))),
    }
}

/// States and transitions of a level, one line each.
fn draw_level(level: LevelDef, depth: usize, lines: &mut Vec<String>) {
    let pad = "  ".repeat(depth);
    for (index, state) in level.states.iter().enumerate() {
        let first = if index as u32 == level.default_state {
            " (start)"
        } else {
            ""
        };
        let motion = match &state.motion {
            MotionDef::Clip(clip) => format!("clip {clip}"),
            MotionDef::Blend1d { param, .. } => format!("blend by {param}"),
            MotionDef::Blend2d { x, y, .. } => format!("blend by {x}, {y}"),
            MotionDef::Machine(_) => "machine".to_owned(),
        };
        lines.push(format!("{pad}{}: {motion}{first}", state.name));
        let mut out = 0;
        for transition in level.transitions {
            if transition.from != TransitionFrom::State(index as u32) {
                continue;
            }
            let to = level.states.get(transition.to as usize);
            let to = to.map_or("?", |state| state.name.as_str());
            lines.push(format!("{pad}  {out} -> {to} {}", conditions(transition)));
            out += 1;
        }
        if let Some(inner) = level.inner(index) {
            draw_level(inner, depth + 1, lines);
        }
    }
    let any = level
        .transitions
        .iter()
        .filter(|t| t.from == TransitionFrom::Any);
    for (out, transition) in any.enumerate() {
        let to = level.states.get(transition.to as usize);
        let to = to.map_or("?", |state| state.name.as_str());
        lines.push(format!("{pad}any {out} -> {to} {}", conditions(transition)));
    }
}

fn conditions(transition: &TransitionDef) -> String {
    let tests: Vec<String> = (transition.conditions.iter())
        .map(|condition| format!("{} {:?}", condition.param, condition.test))
        .collect();
    match (tests.is_empty(), transition.exit_time) {
        (true, None) => String::new(),
        (true, Some(time)) => format!("at {time}"),
        (false, _) => format!("when {}", tests.join(" and ")),
    }
}

fn drawn(def: &AnimatorDef) -> String {
    let mut lines = Vec::new();
    let clips: Vec<String> = (def.clips.iter().enumerate())
        .map(|(index, clip)| format!("{index} {}", clip.name))
        .collect();
    lines.push(format!("clips: {}", clips.join(", ")));
    let params: Vec<String> = (def.params.iter())
        .map(|param| format!("{} {:?}", param.name, param.kind))
        .collect();
    lines.push(format!("parameters: {}", params.join(", ")));
    for layer in &def.layers {
        lines.push(format!("layer {}:", layer.name));
        draw_level(layer.level(), 1, &mut lines);
    }
    lines.join("\n")
}

fn animator_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: AnimatorEdit = parse(args)?;
    super::docs::load(&mut ctx.editor.project, "animator", &args.name);
    let doc = (ctx.editor.project.animators.iter())
        .find(|doc| doc.is(&args.name))
        .ok_or_else(|| OpError::not_found(format!("there is no animator {:?}", args.name)))?;
    let mut def = doc.def.clone();
    for (number, next) in args.steps.into_iter().enumerate() {
        let at = |mut error: OpError| {
            error.message = format!("step {number}: {}", error.message);
            error
        };
        let next: Step = parse(next).map_err(at)?;
        step(&mut def, next).map_err(at)?;
    }
    def.check()
        .map_err(|error| OpError::invalid(format!("the animator can not be played: {error}")))?;
    let graph = drawn(&def);
    let value = serde_json::to_value(&def)
        .map_err(|error| OpError::failed(format!("the animator could not be written: {error}")))?;
    let changed = put(ctx.editor, "animator", &args.name, value)?;
    let text = format!(
        "{} the animator {:?}\n{graph}",
        if changed {
            "changed"
        } else {
            "nothing changed in"
        },
        args.name,
    );
    Ok(Reply::said(
        text,
        json!({"name": args.name, "changed": changed, "graph": graph}),
    ))
}

#[cfg(test)]
mod tests {
    use mge_format::{MotionDef, TransitionFrom};
    use serde_json::json;

    use crate::ops::tests::{editor, run};

    #[test]
    fn an_animator_gets_states_and_ways_between_them() {
        let (mut editor, root) = editor("animator_edit");
        let made = run(
            &mut editor,
            "doc_create",
            json!({"kind": "animator", "name": "hero"}),
        )
        .unwrap();
        let name = made.structured["name"]
            .as_str()
            .unwrap_or("hero")
            .to_owned();
        let steps = json!([
            {"do": "clip_add", "name": "idle", "path": "anims/idle.clip"},
            {"do": "clip_add", "name": "run", "path": "anims/run.clip"},
            {"do": "param_add", "name": "speed", "kind": {"Float": 0.0}},
            {"do": "param_add", "name": "jump", "kind": "Trigger"},
            {"do": "layer_add", "name": "body"},
            {"do": "state_add", "layer": "body", "name": "idle", "clip": "idle"},
            {"do": "state_add", "layer": "body", "name": "air", "machine": true},
            {"do": "state_add", "layer": "body", "name": "rise", "inside": "air", "clip": 1},
            {"do": "state_add", "layer": "body", "name": "moving", "motion": {"Blend1d": {"param": "speed", "children": [[0.0, {"Clip": 0}], [1.0, {"Clip": 1}]]}}},
            {"do": "transition_add", "layer": "body", "from": "idle", "to": "moving", "when": [{"param": "speed", "test": {"Greater": 0.1}}]},
            {"do": "transition_add", "layer": "body", "from": "any", "to": "air", "when": [{"param": "jump", "test": "Trigger"}]},
            {"do": "transition_set", "layer": "body", "from": "idle", "index": 0, "patch": {"duration": 0.4}},
            {"do": "param_rename", "param": "speed", "to": "pace"},
            {"do": "default", "layer": "body", "state": "idle"},
        ]);
        let reply = run(
            &mut editor,
            "animator_edit",
            json!({"name": name, "steps": steps}),
        )
        .unwrap();
        let def = &editor
            .project
            .animators
            .iter()
            .find(|d| d.is(&name))
            .unwrap()
            .def;
        let body = def
            .layers
            .iter()
            .find(|layer| layer.name == "body")
            .unwrap();
        assert_eq!(body.states.len(), 3);
        assert!(
            matches!(&body.states[1].motion, MotionDef::Machine(machine) if machine.states.len() == 1)
        );
        let first = &body.transitions[0];
        assert_eq!(
            (first.from, first.to, first.duration),
            (TransitionFrom::State(0), 2, 0.4)
        );
        assert_eq!(first.conditions[0].param, "pace");
        assert!(reply.text.contains("any 0 -> air"), "{}", reply.text);

        // a state of another machine is out of reach, nothing stays
        let wrong = json!([
            {"do": "param_remove", "param": "jump"},
            {"do": "transition_add", "layer": "body", "from": "idle", "to": "air/rise"},
        ]);
        assert!(
            run(
                &mut editor,
                "animator_edit",
                json!({"name": name, "steps": wrong})
            )
            .is_err()
        );
        let def = &editor
            .project
            .animators
            .iter()
            .find(|d| d.is(&name))
            .unwrap()
            .def;
        assert!(def.param("jump").is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
