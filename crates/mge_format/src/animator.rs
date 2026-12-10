use bevy_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, NamedRef};

/// Which clip a model plays when: states, the ways between them and what they depend on.
///
/// Without transitions it is a plain set of named clips a game switches by hand.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AnimatorDef {
    /// The clips the states play, motions name them by index.
    #[serde(default)]
    pub clips: Vec<NamedRef>,
    /// Values a game sets to steer the states.
    #[serde(default)]
    pub params: Vec<ParamDef>,
    /// Played on top of each other, the first one is the base.
    #[serde(default)]
    pub layers: Vec<LayerDef>,
}

impl AnimatorDef {
    /// One state per clip, named like it, and nothing between them.
    pub fn of_clips(clips: Vec<NamedRef>) -> Self {
        let states = clips
            .iter()
            .enumerate()
            .map(|(index, clip)| StateDef {
                position: Vec2::new(0.0, index as f32 * 70.0),
                ..StateDef::new(&clip.name, MotionDef::Clip(index as u32))
            })
            .collect();
        Self {
            clips,
            params: Vec::new(),
            layers: vec![LayerDef {
                states,
                ..LayerDef::new("base")
            }],
        }
    }

    pub fn param(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|param| param.name == name)
    }

    /// Whether a state plays the clip.
    pub fn uses_clip(&self, clip: u32) -> bool {
        let mut used = false;
        for layer in &self.layers {
            for state in &layer.states {
                state
                    .motion
                    .clone()
                    .visit_clips(&mut |index| used |= *index == clip);
            }
        }
        used
    }

    /// Takes a clip no state plays out of the animator. Does nothing while one does.
    pub fn remove_clip(&mut self, clip: u32) -> bool {
        if clip as usize >= self.clips.len() || self.uses_clip(clip) {
            return false;
        }
        self.clips.remove(clip as usize);
        for layer in &mut self.layers {
            for state in &mut layer.states {
                state.motion.visit_clips(&mut |index| {
                    if *index > clip {
                        *index -= 1;
                    }
                });
            }
        }
        true
    }

    /// Gives a parameter another name wherever it is used.
    pub fn rename_param(&mut self, index: usize, name: &str) {
        let Some(param) = self.params.get_mut(index) else {
            return;
        };
        let old = std::mem::replace(&mut param.name, name.to_owned());
        let rename = |used: &mut String| {
            if *used == old {
                name.clone_into(used);
            }
        };
        for layer in &mut self.layers {
            for state in &mut layer.states {
                state.speed_param.iter_mut().for_each(rename);
                state.motion.visit_params(&mut |used| rename(used));
            }
            for transition in &mut layer.transitions {
                for condition in &mut transition.conditions {
                    rename(&mut condition.param);
                }
            }
        }
    }

    /// Removes a parameter with the conditions that ask for it.
    pub fn remove_param(&mut self, index: usize) {
        if index >= self.params.len() {
            return;
        }
        let name = self.params.remove(index).name;
        for layer in &mut self.layers {
            drop_param(&mut layer.states, &mut layer.transitions, &name);
        }
    }

    /// Whether the animator can be played, with what is wrong when it can not.
    pub fn check(&self) -> Result<(), String> {
        for layer in &self.layers {
            check_level(layer.level(), 0)
                .map_err(|error| format!("layer {}: {error}", layer.name))?;
        }
        Ok(())
    }
}

/// How many machines may sit inside each other.
pub const DEEPEST_MACHINE: usize = 8;

fn drop_param(states: &mut [StateDef], transitions: &mut [TransitionDef], name: &str) {
    for state in states {
        if state.speed_param.as_deref() == Some(name) {
            state.speed_param = None;
        }
        if let MotionDef::Machine(machine) = &mut state.motion {
            drop_param(&mut machine.states, &mut machine.transitions, name);
        }
    }
    for transition in transitions {
        transition
            .conditions
            .retain(|condition| condition.param != name);
    }
}

