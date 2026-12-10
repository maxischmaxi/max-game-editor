//! The animator that is open in the graph, and how it runs on the stage.

use bevy::prelude::*;
use mge_anim::{
    BoneTransform, ClipBinding, ClipInfo, Machine, MorphBinding, MorphScratch, ParamValue,
    PoseScratch, Step, layer_masks, morph_layers, pose_layers,
};
use mge_format::{
    AnimClipDef, AnimatorDef, AssetRef, LayerDef, LevelDef, LevelDefMut, MotionDef, StateDef,
    SubMachineDef, TransitionDef, TransitionFrom,
};

use crate::{project::AnimatorDoc, state::Editor, workspace::Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    State(usize),
    Transition(usize),
}

#[derive(Default)]
pub struct MachineState {
    /// Index of the open animator in the project.
    pub open: Option<usize>,
    /// Layer the graph shows.
    pub layer: usize,
    /// Machine states the graph is inside of, from the layer down.
    pub path: Vec<usize>,
    pub picked: Option<Picked>,
    /// States marked to go into a machine together.
    pub group: Vec<usize>,
    /// How far the graph is moved in its panel.
    pub pan: Vec2,
    pub running: bool,
    /// The graph was used last, so the stage and undo follow it and not the clip.
    pub focus: bool,
    /// A transition is being drawn from here.
    pub linking: Option<TransitionFrom>,
    live: Option<Live>,
}

/// The open animator as it runs on the stage.
struct Live {
    key: (usize, u32),
    def: AnimatorDef,
    machine: Machine,
    /// Clip document of each clip of the animator.
    docs: Vec<Option<usize>>,
    /// Revision and bones each clip was bound for.
    bound: Vec<Option<(u32, ClipBinding)>>,
    bones: usize,
    infos: Vec<ClipInfo>,
    masks: Vec<Option<Vec<bool>>>,
    scratch: PoseScratch,
    pose: Vec<BoneTransform>,
    /// Clips of another model as the staged one plays them, with the revision of the clip
    /// and the build of the body they were made for. None inside where nothing came over.
    made: Vec<Option<Made>>,
    /// Revision and shapes each clip was bound for.
    morphs: Vec<Option<(u32, MorphBinding)>>,
    shapes: usize,
    morph_scratch: MorphScratch,
    /// Weight per shape of the stage, none where no clip that plays has one.
    weights: Vec<Option<f32>>,
    step: Step,
}

/// A clip brought over to the staged model and the build it was made for.
type Made = ((u32, u64), Option<AnimClipDef>);

/// The clip the stage plays for a clip of the animator: the one brought over when there is one.
fn played<'a>(made: &'a [Option<Made>], index: usize, def: &'a AnimClipDef) -> &'a AnimClipDef {
    let made = made.get(index).and_then(|made| made.as_ref()?.1.as_ref());
    made.unwrap_or(def)
}

impl MachineState {
    /// Weight the animator gives a shape of the stage, when the stage follows it.
    pub fn shape(&self, index: usize) -> Option<f32> {
        let live = self.live.as_ref()?;
        (self.focus && self.open.is_some())
            .then(|| live.weights.get(index).copied().flatten())
            .flatten()
    }

    /// Pose the animator puts the bones in, when the stage follows it.
    pub fn pose(&self, bones: usize) -> Option<&[BoneTransform]> {
        let live = self.live.as_ref()?;
        (self.focus && self.open.is_some() && live.pose.len() == bones).then_some(&live.pose[..])
    }

    /// State of the shown level a layer is in and how far, while the animator was started.
    pub fn playing(&self, layer: usize) -> Option<(usize, f32)> {
        let machine = &self.live.as_ref()?.machine;
        let path = machine.path(layer);
        let state = *path.strip_prefix(&self.path[..])?.first()?;
        Some((state, machine.leaf(layer)?.phase))
    }

    /// Value a parameter has on the stage.
    pub fn param(&self, index: usize) -> Option<ParamValue> {
        self.live.as_ref()?.machine.params.get(index).copied()
    }

    pub fn set_param(&mut self, index: usize, value: ParamValue) {
        if let Some(live) = &mut self.live {
            live.machine.set(index, value);
        }
    }

    /// Sends the stage to a state of the shown level, as a game would with `play`.
    pub fn go(&mut self, layer: usize, state: usize) {
        if let Some(live) = &mut self.live
            && layer < live.machine.layers.len()
        {
            let mut path = self.path.clone();
            path.push(state);
            live.machine.go(&live.def, layer, &path, 0.15, 0.0);
        }
    }

    /// Puts the animator back to where it starts.
    pub fn reset(&mut self) {
        self.running = false;
        self.live = None;
    }
}

impl Editor {
    pub fn animator_doc(&self) -> Option<&AnimatorDoc> {
        (self.project.animators.get(self.anim.machine.open?)).filter(|doc| !doc.gone)
    }

    pub fn animator_doc_mut(&mut self) -> Option<&mut AnimatorDoc> {
        (self.project.animators.get_mut(self.anim.machine.open?)).filter(|doc| !doc.gone)
    }

    /// Layer of the open animator the graph shows.
    pub fn graph_layer(&self) -> Option<&LayerDef> {
        self.animator_doc()?.def.layers.get(self.anim.machine.layer)
    }