fn check_level(level: LevelDef, depth: usize) -> Result<(), String> {
    if depth > DEEPEST_MACHINE {
        return Err(format!(
            "more than {DEEPEST_MACHINE} machines inside each other"
        ));
    }
    for state in level.states {
        match &state.motion {
            MotionDef::Machine(machine) => check_level(machine.level(), depth + 1)?,
            motion if motion.blends_machine() => {
                return Err(format!(
                    "state {} blends a machine, a machine has to be a state of its own",
                    state.name
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamDef {
    pub name: String,
    pub kind: ParamKind,
}

/// The kind of a parameter with the value it starts with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ParamKind {
    Float(f32),
    Int(i32),
    Bool(bool),
    /// Set once, taken back by the transition that uses it.
    Trigger,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerDef {
    pub name: String,
    /// How much of the layer is laid over the ones before it.
    #[serde(default = "one")]
    pub weight: f32,
    /// Adds its motion to the layers before it instead of replacing theirs.
    #[serde(default)]
    pub additive: bool,
    /// Bones the layer moves, each with every bone below it. Empty for all.
    #[serde(default)]
    pub mask: Vec<String>,
    /// State the layer starts in.
    #[serde(default)]
    pub default_state: u32,
    #[serde(default)]
    pub states: Vec<StateDef>,
    /// Checked in this order, the first that holds is taken.
    #[serde(default)]
    pub transitions: Vec<TransitionDef>,
}

impl LayerDef {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            weight: 1.0,
            additive: false,
            mask: Vec::new(),
            default_state: 0,
            states: Vec::new(),
            transitions: Vec::new(),
        }
    }

    pub fn level(&self) -> LevelDef<'_> {
        LevelDef {
            default_state: self.default_state,
            states: &self.states,
            transitions: &self.transitions,
            exits: &[],
        }
    }

    pub fn level_mut(&mut self) -> LevelDefMut<'_> {
        LevelDefMut {
            default_state: &mut self.default_state,
            states: &mut self.states,
            transitions: &mut self.transitions,
            exits: None,
        }
    }

    pub fn state(&self, name: &str) -> Option<usize> {
        self.level().state(name)
    }

    /// Removes a state with every transition from and to it.
    pub fn remove_state(&mut self, state: u32) {
        self.level_mut().remove_state(state);
    }

    /// A name no state of the layer has yet.
    pub fn free_name(&self, wanted: &str) -> String {
        self.level().free_name(wanted)
    }
}

/// States with transitions of their own inside one state.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SubMachineDef {
    /// State the machine starts in whenever it is entered.
    #[serde(default)]
    pub default_state: u32,
    #[serde(default)]
    pub states: Vec<StateDef>,
    #[serde(default)]
    pub transitions: Vec<TransitionDef>,
    /// States the machine can be left from, empty for all of them.
    #[serde(default)]
    pub exits: Vec<u32>,
}

impl SubMachineDef {
    pub fn level(&self) -> LevelDef<'_> {
        LevelDef {
            default_state: self.default_state,
            states: &self.states,
            transitions: &self.transitions,
            exits: &self.exits,
        }
    }

    pub fn level_mut(&mut self) -> LevelDefMut<'_> {
        LevelDefMut {
            default_state: &mut self.default_state,
            states: &mut self.states,
            transitions: &mut self.transitions,
            exits: Some(&mut self.exits),
        }
    }
}

/// The states and transitions of a layer or of a machine inside a state.
#[derive(Debug, Clone, Copy)]
pub struct LevelDef<'a> {
    pub default_state: u32,
    pub states: &'a [StateDef],
    pub transitions: &'a [TransitionDef],
    pub exits: &'a [u32],
}

/// What [`LevelDef::find`] says about a name.
#[derive(Debug, Clone, PartialEq)]
pub enum FoundState {
    /// Index of the state on every level down to it.
    At(Vec<usize>),
    Unknown,
    /// Several states end in the name, here are their full names.
    Unclear(Vec<String>),
}