    pub fn edit_animator(&mut self, coalesce: bool, change: impl FnOnce(&mut AnimatorDef)) {
        self.anim.machine.focus = true;
        // what does not run starts over with the changed values
        if !self.anim.machine.running {
            self.anim.machine.live = None;
        }
        if let Some(doc) = self.animator_doc_mut() {
            // a change the game could not load, as machines nested too deep, is not made
            let mut def = doc.def.clone();
            change(&mut def);
            if def.check().is_err() && doc.def.check().is_ok() {
                return;
            }
            doc.checkpoint(coalesce);
            doc.def = def;
            doc.settle();
        }
    }

    /// Changes the layer the graph shows.
    pub fn edit_layer(&mut self, coalesce: bool, change: impl FnOnce(&mut LayerDef)) {
        let layer = self.anim.machine.layer;
        self.edit_animator(coalesce, |def| {
            if let Some(layer) = def.layers.get_mut(layer) {
                change(layer);
            }
        });
    }

    /// The states the graph shows: those of the layer, or of the machine it is inside of.
    pub fn graph_level(&self) -> Option<LevelDef<'_>> {
        self.graph_layer()?.level().at(&self.anim.machine.path)
    }

    /// Changes the states the graph shows.
    pub fn edit_level(&mut self, coalesce: bool, change: impl FnOnce(&mut LevelDefMut)) {
        let layer = self.anim.machine.layer;
        let path = self.anim.machine.path.clone();
        self.edit_animator(coalesce, |def| {
            let level = def.layers.get_mut(layer).map(LayerDef::level_mut);
            if let Some(mut level) = level.and_then(|level| level.at(&path)) {
                change(&mut level);
            }
        });
    }

    /// Leaves machines that are gone, as after an undo.
    pub fn keep_graph_path(&mut self) {
        let Some(level) = self.graph_layer().map(LayerDef::level) else {
            self.anim.machine.path.clear();
            return;
        };
        let mut depth = self.anim.machine.path.len();
        while level.at(&self.anim.machine.path[..depth]).is_none() {
            depth -= 1;
        }
        if depth < self.anim.machine.path.len() {
            self.leave_machine(depth);
        }
    }

    /// Shows the states inside a machine state of the shown level.
    pub fn enter_machine(&mut self, state: usize) {
        if self
            .graph_level()
            .and_then(|level| level.inner(state))
            .is_none()
        {
            return;
        }
        self.anim.machine.path.push(state);
        self.anim.machine.picked = None;
        self.show_level();
    }

    /// Goes back up until the graph is this many machines deep.
    pub fn leave_machine(&mut self, depth: usize) {
        if depth >= self.anim.machine.path.len() {
            return;
        }
        let left = self.anim.machine.path[depth];
        self.anim.machine.path.truncate(depth);
        self.anim.machine.picked = Some(Picked::State(left));
        self.show_level();
    }

    /// Shows another layer from its top.
    pub fn show_layer(&mut self, layer: usize) {
        if self.anim.machine.layer != layer {
            self.anim.machine.layer = layer;
            self.anim.machine.path.clear();
            self.anim.machine.picked = None;
            self.show_level();
        }
    }

    /// Moves the graph to where the states of the level are.
    fn show_level(&mut self) {
        self.anim.machine.group.clear();
        self.anim.machine.linking = None;
        let corner = self.graph_level().and_then(|level| {
            level
                .states
                .iter()
                .map(|state| state.position)
                .reduce(Vec2::min)
        });
        self.anim.machine.pan = corner.map_or(Vec2::ZERO, |corner| GRAPH_CORNER - corner);
    }

    pub fn open_animator(&mut self, path: &AssetRef) {
        let index = match self.project.animator(path) {
            Ok(index) => index,
            Err(error) => {
                self.status = format!("could not open {}: {error}", path.as_str());
                return;
            }
        };
        self.show_animator(index);
    }

    /// Makes an animator for the staged model out of its clips.
    pub fn new_animator(&mut self) {
        let model = self.anim.model.clone();
        match self.project.new_animator(model.as_ref()) {
            Ok(index) => self.show_animator(index),
            Err(error) => self.status = format!("could not create the animator: {error}"),
        }
    }

    fn show_animator(&mut self, index: usize) {
        if self.anim.machine.open != Some(index) {
            self.anim.machine = MachineState::default();
        }
        self.anim.machine.open = Some(index);
        self.anim.machine.focus = true;
        self.anim.playing = false;
        // stage the model its clips were made for
        let clips: Vec<AssetRef> = self.project.animators[index]
            .def
            .clips
            .iter()
            .map(|clip| clip.path.clone())
            .collect();
        let model = clips.iter().find_map(|path| {
            let clip = self.project.clip(path).ok()?;
            self.project.clips[clip].def.model.clone()
        });
        if let Some(model) = model
            && self.project.root.join(model.as_str()).is_file()
            && self.anim.model.as_ref() != Some(&model)
        {
            self.anim.model = Some(model);
            self.anim.scene = 0;
        }
        self.workspace = Workspace::Animation;
        crate::workspace::remember(&self.project.root, self.workspace);
    }

    pub fn toggle_machine(&mut self) {
        self.anim.machine.focus = true;
        self.anim.machine.running = !self.anim.machine.running;
        self.anim.playing = false;
    }

    /// Adds a state that plays a clip of the animator.
    pub fn add_state(&mut self, position: Vec2, clip: u32) {
        let Some(name) = self
            .animator_doc()
            .and_then(|doc| doc.def.clips.get(clip as usize))
            .map(|clip| clip.name.clone())
        else {
            return;
        };
        self.push_state(&name, position, MotionDef::Clip(clip));
    }

    /// Adds a state with states of its own inside.
    pub fn add_machine(&mut self, position: Vec2) {
        let machine = Box::new(SubMachineDef::default());
        self.push_state("machine", position, MotionDef::Machine(machine));
    }

    fn push_state(&mut self, name: &str, position: Vec2, motion: MotionDef) {
        self.edit_level(false, |level| {
            let mut state = StateDef::new(&level.get().free_name(name), motion);
            state.position = position;
            level.states.push(state);
        });
        let last = self.graph_level().map(|level| level.states.len());
        self.anim.machine.picked = last
            .and_then(|count| count.checked_sub(1))
            .map(Picked::State);
    }

    /// Adds a transition, one out of a state waits for its end until it is told otherwise.
    pub fn link_states(&mut self, from: TransitionFrom, to: usize) {
        if from == TransitionFrom::State(to as u32) {
            return;
        }
        self.edit_level(false, |level| {
            let mut transition = TransitionDef::new(from, to as u32);
            if matches!(from, TransitionFrom::State(_)) {
                transition.exit_time = Some(1.0);
            }
            level.transitions.push(transition);
        });
        let last = self.graph_level().map(|level| level.transitions.len());
        self.anim.machine.picked = last
            .and_then(|count| count.checked_sub(1))
            .map(Picked::Transition);
    }

    pub fn delete_picked(&mut self) {
        let Some(picked) = self.anim.machine.picked.take() else {
            return;
        };
        self.anim.machine.group.clear();
        self.edit_level(false, |level| match picked {
            Picked::State(state) if state < level.states.len() => level.remove_state(state as u32),
            Picked::Transition(index) if index < level.transitions.len() => {
                level.transitions.remove(index);
            }
            _ => {}
        });
        if let Picked::State(state) = picked {
            let layer = self.anim.machine.layer;
            let path = self.anim.machine.path.clone();
            self.edit_animator(true, |def| {
                if let Some(layer) = def.layers.get_mut(layer) {
                    forget_inside(layer.level_mut(), &path, state as u32);
                }
            });
        }
    }

    /// Marks a state to go into a machine, or takes the mark off again.
    pub fn toggle_grouped(&mut self, state: usize) {
        let group = &mut self.anim.machine.group;
        match group.iter().position(|at| *at == state) {
            Some(at) => {
                group.remove(at);
            }
            None => group.push(state),
        }
    }

    /// Whether the machine the graph is inside of can be left from a state, or not anymore.
    pub fn toggle_exit(&mut self, state: usize) {
        self.edit_level(false, |level| {
            let count = level.states.len() as u32;
            let Some(exits) = level.exits.as_deref_mut() else {
                return;
            };
            let state = state as u32;
            // no exits stands for all of them
            if exits.is_empty() {
                exits.extend((0..count).filter(|at| *at != state));
            } else if let Some(at) = exits.iter().position(|at| *at == state) {
                exits.remove(at);
            } else {
                exits.push(state);
                exits.sort_unstable();
            }
            if exits.len() as u32 >= count {
                exits.clear();
            }
        });
    }

    /// Puts states of the shown level into a new machine state.
    pub fn group_states(&mut self, states: &[usize]) {
        let mut made = None;
        self.edit_level(false, |level| made = group(level, states));
        self.anim.machine.group.clear();
        self.anim.machine.picked = made.map(Picked::State);
    }

    /// Puts the states of a machine state back into the shown level.
    pub fn ungroup_state(&mut self, state: usize) {
        self.edit_level(false, |level| {
            ungroup(level, state);
        });
        self.anim.machine.group.clear();
        self.anim.machine.picked = None;
    }

    /// Adds a clip file to the open animator, its index either way.
    pub fn animator_clip(&mut self, path: &str) -> Option<u32> {
        let doc = self.animator_doc()?;
        if let Some(index) = doc
            .def
            .clips
            .iter()
            .position(|clip| clip.path.as_str() == path)
        {
            return Some(index as u32);
        }
        let file = path.rsplit('/').next().unwrap_or(path);
        let name = file.split('.').next().unwrap_or(file).to_owned();
        let path = AssetRef::new(path);
        self.edit_animator(false, |def| {
            def.clips.push(mge_format::NamedRef { name, path });
        });
        Some(self.animator_doc()?.def.clips.len() as u32 - 1)
    }
}

/// Where the first state of a level sits in the panel when the level is shown.
const GRAPH_CORNER: Vec2 = Vec2::new(40.0, 60.0);

/// Moves states of a level into a new machine state, its index.
///
/// What goes from inside to outside leaves from the machine and makes its state an exit. What
/// comes in from outside goes to the machine, which starts where the first of them went.
pub fn group(level: &mut LevelDefMut, picked: &[usize]) -> Option<usize> {
    let mut picked: Vec<usize> = picked
        .iter()
        .copied()
        .filter(|state| *state < level.states.len())
        .collect();
    picked.sort_unstable();
    picked.dedup();
    if picked.is_empty() {
        return None;
    }
    let inside = |state: u32| {
        picked
            .binary_search(&(state as usize))
            .ok()
            .map(|at| at as u32)
    };
    let outside = |state: u32| state - picked.partition_point(|at| *at < state as usize) as u32;
    let machine = (level.states.len() - picked.len()) as u32;

    let mut inner = SubMachineDef::default();
    let mut start = None;
    let mut kept = Vec::new();
    for mut transition in std::mem::take(level.transitions) {
        let from = match transition.from {
            TransitionFrom::State(state) => Some(state),
            TransitionFrom::Any => None,
        };
        match (from.and_then(inside), inside(transition.to)) {
            (Some(from), Some(to)) => {
                transition.from = TransitionFrom::State(from);
                transition.to = to;
                inner.transitions.push(transition);
                continue;
            }
            (Some(from), None) => {
                inner.exits.push(from);
                transition.from = TransitionFrom::State(machine);
                transition.to = outside(transition.to);
            }
            (None, to) => {
                if let Some(from) = from {
                    transition.from = TransitionFrom::State(outside(from));
                }
                transition.to = match to {
                    Some(to) => {
                        start.get_or_insert(to);
                        // it still leads to the state it led to
                        transition.into.insert(0, to);
                        machine
                    }
                    None => outside(transition.to),
                };
            }
        }
        kept.push(transition);
    }
    *level.transitions = kept;
    inner.exits.sort_unstable();
    inner.exits.dedup();
    if inner.exits.len() == picked.len() {
        inner.exits.clear();
    }

    match inside(*level.default_state) {
        Some(at) => {
            inner.default_state = at;
            *level.default_state = machine;
        }
        None => {
            inner.default_state = start.unwrap_or(0);
            *level.default_state = outside(*level.default_state);
        }
    }
    if let Some(exits) = level.exits.as_deref_mut() {
        for exit in exits.iter_mut() {
            *exit = if inside(*exit).is_some() {
                machine
            } else {
                outside(*exit)
            };
        }
        exits.sort_unstable();
        exits.dedup();
    }

    let mut position = Vec2::ZERO;
    for (index, state) in std::mem::take(level.states).into_iter().enumerate() {
        if picked.binary_search(&index).is_ok() {
            position += state.position / picked.len() as f32;
            inner.states.push(state);
        } else {
            level.states.push(state);
        }
    }
    let name = level.get().free_name("machine");
    let mut state = StateDef::new(&name, MotionDef::Machine(Box::new(inner)));
    state.position = position;
    level.states.push(state);
    Some(machine as usize)
}