impl<'a> LevelDef<'a> {
    pub fn state(&self, name: &str) -> Option<usize> {
        self.states.iter().position(|state| state.name == name)
    }

    /// A name no state of the level has yet.
    pub fn free_name(&self, wanted: &str) -> String {
        let mut name = wanted.to_owned();
        let mut count = 1;
        while self.state(&name).is_some() {
            count += 1;
            name = format!("{wanted} {count}");
        }
        name
    }

    /// The state the level starts in, none without states.
    pub fn first(&self) -> Option<usize> {
        let last = self.states.len().checked_sub(1)?;
        Some((self.default_state as usize).min(last))
    }

    /// Whether the machine can be left while it is in the state.
    pub fn leaves(&self, state: usize) -> bool {
        self.exits.is_empty() || self.exits.contains(&(state as u32))
    }

    /// The machine inside a state.
    pub fn inner(&self, state: usize) -> Option<LevelDef<'a>> {
        match &self.states.get(state)?.motion {
            MotionDef::Machine(machine) => Some(machine.level()),
            _ => None,
        }
    }

    /// The level a path of machine states leads into.
    pub fn at(self, path: &[usize]) -> Option<LevelDef<'a>> {
        path.iter()
            .try_fold(self, |level, state| level.inner(*state))
    }

    /// The state at the end of a path.
    pub fn state_at(self, path: &[usize]) -> Option<&'a StateDef> {
        let (last, above) = path.split_last()?;
        self.at(above)?.states.get(*last)
    }

    /// The names along a path, as in `combat/attack`.
    pub fn name_of(self, path: &[usize]) -> Option<String> {
        let mut level = Some(self);
        let mut name = String::new();
        for state in path {
            let at = level?;
            if !name.is_empty() {
                name.push('/');
            }
            name.push_str(&at.states.get(*state)?.name);
            level = at.inner(*state);
        }
        Some(name)
    }

    /// Calls `visit` for every state of the level and of the machines in it.
    pub fn visit(self, path: &mut Vec<usize>, visit: &mut dyn FnMut(&[usize], &'a StateDef)) {
        for (index, state) in self.states.iter().enumerate() {
            path.push(index);
            visit(path, state);
            if let Some(inner) = self.inner(index) {
                inner.visit(path, visit);
            }
            path.pop();
        }
    }

    /// Looks a state up by its full name, or by the end of it when only one state ends so.
    pub fn find(self, name: &str) -> FoundState {
        let mut exact = None;
        let mut ending = Vec::new();
        let tail = format!("/{name}");
        self.visit(&mut Vec::new(), &mut |path, _| {
            let Some(full) = self.name_of(path) else {
                return;
            };
            if full == name {
                exact.get_or_insert_with(|| path.to_vec());
            } else if full.ends_with(&tail) {
                ending.push((path.to_vec(), full));
            }
        });
        match (exact, ending.len()) {
            (Some(path), _) => FoundState::At(path),
            (None, 0) => FoundState::Unknown,
            (None, 1) => FoundState::At(ending.remove(0).0),
            (None, _) => FoundState::Unclear(ending.into_iter().map(|found| found.1).collect()),
        }
    }
}

/// A level to change, see [`LevelDef`].
#[derive(Debug)]
pub struct LevelDefMut<'a> {
    pub default_state: &'a mut u32,
    pub states: &'a mut Vec<StateDef>,
    pub transitions: &'a mut Vec<TransitionDef>,
    /// None for a layer, it has no way out.
    pub exits: Option<&'a mut Vec<u32>>,
}