/// Puts the states of a machine state into the level the machine is a state of.
///
/// What went to the machine goes to the state it starts in, what left from it leaves from each
/// of its exits.
/// Transitions from further out that led to `gone`, a state taken out of the machine at
/// `path`, lead to where that machine starts, those to later states follow them.
fn forget_inside(level: LevelDefMut, path: &[usize], gone: u32) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    for transition in level.transitions.iter_mut() {
        let leads = transition.to as usize == *first
            && transition.into.len() > rest.len()
            && transition
                .into
                .iter()
                .zip(rest)
                .all(|(at, on)| *at as usize == *on);
        if !leads {
            continue;
        }
        match transition.into[rest.len()] {
            at if at == gone => transition.into.truncate(rest.len()),
            at if at > gone => transition.into[rest.len()] = at - 1,
            _ => {}
        }
    }
    if let Some(inner) = level.at(&[*first]) {
        forget_inside(inner, rest, gone);
    }
}

pub fn ungroup(level: &mut LevelDefMut, state: usize) -> bool {
    if !matches!(
        level.states.get(state).map(|state| &state.motion),
        Some(MotionDef::Machine(_))
    ) {
        return false;
    }
    let MotionDef::Machine(inner) = level.states.remove(state).motion else {
        return false;
    };
    let inner = *inner;
    let machine = state as u32;
    let base = level.states.len() as u32;
    let count = inner.states.len() as u32;
    let start = base + inner.level().first().unwrap_or(0) as u32;
    let leaving: Vec<u32> = match inner.exits.is_empty() {
        true => (0..count).collect(),
        false => inner
            .exits
            .iter()
            .copied()
            .filter(|at| *at < count)
            .collect(),
    };
    let outer = |state: u32| if state > machine { state - 1 } else { state };
    // the place of the machine among the states of the level
    let moved = |state: u32, to: &mut Vec<u32>| match state == machine {
        true => to.extend(leaving.iter().map(|at| base + at)),
        false => to.push(outer(state)),
    };

    for mut state in inner.states {
        state.name = level.get().free_name(&state.name);
        level.states.push(state);
    }

    let mut all = Vec::new();
    for mut transition in std::mem::take(level.transitions) {
        let into = transition.to == machine;
        if into && count == 0 {
            continue;
        }
        transition.to = match (into, transition.into.first().copied()) {
            (true, Some(inside)) if inside < count => {
                transition.into.remove(0);
                base + inside
            }
            (true, _) => {
                transition.into.clear();
                start
            }
            (false, _) => outer(transition.to),
        };
        match transition.from {
            TransitionFrom::State(from) => {
                let mut sources = Vec::new();
                moved(from, &mut sources);
                for from in sources {
                    let mut transition = transition.clone();
                    transition.from = TransitionFrom::State(from);
                    all.push(transition);
                }
            }
            TransitionFrom::Any => all.push(transition),
        }
    }
    for mut transition in inner.transitions {
        if transition.to >= count {
            continue;
        }
        transition.to += base;
        match transition.from {
            TransitionFrom::State(from) => {
                transition.from = TransitionFrom::State(base + from);
                all.push(transition);
            }
            // any state of the machine was any of these
            TransitionFrom::Any => {
                for from in (base..base + count).filter(|from| *from != transition.to) {
                    let mut transition = transition.clone();
                    transition.from = TransitionFrom::State(from);
                    all.push(transition);
                }
            }
        }
    }
    *level.transitions = all;

    *level.default_state = match *level.default_state == machine && count > 0 {
        true => start,
        false => outer(*level.default_state),
    };
    if let Some(exits) = level.exits.as_deref_mut() {
        // the level was left from the machine whatever played in it
        let mut next = Vec::new();
        for exit in exits.iter() {
            match *exit == machine {
                true => next.extend(base..base + count),
                false => next.push(outer(*exit)),
            }
        }
        next.sort_unstable();
        next.dedup();
        if next.len() == level.states.len() {
            next.clear();
        }
        *exits = next;
    }
    true
}