impl<'a> LevelDefMut<'a> {
    pub fn get(&self) -> LevelDef<'_> {
        LevelDef {
            default_state: *self.default_state,
            states: self.states,
            transitions: self.transitions,
            exits: self.exits.as_deref().map_or(&[], Vec::as_slice),
        }
    }

    /// The level a path of machine states leads into.
    pub fn at(self, path: &[usize]) -> Option<LevelDefMut<'a>> {
        let mut level = self;
        for state in path {
            level = match &mut level.states.get_mut(*state)?.motion {
                MotionDef::Machine(machine) => machine.level_mut(),
                _ => return None,
            };
        }
        Some(level)
    }

    /// Removes a state with every transition from and to it.
    pub fn remove_state(&mut self, state: u32) {
        if state as usize >= self.states.len() {
            return;
        }
        self.states.remove(state as usize);
        self.transitions.retain(|transition| {
            transition.to != state && transition.from != TransitionFrom::State(state)
        });
        let shift = |index: &mut u32| {
            if *index > state {
                *index -= 1;
            }
        };
        for transition in self.transitions.iter_mut() {
            shift(&mut transition.to);
            if let TransitionFrom::State(from) = &mut transition.from {
                shift(from);
            }
        }
        if let Some(exits) = &mut self.exits {
            exits.retain(|exit| *exit != state);
            exits.iter_mut().for_each(shift);
        }
        if *self.default_state == state {
            *self.default_state = 0;
        } else {
            shift(self.default_state);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateDef {
    pub name: String,
    pub motion: MotionDef,
    #[serde(default = "one")]
    pub speed: f32,
    /// Float parameter the speed is multiplied by.
    #[serde(default)]
    pub speed_param: Option<String>,
    /// Where the state sits in the graph of the editor.
    #[serde(default)]
    pub position: Vec2,
}

impl StateDef {
    pub fn new(name: &str, motion: MotionDef) -> Self {
        Self {
            name: name.to_owned(),
            motion,
            speed: 1.0,
            speed_param: None,
            position: Vec2::ZERO,
        }
    }
}

/// What a state plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MotionDef {
    /// Index into the clips of the animator.
    Clip(u32),
    /// Blends the two motions a float parameter lies between.
    Blend1d {
        param: String,
        children: Vec<(f32, MotionDef)>,
    },
    /// Blends the motions around the point two float parameters make.
    Blend2d {
        x: String,
        y: String,
        children: Vec<(Vec2, MotionDef)>,
    },
    /// States of its own. Only as the motion of a state, not inside a blend.
    Machine(Box<SubMachineDef>),
}

impl MotionDef {
    /// Calls `visit` for every parameter name in the motion.
    pub fn visit_params(&mut self, visit: &mut dyn FnMut(&mut String)) {
        match self {
            MotionDef::Clip(_) => {}
            MotionDef::Blend1d { param, children } => {
                visit(param);
                children
                    .iter_mut()
                    .for_each(|child| child.1.visit_params(visit));
            }
            MotionDef::Blend2d { x, y, children } => {
                visit(x);
                visit(y);
                children
                    .iter_mut()
                    .for_each(|child| child.1.visit_params(visit));
            }
            MotionDef::Machine(machine) => {
                for state in &mut machine.states {
                    state.speed_param.iter_mut().for_each(&mut *visit);
                    state.motion.visit_params(visit);
                }
                for transition in &mut machine.transitions {
                    for condition in &mut transition.conditions {
                        visit(&mut condition.param);
                    }
                }
            }
        }
    }

    /// Whether a blend of the motion has a machine among its children.
    fn blends_machine(&self) -> bool {
        let inside =
            |child: &MotionDef| matches!(child, MotionDef::Machine(_)) || child.blends_machine();
        match self {
            MotionDef::Clip(_) | MotionDef::Machine(_) => false,
            MotionDef::Blend1d { children, .. } => children.iter().any(|child| inside(&child.1)),
            MotionDef::Blend2d { children, .. } => children.iter().any(|child| inside(&child.1)),
        }
    }

    /// Calls `visit` for every clip index in the motion.
    pub fn visit_clips(&mut self, visit: &mut dyn FnMut(&mut u32)) {
        match self {
            MotionDef::Clip(clip) => visit(clip),
            MotionDef::Blend1d { children, .. } => {
                children
                    .iter_mut()
                    .for_each(|child| child.1.visit_clips(visit));
            }
            MotionDef::Blend2d { children, .. } => {
                children
                    .iter_mut()
                    .for_each(|child| child.1.visit_clips(visit));
            }
            MotionDef::Machine(machine) => {
                machine
                    .states
                    .iter_mut()
                    .for_each(|state| state.motion.visit_clips(visit));
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionDef {
    pub from: TransitionFrom,
    /// Index of the state it leads to.
    pub to: u32,
    /// All of them have to hold.
    #[serde(default)]
    pub conditions: Vec<ConditionDef>,
    /// Seconds the two states are blended.
    #[serde(default = "default_fade")]
    pub duration: f32,
    /// Part of the state that has to be played first, 1 is its end.
    #[serde(default)]
    pub exit_time: Option<f32>,
    /// Part of the target state it starts at.
    #[serde(default)]
    pub offset: f32,
    /// Other transitions may take over while this one blends.
    #[serde(default = "default_interruptible")]
    pub interruptible: bool,
    /// States to start at inside the machine it leads to, the innermost last. None is
    /// where the machine starts by itself.
    #[serde(default)]
    pub into: Vec<u32>,
}

impl TransitionDef {
    pub fn new(from: TransitionFrom, to: u32) -> Self {
        Self {
            from,
            to,
            conditions: Vec::new(),
            duration: default_fade(),
            exit_time: None,
            offset: 0.0,
            interruptible: true,
            into: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionFrom {
    State(u32),
    /// Every state but the one it leads to.
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConditionDef {
    pub param: String,
    pub test: ConditionTest,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ConditionTest {
    /// A float or int above the value.
    Greater(f32),
    /// A float or int below the value.
    Less(f32),
    Equals(i32),
    NotEquals(i32),
    Is(bool),
    /// The trigger was set.
    Trigger,
}

/// Puts an animator on the model of the same entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimatorRefDef {
    pub asset: AssetRef,
}

fn one() -> f32 {
    1.0
}

fn default_fade() -> f32 {
    0.15
}

fn default_interruptible() -> bool {
    true
}

impl Document for AnimatorDef {
    const KIND: DocumentKind = DocumentKind::Animator;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> AnimatorDef {
        let clip = |name: &str| NamedRef {
            name: name.to_owned(),
            path: AssetRef::new(format!("assets/anims/{name}.anim.ron")),
        };
        let mut animator = AnimatorDef::of_clips(vec![clip("idle"), clip("walk"), clip("run")]);
        animator.params = vec![
            ParamDef {
                name: "speed".into(),
                kind: ParamKind::Float(0.0),
            },
            ParamDef {
                name: "jump".into(),
                kind: ParamKind::Trigger,
            },
        ];
        let layer = &mut animator.layers[0];
        layer.states.push(StateDef::new(
            "move",
            MotionDef::Blend1d {
                param: "speed".into(),
                children: vec![(1.0, MotionDef::Clip(1)), (4.0, MotionDef::Clip(2))],
            },
        ));
        layer.transitions.push(TransitionDef {
            conditions: vec![ConditionDef {
                param: "speed".into(),
                test: ConditionTest::Greater(0.1),
            }],
            exit_time: Some(0.9),
            ..TransitionDef::new(TransitionFrom::State(0), 3)
        });
        layer
            .transitions
            .push(TransitionDef::new(TransitionFrom::Any, 0));
        animator
    }

    #[test]
    fn removing_a_state_takes_its_transitions_and_keeps_the_others_pointing_right() {
        let mut animator = sample();
        let layer = &mut animator.layers[0];
        layer.default_state = 3;
        layer.remove_state(1);
        assert_eq!(layer.states.len(), 3);
        assert_eq!(layer.default_state, 2);
        assert_eq!(layer.transitions[0].to, 2);
        layer.remove_state(2);
        assert_eq!(layer.transitions.len(), 1);
        assert_eq!(layer.default_state, 0);
    }

    #[test]
    fn a_clip_can_only_go_when_no_state_plays_it() {
        let mut animator = sample();
        assert!(!animator.remove_clip(1));
        animator.layers[0].remove_state(1);
        animator.layers[0].remove_state(0);
        assert!(animator.remove_clip(0));
        assert_eq!(animator.clips.len(), 2);
        // the blend still plays walk and run
        let mut played = Vec::new();
        animator.layers[0].states[1]
            .motion
            .visit_clips(&mut |clip| played.push(*clip));
        assert_eq!(played, [0, 1]);
        assert_eq!(animator.layers[0].states[0].motion, MotionDef::Clip(1));
    }

    #[test]
    fn a_renamed_parameter_is_renamed_where_it_is_used() {
        let mut animator = sample();
        animator.rename_param(0, "pace");
        let layer = &animator.layers[0];
        assert_eq!(layer.transitions[0].conditions[0].param, "pace");
        assert!(
            matches!(&layer.states[3].motion, MotionDef::Blend1d { param, .. } if param == "pace")
        );
        animator.remove_param(0);
        assert!(animator.layers[0].transitions[0].conditions.is_empty());
    }

    #[test]
    fn animators_survive_both_round_trips() {
        let animator = sample();
        let text = animator.to_ron().unwrap();
        assert_eq!(AnimatorDef::from_ron(&text).unwrap(), animator);
        let bytes = animator.to_bytes().unwrap();
        assert_eq!(AnimatorDef::from_bytes(&bytes).unwrap(), animator);
    }

    #[test]
    fn clips_alone_make_one_state_each() {
        let animator = sample();
        let layer = &animator.layers[0];
        assert_eq!(layer.state("walk"), Some(1));
        assert_eq!(layer.states[1].motion, MotionDef::Clip(1));
        assert_eq!(layer.states[1].speed, 1.0);
        assert_eq!(animator.param("jump"), Some(1));
    }

    #[test]
    fn a_motion_names_every_clip_it_blends() {
        let mut animator = sample();
        let mut clips = Vec::new();
        animator.layers[0].states[3]
            .motion
            .visit_clips(&mut |clip| clips.push(*clip));
        assert_eq!(clips, [1, 2]);
    }

    /// The sample with walk and run moved into a machine "combat" beside a state "guard".
    fn nested() -> AnimatorDef {
        let mut animator = sample();
        let machine = SubMachineDef {
            default_state: 1,
            states: vec![
                StateDef {
                    speed_param: Some("speed".into()),
                    ..StateDef::new("attack", MotionDef::Clip(1))
                },
                StateDef::new("guard", MotionDef::Clip(2)),
            ],
            transitions: vec![TransitionDef {
                conditions: vec![ConditionDef {
                    param: "jump".into(),
                    test: ConditionTest::Trigger,
                }],
                ..TransitionDef::new(TransitionFrom::State(1), 0)
            }],
            exits: vec![1],
        };
        let layer = &mut animator.layers[0];
        layer.states.push(StateDef::new(
            "combat",
            MotionDef::Machine(Box::new(machine)),
        ));
        layer
            .states
            .push(StateDef::new("guard", MotionDef::Clip(0)));
        animator
    }

    #[test]
    fn a_machine_inside_a_state_survives_both_round_trips() {
        let animator = nested();
        assert_eq!(animator.check(), Ok(()));
        let text = animator.to_ron().unwrap();
        assert_eq!(AnimatorDef::from_ron(&text).unwrap(), animator);
        let bytes = animator.to_bytes().unwrap();
        assert_eq!(AnimatorDef::from_bytes(&bytes).unwrap(), animator);
        // what was written before machines came still reads
        let bytes = sample().to_bytes().unwrap();
        assert_eq!(AnimatorDef::from_bytes(&bytes).unwrap(), sample());
    }

    #[test]
    fn states_are_found_by_their_path_or_by_the_end_of_it() {
        let animator = nested();
        let level = animator.layers[0].level();
        assert_eq!(level.find("combat/attack"), FoundState::At(vec![4, 0]));
        assert_eq!(level.find("attack"), FoundState::At(vec![4, 0]));
        assert_eq!(level.find("combat"), FoundState::At(vec![4]));
        // the one at the top is meant, the one inside has to be named in full
        assert_eq!(level.find("guard"), FoundState::At(vec![5]));
        assert_eq!(level.find("combat/guard"), FoundState::At(vec![4, 1]));
        assert_eq!(level.find("flee"), FoundState::Unknown);
        assert_eq!(level.name_of(&[4, 1]).as_deref(), Some("combat/guard"));
        assert_eq!(level.name_of(&[0, 1]), None);
        assert_eq!(level.state_at(&[4, 0]).unwrap().name, "attack");
        assert!(level.at(&[4]).unwrap().leaves(1));
        assert!(!level.at(&[4]).unwrap().leaves(0));
        assert!(level.leaves(0));
    }

    #[test]
    fn a_name_that_ends_several_states_is_unclear() {
        let mut animator = nested();
        let combat = animator.layers[0].states[4].clone();
        animator.layers[0].states[5] = StateDef {
            name: "patrol".into(),
            ..combat
        };
        let found = animator.layers[0].level().find("guard");
        assert_eq!(
            found,
            FoundState::Unclear(vec!["combat/guard".into(), "patrol/guard".into()])
        );
    }

    #[test]
    fn parameters_and_clips_are_followed_into_machines() {
        let mut animator = nested();
        assert!(animator.uses_clip(2));
        animator.rename_param(0, "pace");
        animator.rename_param(1, "leap");
        let MotionDef::Machine(machine) = &animator.layers[0].states[4].motion else {
            panic!("combat is a machine");
        };
        assert_eq!(machine.states[0].speed_param.as_deref(), Some("pace"));
        assert_eq!(machine.transitions[0].conditions[0].param, "leap");
        animator.remove_param(1);
        animator.remove_param(0);
        let MotionDef::Machine(machine) = &animator.layers[0].states[4].motion else {
            panic!("combat is a machine");
        };
        assert_eq!(machine.states[0].speed_param, None);
        assert!(machine.transitions[0].conditions.is_empty());
    }

    #[test]
    fn removing_a_state_of_a_machine_keeps_its_exits_pointing_right() {
        let mut animator = nested();
        let mut level = animator.layers[0].level_mut().at(&[4]).unwrap();
        level.remove_state(0);
        assert_eq!(level.get().exits, [0]);
        assert_eq!(*level.default_state, 0);
        assert!(level.transitions.is_empty());
        level.remove_state(0);
        assert!(level.get().exits.is_empty());
        assert!(animator.layers[0].level_mut().at(&[0]).is_none());
    }

    #[test]
    fn a_machine_can_not_be_blended_or_nested_without_end() {
        let mut animator = nested();
        let machine = animator.layers[0].states[4].motion.clone();
        animator.layers[0].states[3].motion = MotionDef::Blend1d {
            param: "speed".into(),
            children: vec![(0.0, MotionDef::Clip(0)), (1.0, machine)],
        };
        assert!(animator.check().unwrap_err().contains("blends a machine"));

        let mut animator = sample();
        let mut motion = MotionDef::Clip(0);
        for _ in 0..=DEEPEST_MACHINE {
            motion = MotionDef::Machine(Box::new(SubMachineDef {
                states: vec![StateDef::new("in", motion)],
                ..Default::default()
            }));
        }
        animator.layers[0].states[0].motion = motion;
        assert!(animator.check().unwrap_err().contains("inside each other"));
    }

    #[test]
    fn a_hand_written_animator_needs_little() {
        let animator = AnimatorDef::from_ron(
            r#"(version: 4, data: (
                clips: [(name: "idle", path: "assets/anims/idle.anim.ron")],
                layers: [(name: "base", states: [(name: "idle", motion: Clip(0))])],
            ))"#,
        )
        .unwrap();
        assert_eq!(animator.layers[0].weight, 1.0);
        assert_eq!(animator.layers[0].states[0].speed, 1.0);
    }
}