/// Runs the open animator and works out the pose it gives.
pub(crate) fn run(mut editor: ResMut<Editor>, time: Res<Time>) {
    if editor.workspace != Workspace::Animation || editor.anim.machine.open.is_none() {
        return;
    }
    let editor = editor.as_mut();
    let Some((open, revision)) = editor
        .anim
        .machine
        .open
        .and_then(|open| Some((open, editor.project.animators.get(open)?.revision)))
    else {
        editor.anim.machine = MachineState::default();
        return;
    };
    if !editor.anim.machine.focus || editor.anim.bones.is_empty() {
        return;
    }

    let old = editor.anim.machine.live.take();
    let mut live = match old {
        Some(live) if live.key == (open, revision) => live,
        old => {
            let def = editor.project.animators[open].def.clone();
            let machine = match &old {
                Some(old) => Machine::renewed(&def, &old.def, &old.machine),
                None => Machine::new(&def),
            };
            let docs: Vec<Option<usize>> = def
                .clips
                .iter()
                .map(|clip| editor.project.clip(&clip.path).ok())
                .collect();
            Live {
                key: (open, revision),
                bound: vec![None; docs.len()],
                morphs: vec![None; docs.len()],
                made: vec![None; docs.len()],
                shapes: 0,
                morph_scratch: MorphScratch::default(),
                weights: Vec::new(),
                docs,
                def,
                machine,
                bones: 0,
                infos: Vec::new(),
                masks: Vec::new(),
                scratch: PoseScratch::default(),
                pose: Vec::new(),
                step: Step::default(),
            }
        }
    };

    // clips of another model play the way the game will play them
    let mut body = None;
    for index in 0..live.docs.len() {
        let doc = live.docs[index].and_then(|doc| editor.project.clips.get(doc));
        let foreign =
            doc.filter(|doc| doc.def.model.is_some() && doc.def.model != editor.anim.model);
        let Some(doc) = foreign else {
            if live.made[index].take().is_some() {
                live.bound[index] = None;
                live.morphs[index] = None;
            }
            continue;
        };
        let key = (doc.revision, *body.get_or_insert_with(|| editor.body_key()));
        if live.made[index].as_ref().is_none_or(|made| made.0 != key) {
            let clip = doc.def.clone();
            let made = editor.brought_over(&clip).ok();
            live.made[index] = Some((key, made.filter(|made| !made.tracks.is_empty())));
            live.bound[index] = None;
            live.morphs[index] = None;
        }
    }

    let bones = &editor.anim.bones;
    let names: Vec<&str> = bones.iter().map(|bone| bone.name.as_str()).collect();
    if live.bones != bones.len() || live.masks.len() != live.def.layers.len() {
        let parents: Vec<Option<usize>> = bones.iter().map(|bone| bone.parent).collect();
        live.masks = layer_masks(&live.def, &names, &parents);
        live.bound.iter_mut().for_each(|bound| *bound = None);
        live.bones = bones.len();
    }
    let shapes: Vec<(&str, &str)> = editor
        .anim
        .shapes
        .iter()
        .map(|shape| (shape.mesh.as_str(), shape.target.as_str()))
        .collect();
    if live.shapes != shapes.len() {
        live.morphs.iter_mut().for_each(|bound| *bound = None);
        live.shapes = shapes.len();
    }
    let clips = &editor.project.clips;
    live.infos.clear();
    let made = &live.made;
    for (index, ((doc, bound), morphs)) in live
        .docs
        .iter()
        .zip(&mut live.bound)
        .zip(&mut live.morphs)
        .enumerate()
    {
        let Some(doc) = doc.and_then(|doc| clips.get(doc)) else {
            live.infos.push(ClipInfo {
                duration: 0.0,
                looping: true,
            });
            continue;
        };
        live.infos.push(ClipInfo {
            duration: doc.def.duration,
            looping: doc.def.looping,
        });
        if bound.as_ref().is_none_or(|bound| bound.0 != doc.revision) {
            let def = played(made, index, &doc.def);
            *bound = Some((doc.revision, ClipBinding::new(def, &names)));
        }
        if morphs.as_ref().is_none_or(|bound| bound.0 != doc.revision) {
            let def = played(made, index, &doc.def);
            *morphs = Some((doc.revision, MorphBinding::new(def, &shapes)));
        }
    }

    if editor.anim.machine.running {
        live.step.clear();
        let seconds = time.delta_secs() * editor.anim.speed;
        live.machine
            .advance(&live.def, &live.infos, seconds, &mut live.step);
    }

    let rest: Vec<BoneTransform> = bones.iter().map(|bone| bone.rest).collect();
    let (docs, bound) = (&live.docs, &live.bound);
    let clip = |index: u32| {
        let index = index as usize;
        let doc = clips.get((*docs.get(index)?)?)?;
        Some((
            played(made, index, &doc.def),
            &bound.get(index)?.as_ref()?.1,
        ))
    };
    pose_layers(
        &live.def,
        &live.machine,
        &live.infos,
        &clip,
        &rest,
        &live.masks,
        &mut live.scratch,
        &mut live.pose,
    );
    let morphs = &live.morphs;
    let clip = |index: u32| {
        let index = index as usize;
        let doc = clips.get((*docs.get(index)?)?)?;
        Some((
            played(made, index, &doc.def),
            &morphs.get(index)?.as_ref()?.1,
        ))
    };
    morph_layers(
        &live.def,
        &live.machine,
        &live.infos,
        &clip,
        shapes.len(),
        &mut live.morph_scratch,
        &mut live.weights,
    );
    editor.anim.machine.live = Some(live);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::tests::editor;

    #[test]
    fn a_new_animator_has_a_state_for_each_clip_of_the_model() {
        let (mut editor, root) = editor("animator_new");
        editor.new_animator();
        let doc = editor.animator_doc().unwrap();
        assert!(root.join(doc.path.as_str()).is_file());
        assert_eq!(doc.def.layers.len(), 1);
        assert_eq!(editor.workspace, Workspace::Animation);
    }

    #[test]
    fn states_and_transitions_come_and_go_with_undo() {
        let (mut editor, _root) = editor("animator_edit");
        editor.new_animator();
        let clip = editor.animator_clip("assets/anims/walk.anim.ron").unwrap();
        assert_eq!(
            editor.animator_clip("assets/anims/walk.anim.ron"),
            Some(clip)
        );
        let before = editor.graph_layer().unwrap().states.len();

        editor.add_state(Vec2::new(10.0, 20.0), clip);
        editor.add_state(Vec2::new(10.0, 90.0), clip);
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.states.len(), before + 2);
        assert_ne!(layer.states[before].name, layer.states[before + 1].name);

        editor.link_states(TransitionFrom::State(before as u32), before + 1);
        editor.link_states(TransitionFrom::State(before as u32), before);
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.transitions.len(), 1);
        assert_eq!(layer.transitions[0].exit_time, Some(1.0));

        editor.anim.machine.picked = Some(Picked::State(before + 1));
        editor.delete_picked();
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.states.len(), before + 1);
        assert!(layer.transitions.is_empty());

        editor.undo();
        let layer = editor.graph_layer().unwrap();
        assert_eq!(layer.states.len(), before + 2);
        assert_eq!(layer.transitions.len(), 1);
        assert!(editor.project.is_dirty());
    }

    /// Four states in a row that go around, with a way in from anywhere.
    fn row() -> LayerDef {
        let mut layer = LayerDef::new("base");
        layer.states = ["a", "b", "c", "d"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let mut state = StateDef::new(name, MotionDef::Clip(0));
                state.position = Vec2::new(index as f32 * 100.0, 0.0);
                state
            })
            .collect();
        let link = |from: u32, to: u32, duration: f32| {
            let mut transition = TransitionDef::new(TransitionFrom::State(from), to);
            transition.exit_time = Some(1.0);
            transition.duration = duration;
            transition
        };
        layer.transitions = vec![
            link(0, 1, 0.1),
            link(1, 2, 0.2),
            link(2, 3, 0.3),
            link(3, 0, 0.4),
            link(2, 2, 0.5),
            TransitionDef::new(TransitionFrom::Any, 1),
            TransitionDef::new(TransitionFrom::Any, 3),
        ];
        layer
    }

    /// The transitions of a level by the names of their ends, in no order.
    fn links(level: LevelDef) -> Vec<(String, String, String)> {
        let name = |state: u32| level.states[state as usize].name.clone();
        let mut links: Vec<_> = level
            .transitions
            .iter()
            .map(|transition| {
                let from = match transition.from {
                    TransitionFrom::State(state) => name(state),
                    TransitionFrom::Any => "*".into(),
                };
                (
                    from,
                    name(transition.to),
                    format!("{:.1}", transition.duration),
                )
            })
            .collect();
        links.sort();
        links
    }

    #[test]
    fn states_go_into_a_machine_and_come_out_as_they_were() {
        let mut layer = row();
        let before = links(layer.level());

        let made = group(&mut layer.level_mut(), &[2, 1, 2, 9]);
        assert_eq!(made, Some(2));
        let names: Vec<&str> = layer.states.iter().map(|state| &state.name[..]).collect();
        assert_eq!(names, ["a", "d", "machine"]);
        assert_eq!(layer.states[2].position, Vec2::new(150.0, 0.0));
        let link = |from: &str, to: &str, duration: &str| (from.into(), to.into(), duration.into());
        assert_eq!(
            links(layer.level()),
            [
                link("*", "d", "0.2"),
                link("*", "machine", "0.2"),
                link("a", "machine", "0.1"),
                link("d", "a", "0.4"),
                link("machine", "d", "0.3"),
            ]
        );
        let MotionDef::Machine(inner) = &layer.states[2].motion else {
            panic!("no machine");
        };
        assert_eq!(
            links(inner.level()),
            [link("b", "c", "0.2"), link("c", "c", "0.5")]
        );
        // it is entered where the transition went and left where the other one came from
        assert_eq!((inner.default_state, &inner.exits[..]), (0, &[1][..]));
        assert_eq!(
            AnimatorDef {
                layers: vec![layer.clone()],
                ..default()
            }
            .check(),
            Ok(())
        );

        assert!(!ungroup(&mut layer.level_mut(), 0));
        assert!(ungroup(&mut layer.level_mut(), 2));
        let names: Vec<&str> = layer.states.iter().map(|state| &state.name[..]).collect();
        assert_eq!(names, ["a", "d", "b", "c"]);
        assert_eq!(links(layer.level()), before);
        assert_eq!(layer.default_state, 0);
    }

    #[test]
    fn the_start_and_the_exits_follow_states_into_a_machine() {
        let mut layer = row();
        layer.default_state = 2;
        // all of them at once: nothing is left outside to go to
        assert_eq!(group(&mut layer.level_mut(), &[0, 1, 2, 3]), Some(0));
        assert_eq!(layer.default_state, 0);
        let MotionDef::Machine(inner) = &mut layer.states[0].motion else {
            panic!("no machine");
        };
        assert_eq!((inner.default_state, inner.exits.len()), (2, 0));
        assert_eq!(inner.transitions.len(), 5);

        // inside a machine the exits move along
        inner.exits = vec![0, 3];
        let made = group(&mut inner.level_mut(), &[0, 1]).unwrap();
        assert_eq!(inner.exits, [1, 2]);
        assert!(ungroup(&mut inner.level_mut(), made));
        let names: Vec<&str> = inner.states.iter().map(|state| &state.name[..]).collect();
        assert_eq!(names, ["c", "d", "a", "b"]);
        // the level was left from the machine, so it is from both that were in it
        assert_eq!(inner.exits, [1, 2, 3]);
        assert_eq!(inner.default_state, 0);

        // a machine without states goes without a trace
        let mut layer = row();
        layer
            .states
            .push(StateDef::new("empty", MotionDef::Machine(default())));
        layer
            .transitions
            .push(TransitionDef::new(TransitionFrom::State(0), 4));
        assert!(ungroup(&mut layer.level_mut(), 4));
        assert_eq!(links(layer.level()), links(row().level()));
    }

    #[test]
    fn transitions_keep_the_state_they_lead_to_inside_a_machine() {
        let mut layer = row();
        let mut level = layer.level_mut();
        // b and c go into a machine, a → b and any → b still lead to b
        let machine = group(&mut level, &[1, 2]).unwrap();
        let entering: Vec<&TransitionDef> = level
            .transitions
            .iter()
            .filter(|transition| transition.to as usize == machine)
            .collect();
        assert!(!entering.is_empty());
        assert!(entering.iter().all(|transition| transition.into == [0]));

        // b goes: they lead to where the machine starts
        level.at(&[machine]).unwrap().remove_state(0);
        forget_inside(layer.level_mut(), &[machine], 0);
        let level = layer.level();
        assert!(
            level
                .transitions
                .iter()
                .all(|transition| transition.into.is_empty())
        );
    }

    #[test]
    fn the_stage_plays_clips_of_another_model_and_their_shapes() {
        use crate::anim::{Shape, tests::bones};
        use crate::glb_write::{Imported, Node, write};
        use bevy::ecs::system::RunSystemOnce;
        use mge_format::{Document, MorphTrackDef, NamedRef, RotChannel, ScalarCurve, ScalarKey};

        let (mut editor, root) = editor("animator_other_model");
        let node = |name: &str, parent, translation: Vec3| Node {
            name: name.to_owned(),
            parent,
            translation,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            mesh: None,
            skin: None,
        };
        let source = Imported {
            nodes: vec![
                node("mixamorig:Hips", None, Vec3::Y * 2.0),
                node("mixamorig:LeftUpLeg", Some(0), Vec3::X * 0.2),
                node("mixamorig:LeftLeg", Some(1), Vec3::NEG_Y),
                node("mixamorig:LeftFoot", Some(2), Vec3::NEG_Y),
            ],
            meshes: Vec::new(),
            skins: Vec::new(),
            materials: Vec::new(),
            images: Vec::new(),
            clips: Vec::new(),
        };
        std::fs::create_dir_all(root.join("assets/models")).unwrap();
        std::fs::write(root.join("assets/models/dancer.glb"), write(&source)).unwrap();

        let bend = Quat::from_rotation_x(0.6);
        let mut clip = AnimClipDef::new(1.0);
        clip.model = Some(AssetRef::new("assets/models/dancer.glb"));
        clip.track_mut("mixamorig:LeftUpLeg").rotation =
            RotChannel::Sampled(vec![(0.0, bend), (1.0, bend)]);
        clip.morphs.push(MorphTrackDef {
            mesh: "face".into(),
            target: "smile".into(),
            weight: ScalarCurve {
                keys: vec![ScalarKey::new(0.0, 1.0), ScalarKey::new(1.0, 1.0)],
            },
        });
        let path = AssetRef::new("assets/anims/dancer/kick.anim.ron");
        std::fs::create_dir_all(root.join("assets/anims/dancer")).unwrap();
        std::fs::write(root.join(path.as_str()), clip.to_ron().unwrap()).unwrap();

        editor.new_animator();
        editor.edit_animator(false, |def| {
            *def = AnimatorDef::of_clips(vec![NamedRef {
                name: "kick".into(),
                path: path.clone(),
            }]);
        });
        // another model than the one the clip was made for stands on the stage
        editor.workspace = Workspace::Animation;
        editor.anim.model = Some(AssetRef::new("assets/models/hero.glb"));
        editor.anim.bones = bones(&[
            ("pelvis", None, Vec3::Y),
            ("thigh_l", Some(0), Vec3::X * 0.1),
            ("calf_l", Some(1), Vec3::NEG_Y * 0.5),
            ("foot_l", Some(2), Vec3::NEG_Y * 0.5),
        ]);
        let shape = |target: &str| Shape {
            mesh: "face".into(),
            target: target.into(),
            rest: 0.25,
        };
        editor.anim.shapes = vec![shape("smile"), shape("frown")];
        editor.anim.machine.focus = true;

        let mut world = World::new();
        world.insert_resource(editor);
        world.insert_resource(Time::<()>::default());
        world.run_system_once(run).unwrap();

        let editor = world.resource::<Editor>();
        let pose = editor
            .anim
            .machine
            .pose(4)
            .expect("the animator poses the stage");
        // no bone of the staged model has the names of the clip, the body parts carry it over
        assert!(
            pose[1].rotation.angle_between(bend) < 1e-3,
            "{}",
            editor.status
        );
        assert_eq!(editor.anim.machine.shape(0), Some(1.0));
        // a shape no clip has is left to the model
        assert_eq!(editor.anim.machine.shape(1), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_graph_goes_into_machines_and_back() {
        let (mut editor, _root) = editor("animator_machines");
        editor.new_animator();
        let clip = editor.animator_clip("assets/anims/walk.anim.ron").unwrap();
        let before = editor.graph_level().unwrap().states.len();
        editor.add_state(Vec2::new(10.0, 20.0), clip);
        editor.add_state(Vec2::new(210.0, 20.0), clip);
        editor.link_states(TransitionFrom::State(before as u32), before + 1);

        editor.toggle_grouped(before);
        editor.toggle_grouped(before + 1);
        editor.toggle_grouped(before + 1);
        let group = editor.anim.machine.group.clone();
        assert_eq!(group, [before]);
        editor.group_states(&group);
        // the machine comes after the states that stayed
        let machine = before + 1;
        assert_eq!(editor.anim.machine.picked, Some(Picked::State(machine)));
        let level = editor.graph_level().unwrap();
        assert_eq!(level.states.len(), before + 2);
        assert!(level.inner(machine).is_some());

        // only a machine is gone into
        editor.enter_machine(before);
        assert!(editor.anim.machine.path.is_empty());
        editor.enter_machine(machine);
        assert_eq!(editor.anim.machine.path, [machine]);
        assert_eq!(editor.graph_level().unwrap().states.len(), 1);
        // the one state inside is in view
        let position = editor.graph_level().unwrap().states[0].position;
        assert_eq!(editor.anim.machine.pan + position, GRAPH_CORNER);

        editor.add_machine(Vec2::new(50.0, 50.0));
        editor.add_state(Vec2::new(50.0, 150.0), clip);
        editor.link_states(TransitionFrom::State(0), 2);
        editor.enter_machine(1);
        editor.add_state(Vec2::ZERO, clip);
        assert_eq!(editor.anim.machine.path, [machine, 1]);
        let layer = editor.graph_layer().unwrap().level();
        let name = layer.name_of(&[machine, 1, 0]).unwrap();
        assert_eq!(
            layer.find(&name),
            mge_format::FoundState::At(vec![machine, 1, 0])
        );
        assert_eq!(editor.animator_doc().unwrap().def.check(), Ok(()));

        editor.leave_machine(1);
        assert_eq!(editor.anim.machine.picked, Some(Picked::State(1)));
        editor.toggle_exit(2);
        let exits = |editor: &Editor| editor.graph_level().unwrap().exits.to_vec();
        assert_eq!(exits(&editor), [0, 1]);
        editor.toggle_exit(1);
        assert_eq!(exits(&editor), [0]);
        editor.toggle_exit(2);
        assert_eq!(exits(&editor), [0, 2]);
        editor.toggle_exit(1);
        assert!(exits(&editor).is_empty());

        // the machine the graph is in goes with an undo of what made it
        editor.enter_machine(1);
        while editor
            .graph_layer()
            .unwrap()
            .level()
            .at(&[machine, 1])
            .is_some()
        {
            editor.undo();
        }
        editor.keep_graph_path();
        assert_eq!(editor.anim.machine.path, [machine]);
        editor.leave_machine(0);
        editor.ungroup_state(machine);
        let level = editor.graph_level().unwrap();
        assert!(
            level
                .states
                .iter()
                .all(|state| !matches!(state.motion, MotionDef::Machine(_)))
        );
        assert_eq!(editor.animator_doc().unwrap().def.check(), Ok(()));
    }
}
