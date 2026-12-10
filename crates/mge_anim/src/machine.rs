//! Runs the states of an animator: which clips play, where they are and how much each counts.

use mge_format::{
    AnimatorDef, ConditionDef, ConditionTest, LevelDef, MotionDef, ParamKind, StateDef,
    TransitionDef, TransitionFrom,
};

use crate::{Span, motion_clips};

/// Sources of a blend that count less than this are dropped.
const LEAST: f32 = 1e-3;
/// How many states a blend keeps when it is taken over again and again.
const SOURCES: usize = 4;

/// What the machine has to know about a clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipInfo {
    pub duration: f32,
    pub looping: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    Trigger(bool),
}

/// A state that is played.
#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    pub state: usize,
    /// How often the state was played through, 1.5 is the middle of the second time.
    ///
    /// A state that is a machine has the phase of the state it is in.
    pub phase: f32,
    /// A state that does not loop reached its end.
    pub finished: bool,
    /// What a state that is a machine plays inside.
    pub inner: Option<Box<Level>>,
}

impl Playing {
    fn new(def: LevelDef, state: usize, offset: f32) -> Self {
        Self {
            state,
            phase: offset,
            finished: false,
            inner: def
                .inner(state)
                .map(|inner| Box::new(Level::new(inner, offset))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Fade {
    elapsed: f32,
    duration: f32,
    /// Nothing takes over until it is done.
    locked: bool,
}

/// What a layer, or a machine inside a state, plays.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Level {
    pub current: Option<Playing>,
    /// States the level blends away from, they keep playing. Their weights add up to one.
    sources: Vec<(Playing, f32)>,
    fade: Option<Fade>,
}

impl Level {
    /// In its first state.
    fn new(def: LevelDef, offset: f32) -> Self {
        Self {
            current: def.first().map(|state| Playing::new(def, state, offset)),
            sources: Vec::new(),
            fade: None,
        }
    }

    /// How much of the current state shows.
    fn amount(&self) -> f32 {
        let Some(fade) = self.fade else {
            return 1.0;
        };
        let part = (fade.elapsed / fade.duration).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }

    /// Everything that plays, with how much it counts in the level.
    fn playing(&self) -> impl Iterator<Item = (&Playing, f32)> + '_ {
        let amount = self.amount();
        self.sources
            .iter()
            .map(move |(playing, weight)| (playing, weight * (1.0 - amount)))
            .chain(self.current.iter().map(move |current| (current, amount)))
    }

    /// The innermost state the level is in.
    pub fn leaf(&self) -> Option<&Playing> {
        let current = self.current.as_ref()?;
        let inner = current.inner.as_deref().and_then(Level::leaf);
        Some(inner.unwrap_or(current))
    }

    /// Adds the state the level is in on every level down to the innermost one.
    pub fn path(&self, out: &mut Vec<usize>) {
        let mut level = Some(self);
        while let Some(current) = level.and_then(|level| level.current.as_ref()) {
            out.push(current.state);
            level = current.inner.as_deref();
        }
    }

    fn enter(&mut self, def: LevelDef, state: usize, duration: f32, offset: f32, locked: bool) {
        let amount = self.amount();
        if let Some(current) = self.current.take() {
            for source in &mut self.sources {
                source.1 *= 1.0 - amount;
            }
            self.sources.push((current, amount));
        }
        self.sources.retain(|source| source.1 > LEAST);
        self.sources.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.sources.truncate(SOURCES);
        let sum: f32 = self.sources.iter().map(|source| source.1).sum();
        self.sources.iter_mut().for_each(|source| source.1 /= sum);
        self.fade = (duration > 0.0 && !self.sources.is_empty()).then_some(Fade {
            elapsed: 0.0,
            duration,
            locked,
        });
        if self.fade.is_none() {
            self.sources.clear();
        }
        self.current = Some(Playing::new(def, state, offset));
    }

    fn go(&mut self, def: LevelDef, path: &[usize], duration: f32, offset: f32) {
        let Some((first, rest)) = path.split_first() else {
            return;
        };
        if *first >= def.states.len() {
            return;
        }
        fn inside<'a, 'b>(
            def: LevelDef<'a>,
            level: &'b mut Level,
            state: usize,
        ) -> Option<(LevelDef<'a>, &'b mut Level)> {
            let current = level.current.as_mut()?;
            Some((def.inner(state)?, current.inner.as_deref_mut()?))
        }
        // further into the machine it is in: only what is inside changes
        let there = self
            .current
            .as_ref()
            .is_some_and(|current| current.state == *first);
        if there
            && !rest.is_empty()
            && let Some((inner_def, inner)) = inside(def, self, *first)
        {
            inner.go(inner_def, rest, duration, offset);
            return;
        }
        self.enter(def, *first, duration, offset, false);
        if !rest.is_empty()
            && let Some((inner_def, inner)) = inside(def, self, *first)
        {
            inner.go(inner_def, rest, 0.0, offset);
        }
    }

    /// A level for a changed animator that is where `old` was, as far as names still fit.
    fn renewed(def: LevelDef, old_def: LevelDef, old: &Level) -> Self {
        let mut level = Self::new(def, 0.0);
        let kept = old
            .current
            .as_ref()
            .and_then(|current| Some((current, old_def.states.get(current.state)?)))
            .and_then(|(current, state)| Some((current, def.state(&state.name)?)));
        if let Some((current, state)) = kept {
            let before = old_def.inner(current.state).zip(current.inner.as_deref());
            let inner = def.inner(state).map(|inner| {
                Box::new(match before {
                    Some((old_def, old)) => Self::renewed(inner, old_def, old),
                    None => Self::new(inner, 0.0),
                })
            });
            level.current = Some(Playing {
                state,
                phase: current.phase,
                finished: current.finished,
                inner,
            });
        }
        level
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerState {
    pub weight: f32,
    pub level: Level,
}

/// A clip that ran in a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ran {
    pub layer: usize,
    /// The state that plays the clip, innermost when it sits in machines.
    pub state: usize,
    /// Where [`Step::path`] finds the state on every level.
    path: (u32, u32),
    pub clip: u32,
    pub span: Span,
    /// How much the clip counts in its layer.
    pub weight: f32,
}

/// A clip to sample for the pose of a layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub clip: u32,
    pub time: f32,
    pub weight: f32,
}

/// What happened while the machine advanced.
///
/// A state is named by its index on every level, from the layer down into its machines.
#[derive(Debug, Default)]
pub struct Step {
    pub ran: Vec<Ran>,
    /// Layer and state of every state that was entered.
    pub entered: Vec<(usize, Vec<usize>)>,
    /// Layer and state of every state that reached its end.
    pub finished: Vec<(usize, Vec<usize>)>,
    paths: Vec<usize>,
}

impl Step {
    pub fn clear(&mut self) {
        self.ran.clear();
        self.entered.clear();
        self.finished.clear();
        self.paths.clear();
    }

    /// The state that played a clip, on every level.
    pub fn path(&self, ran: &Ran) -> &[usize] {
        let (start, len) = (ran.path.0 as usize, ran.path.1 as usize);
        self.paths.get(start..start + len).unwrap_or(&[])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    /// One value per parameter of the animator.
    pub params: Vec<ParamValue>,
    pub layers: Vec<LayerState>,
}

fn start(kind: ParamKind) -> ParamValue {
    match kind {
        ParamKind::Float(value) => ParamValue::Float(value),
        ParamKind::Int(value) => ParamValue::Int(value),
        ParamKind::Bool(value) => ParamValue::Bool(value),
        ParamKind::Trigger => ParamValue::Trigger(false),
    }
}

fn clip_time(info: ClipInfo, phase: f32, loops: bool) -> f32 {
    if loops {
        phase.rem_euclid(1.0) * info.duration
    } else {
        phase.clamp(0.0, 1.0) * info.duration
    }
}

/// Whether a state got past the part a transition waits for.
fn exit_passed(exit: f32, from: f32, to: f32, loops: bool) -> bool {
    let (low, high) = if from <= to { (from, to) } else { (to, from) };
    if !loops || exit > 1.0 {
        return high >= exit;
    }
    // once in every loop
    (high - exit).floor() > (low - exit).floor() || (low <= exit && exit < high)
}

/// A float or int parameter as a number, zero for everything else.
fn float(params: &[ParamValue], def: &AnimatorDef, name: &str) -> f32 {
    match def.param(name).and_then(|index| params.get(index)) {
        Some(ParamValue::Float(value)) => *value,
        Some(ParamValue::Int(value)) => *value as f32,
        _ => 0.0,
    }
}

/// The clips of a state with how much each counts, adding up to one.
fn clips(
    params: &[ParamValue],
    def: &AnimatorDef,
    state: &StateDef,
    known: usize,
) -> Vec<(u32, f32)> {
    let mut clips = Vec::new();
    motion_clips(
        &state.motion,
        &|name| float(params, def, name),
        1.0,
        &mut clips,
    );
    clips.retain(|clip| (clip.0 as usize) < known);
    let sum: f32 = clips.iter().map(|clip| clip.1).sum();
    if sum > 1e-6 {
        clips.iter_mut().for_each(|clip| clip.1 /= sum);
    }
    clips
}

/// Length of a state and whether it loops, both taken from what it blends.
fn timing(infos: &[ClipInfo], clips: &[(u32, f32)]) -> (f32, bool) {
    let duration = clips
        .iter()
        .map(|(clip, weight)| infos[*clip as usize].duration * weight)
        .sum();
    let loops = clips
        .iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .is_some_and(|(clip, _)| infos[*clip as usize].looping);
    (duration, loops)
}

fn holds(params: &[ParamValue], def: &AnimatorDef, condition: &ConditionDef) -> bool {
    let Some(value) = def.param(&condition.param).and_then(|at| params.get(at)) else {
        return false;
    };
    match (condition.test, *value) {
        (ConditionTest::Greater(than), ParamValue::Float(value)) => value > than,
        (ConditionTest::Greater(than), ParamValue::Int(value)) => value as f32 > than,
        (ConditionTest::Less(than), ParamValue::Float(value)) => value < than,
        (ConditionTest::Less(than), ParamValue::Int(value)) => (value as f32) < than,
        (ConditionTest::Equals(to), ParamValue::Int(value)) => value == to,
        (ConditionTest::NotEquals(to), ParamValue::Int(value)) => value != to,
        (ConditionTest::Is(wanted), ParamValue::Bool(value)) => value == wanted,
        (ConditionTest::Trigger, ParamValue::Trigger(set)) => set,
        _ => false,
    }
}

fn open(
    params: &[ParamValue],
    def: &AnimatorDef,
    transition: &TransitionDef,
    state: usize,
    ran: (f32, f32, bool),
) -> bool {
    let from = match transition.from {
        TransitionFrom::State(from) => from as usize == state,
        TransitionFrom::Any => transition.to as usize != state,
    };
    // one that asks for nothing would be taken at once, every frame
    let asks = !transition.conditions.is_empty() || transition.exit_time.is_some();
    from && asks
        && transition
            .exit_time
            .is_none_or(|exit| exit_passed(exit, ran.0, ran.1, ran.2))
        && transition
            .conditions
            .iter()
            .all(|condition| holds(params, def, condition))
}

/// The innermost state a level is in, with what it is.
fn leaf_state<'a, 'b>(def: LevelDef<'a>, level: &'b Level) -> Option<(&'a StateDef, &'b Playing)> {
    let current = level.current.as_ref()?;
    let state = def.states.get(current.state)?;
    let inner = def
        .inner(current.state)
        .zip(current.inner.as_deref())
        .and_then(|(def, level)| leaf_state(def, level));
    Some(inner.unwrap_or((state, current)))
}

/// What stays the same while the levels of a layer advance.
struct Run<'a> {
    def: &'a AnimatorDef,
    infos: &'a [ClipInfo],
    layer: usize,
    step: &'a mut Step,
    /// The states above the level at hand.
    path: Vec<usize>,
}

impl Run<'_> {
    /// Moves a level on and takes the transition that opens, when it is `live`.
    ///
    /// Gives back the state it was in and how far the innermost state of that one ran.
    fn advance(
        &mut self,
        params: &mut [ParamValue],
        def: LevelDef,
        level: &mut Level,
        seconds: f32,
        weight: f32,
        live: bool,
    ) -> Option<(usize, (f32, f32, bool))> {
        if let Some(fade) = &mut level.fade {
            fade.elapsed += seconds.abs();
            if fade.elapsed >= fade.duration {
                level.fade = None;
                level.sources.clear();
            }
        }

        let amount = level.amount();
        let count = level.sources.len();
        let mut current_ran = None;
        // the sources first, the current state last
        for at in 0..=count {
            let (playing, part) = match level.sources.get_mut(at) {
                Some((playing, part)) => (playing, *part * (1.0 - amount)),
                None => match level.current.as_mut() {
                    Some(current) => (current, amount),
                    None => continue,
                },
            };
            let current = at == count;
            let Some(state) = def.states.get(playing.state) else {
                continue;
            };
            let speed = state.speed
                * state
                    .speed_param
                    .as_deref()
                    .map_or(1.0, |param| float(params, self.def, param));
            self.path.push(playing.state);
            let ran = match (&state.motion, playing.inner.as_deref_mut()) {
                (MotionDef::Machine(machine), Some(inner)) => {
                    let ran = self.advance(
                        params,
                        machine.level(),
                        inner,
                        seconds * speed,
                        weight * part,
                        live && current,
                    );
                    if let Some(leaf) = inner.current.as_ref() {
                        playing.phase = leaf.phase;
                        playing.finished = leaf.finished;
                    }
                    ran.map_or((0.0, 0.0, false), |ran| ran.1)
                }
                (MotionDef::Machine(_), None) => (0.0, 0.0, false),
                _ => self.play(params, state, playing, seconds * speed, weight * part, {
                    live && current
                }),
            };
            self.path.pop();
            if current {
                current_ran = Some((playing.state, ran));
            }
        }

        let (state, ran) = current_ran?;
        if !live || level.fade.is_some_and(|fade| fade.locked) {
            return Some((state, ran));
        }
        // a machine is only left from the states that lead out of it
        let inside = level
            .current
            .as_ref()
            .and_then(|current| current.inner.as_deref()?.current.as_ref());
        let leaves = match (def.inner(state), inside) {
            (Some(inner), Some(inside)) => inner.leaves(inside.state),
            _ => true,
        };
        let taken = def
            .transitions
            .iter()
            .filter(|_| leaves)
            .find(|transition| open(params, self.def, transition, state, ran))
            .filter(|transition| (transition.to as usize) < def.states.len());
        if let Some(transition) = taken {
            for condition in &transition.conditions {
                if matches!(condition.test, ConditionTest::Trigger)
                    && let Some(at) = self.def.param(&condition.param)
                    && let Some(ParamValue::Trigger(set)) = params.get_mut(at)
                {
                    *set = false;
                }
            }
            level.enter(
                def,
                transition.to as usize,
                transition.duration,
                transition.offset,
                !transition.interruptible,
            );
            if !transition.into.is_empty() {
                let mut inside = vec![transition.to as usize];
                inside.extend(transition.into.iter().map(|state| *state as usize));
                level.go(def, &inside, 0.0, transition.offset);
            }
            let mut path = self.path.clone();
            level.path(&mut path);
            self.step.entered.push((self.layer, path));
        }
        Some((state, ran))
    }

    /// Moves a state that plays clips on, gives back how far it ran.
    fn play(
        &mut self,
        params: &[ParamValue],
        state: &StateDef,
        playing: &mut Playing,
        seconds: f32,
        weight: f32,
        current: bool,
    ) -> (f32, f32, bool) {
        let clips = clips(params, self.def, state, self.infos.len());
        let (duration, loops) = timing(self.infos, &clips);
        let from = playing.phase;
        let mut to = if duration > 1e-6 {
            from + seconds / duration
        } else if loops {
            from
        } else {
            1.0
        };
        if !loops {
            to = to.clamp(0.0, 1.0);
        }
        let backwards = to < from;
        let end = if backwards { 0.0 } else { 1.0 };
        let stopped = !loops && to == end && !playing.finished && !clips.is_empty();
        let path = (self.step.paths.len() as u32, self.path.len() as u32);
        self.step.paths.extend_from_slice(&self.path);
        for (clip, part) in &clips {
            let info = self.infos[*clip as usize];
            self.step.ran.push(Ran {
                layer: self.layer,
                state: playing.state,
                path,
                clip: *clip,
                span: Span {
                    from: clip_time(info, from, loops),
                    to: clip_time(info, to, loops),
                    backwards,
                    wrapped: loops && from.floor() != to.floor(),
                    stopped,
                },
                weight: weight * part,
            });
        }
        playing.phase = to;
        playing.finished |= stopped;
        if current && stopped {
            self.step.finished.push((self.layer, self.path.clone()));
        }
        (from, to, loops)
    }
}

fn samples(
    params: &[ParamValue],
    def: &AnimatorDef,
    infos: &[ClipInfo],
    level_def: LevelDef,
    level: &Level,
    weight: f32,
    out: &mut Vec<Sample>,
) {
    for (playing, part) in level.playing() {
        let Some(state) = level_def.states.get(playing.state) else {
            continue;
        };
        match (&state.motion, playing.inner.as_deref()) {
            (MotionDef::Machine(machine), Some(inner)) => {
                samples(
                    params,
                    def,
                    infos,
                    machine.level(),
                    inner,
                    weight * part,
                    out,
                );
            }
            (MotionDef::Machine(_), None) => {}
            _ => {
                let clips = clips(params, def, state, infos.len());
                let (_, loops) = timing(infos, &clips);
                for (clip, share) in clips {
                    out.push(Sample {
                        clip,
                        time: clip_time(infos[clip as usize], playing.phase, loops),
                        weight: weight * part * share,
                    });
                }
            }
        }
    }
}

impl Machine {
    /// Every layer in its first state, every parameter at its start value.
    pub fn new(def: &AnimatorDef) -> Self {
        Self {
            params: def.params.iter().map(|param| start(param.kind)).collect(),
            layers: def
                .layers
                .iter()
                .map(|layer| LayerState {
                    weight: layer.weight,
                    level: Level::new(layer.level(), 0.0),
                })
                .collect(),
        }
    }

    /// A machine for a changed animator that goes on where `old` was, as far as names still fit.
    pub fn renewed(def: &AnimatorDef, old_def: &AnimatorDef, old: &Machine) -> Self {
        let mut machine = Self::new(def);
        for (index, param) in def.params.iter().enumerate() {
            let before = old_def.param(&param.name).and_then(|at| old.params.get(at));
            if let Some(before) = before
                && std::mem::discriminant(before) == std::mem::discriminant(&machine.params[index])
            {
                machine.params[index] = *before;
            }
        }
        for (index, layer) in def.layers.iter().enumerate() {
            let before = old_def
                .layers
                .iter()
                .position(|other| other.name == layer.name)
                .and_then(|at| Some((&old_def.layers[at], old.layers.get(at)?)));
            let Some((old_layer, old_state)) = before else {
                continue;
            };
            machine.layers[index] = LayerState {
                weight: old_state.weight,
                level: Level::renewed(layer.level(), old_layer.level(), &old_state.level),
            };
        }
        machine
    }

    /// A float or int parameter as a number, zero for everything else.
    pub fn float(&self, def: &AnimatorDef, name: &str) -> f32 {
        float(&self.params, def, name)
    }

    /// Sets a parameter. Numbers fit floats and ints alike, everything else has to be of its kind.
    pub fn set(&mut self, index: usize, value: ParamValue) -> bool {
        let Some(param) = self.params.get_mut(index) else {
            return false;
        };
        *param = match (*param, value) {
            (ParamValue::Float(_), ParamValue::Int(value)) => ParamValue::Float(value as f32),
            (ParamValue::Int(_), ParamValue::Float(value)) => ParamValue::Int(value.round() as i32),
            (old, new) if std::mem::discriminant(&old) == std::mem::discriminant(&new) => new,
            _ => return false,
        };
        true
    }

    /// The innermost state a layer is in.
    pub fn leaf(&self, layer: usize) -> Option<&Playing> {
        self.layers.get(layer)?.level.leaf()
    }

    /// The state a layer is in on every level, from the layer down into its machines.
    pub fn path(&self, layer: usize) -> Vec<usize> {
        let mut path = Vec::new();
        if let Some(layer) = self.layers.get(layer) {
            layer.level.path(&mut path);
        }
        path
    }

    /// Length in seconds of the innermost state a layer is in, and whether it loops.
    pub fn state_timing(
        &self,
        def: &AnimatorDef,
        infos: &[ClipInfo],
        layer: usize,
    ) -> Option<(f32, bool)> {
        let level = &self.layers.get(layer)?.level;
        let (state, _) = leaf_state(def.layers.get(layer)?.level(), level)?;
        Some(timing(infos, &clips(&self.params, def, state, infos.len())))
    }

    /// Sends a layer to a state, blending over `duration` seconds.
    ///
    /// `path` is the state on every level. One that ends at a machine enters it where it starts.
    pub fn go(
        &mut self,
        def: &AnimatorDef,
        layer: usize,
        path: &[usize],
        duration: f32,
        offset: f32,
    ) {
        if let (Some(state), Some(layer)) = (self.layers.get_mut(layer), def.layers.get(layer)) {
            state.level.go(layer.level(), path, duration, offset);
        }
    }

    /// Puts the innermost state a layer is in at a part of its length.
    pub fn set_phase(&mut self, layer: usize, phase: f32) {
        let mut level = self.layers.get_mut(layer).map(|layer| &mut layer.level);
        while let Some(current) = level.and_then(|level| level.current.as_mut()) {
            current.phase = phase;
            current.finished = false;
            level = current.inner.as_deref_mut();
        }
    }

    /// Lets `seconds` pass: moves every state on and takes the transitions that open.
    ///
    /// `infos` has one entry per clip of the animator.
    pub fn advance(
        &mut self,
        def: &AnimatorDef,
        infos: &[ClipInfo],
        seconds: f32,
        step: &mut Step,
    ) {
        let mut run = Run {
            def,
            infos,
            layer: 0,
            step,
            path: Vec::new(),
        };
        for (index, (state, layer)) in self.layers.iter_mut().zip(&def.layers).enumerate() {
            run.layer = index;
            run.advance(
                &mut self.params,
                layer.level(),
                &mut state.level,
                seconds,
                1.0,
                true,
            );
        }
    }

    /// The clips to sample for the pose of a layer, their weights add up to one.
    pub fn samples(
        &self,
        def: &AnimatorDef,
        infos: &[ClipInfo],
        layer: usize,
        out: &mut Vec<Sample>,
    ) {
        if let (Some(state), Some(layer)) = (self.layers.get(layer), def.layers.get(layer)) {
            let level = layer.level();
            samples(&self.params, def, infos, level, &state.level, 1.0, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{AssetRef, LayerDef, NamedRef, ParamDef, SubMachineDef};

    use super::*;

    const LOOP: ClipInfo = ClipInfo {
        duration: 1.0,
        looping: true,
    };
    const ONCE: ClipInfo = ClipInfo {
        duration: 0.5,
        looping: false,
    };
    /// idle, walk, run and jump, the last one does not loop.
    const INFOS: [ClipInfo; 4] = [
        LOOP,
        LOOP,
        ClipInfo {
            duration: 0.5,
            looping: true,
        },
        ONCE,
    ];

    fn animator() -> AnimatorDef {
        let clips = ["idle", "walk", "run", "jump"].map(|name| NamedRef {
            name: name.to_owned(),
            path: AssetRef::new(format!("{name}.anim.ron")),
        });
        let mut animator = AnimatorDef::of_clips(clips.into());
        animator.params = [
            ("speed", ParamKind::Float(0.0)),
            ("jump", ParamKind::Trigger),
            ("armed", ParamKind::Bool(false)),
        ]
        .map(|(name, kind)| ParamDef {
            name: name.to_owned(),
            kind,
        })
        .into();
        animator
    }

    fn when(param: &str, test: ConditionTest) -> Vec<ConditionDef> {
        vec![ConditionDef {
            param: param.to_owned(),
            test,
        }]
    }

    fn run(machine: &mut Machine, def: &AnimatorDef, seconds: f32) -> Step {
        let mut step = Step::default();
        machine.advance(def, &INFOS, seconds, &mut step);
        step
    }

    fn weights(machine: &Machine, def: &AnimatorDef) -> Vec<(u32, f32)> {
        let mut samples = Vec::new();
        machine.samples(def, &INFOS, 0, &mut samples);
        samples
            .iter()
            .map(|sample| (sample.clip, (sample.weight * 1000.0).round() / 1000.0))
            .collect()
    }

    #[test]
    fn a_machine_starts_in_the_default_state() {
        let mut def = animator();
        def.layers[0].default_state = 1;
        let mut machine = Machine::new(&def);
        assert_eq!(machine.path(0)[0], 1);
        let step = run(&mut machine, &def, 0.25);
        assert_eq!(step.ran.len(), 1);
        assert_eq!((step.ran[0].clip, step.ran[0].weight), (1, 1.0));
        assert_eq!((step.ran[0].span.from, step.ran[0].span.to), (0.0, 0.25));
        assert_eq!(weights(&machine, &def), [(1, 1.0)]);
    }

    #[test]
    fn a_state_sent_to_blends_in_while_the_old_one_plays_on() {
        let def = animator();
        let mut machine = Machine::new(&def);
        run(&mut machine, &def, 0.25);
        machine.go(&def, 0, &[1], 0.2, 0.0);
        let step = run(&mut machine, &def, 0.1);
        // both ran, the old one from where it was
        assert_eq!(step.ran.len(), 2);
        assert_eq!((step.ran[0].clip, step.ran[0].span.from), (0, 0.25));
        assert_eq!((step.ran[1].clip, step.ran[1].span.from), (1, 0.0));
        assert_eq!(weights(&machine, &def), [(0, 0.5), (1, 0.5)]);
        run(&mut machine, &def, 0.1);
        assert_eq!(weights(&machine, &def), [(1, 1.0)]);
    }

    #[test]
    fn a_blend_taken_over_still_adds_up_to_one() {
        let def = animator();
        let mut machine = Machine::new(&def);
        machine.go(&def, 0, &[1], 0.2, 0.0);
        run(&mut machine, &def, 0.1);
        machine.go(&def, 0, &[2], 0.2, 0.0);
        assert_eq!(weights(&machine, &def), [(0, 0.5), (1, 0.5), (2, 0.0)]);
        run(&mut machine, &def, 0.1);
        assert_eq!(weights(&machine, &def), [(0, 0.25), (1, 0.25), (2, 0.5)]);
        run(&mut machine, &def, 0.1);
        assert_eq!(weights(&machine, &def), [(2, 1.0)]);
    }

    #[test]
    fn a_transition_is_taken_when_its_conditions_hold() {
        let mut def = animator();
        def.layers[0].transitions = vec![
            TransitionDef {
                conditions: when("speed", ConditionTest::Greater(0.1)),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::State(0), 1)
            },
            TransitionDef {
                conditions: when("speed", ConditionTest::Less(0.1)),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::State(1), 0)
            },
        ];
        let mut machine = Machine::new(&def);
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        assert!(machine.set(0, ParamValue::Float(1.0)));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![1])]);
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        // a whole number fits a float, a flag does not
        assert!(machine.set(0, ParamValue::Int(0)));
        assert!(!machine.set(0, ParamValue::Bool(true)));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![0])]);
    }

    #[test]
    fn a_trigger_is_used_up_by_the_transition_it_opens() {
        let mut def = animator();
        def.layers[0].transitions = vec![
            TransitionDef {
                conditions: when("jump", ConditionTest::Trigger),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::Any, 3)
            },
            TransitionDef {
                exit_time: Some(1.0),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::State(3), 0)
            },
        ];
        let mut machine = Machine::new(&def);
        machine.set(1, ParamValue::Trigger(true));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![3])]);
        assert_eq!(machine.params[1], ParamValue::Trigger(false));
        // the state it leads to is not entered again by it, and left at its end
        machine.set(1, ParamValue::Trigger(true));
        assert!(run(&mut machine, &def, 0.25).entered.is_empty());
        let step = run(&mut machine, &def, 0.25);
        assert_eq!(step.finished, [(0, vec![3])]);
        assert_eq!(step.entered, [(0, vec![0])]);
        assert!(step.ran[0].span.stopped);
        // back in idle the trigger that was left over opens it again
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![3])]);
    }

    #[test]
    fn an_exit_time_waits_for_its_part_of_every_loop() {
        let mut def = animator();
        def.layers[0].transitions = vec![TransitionDef {
            conditions: when("armed", ConditionTest::Is(true)),
            exit_time: Some(0.5),
            duration: 0.0,
            ..TransitionDef::new(TransitionFrom::State(0), 1)
        }];
        let mut machine = Machine::new(&def);
        // the part passes before the condition holds
        assert!(run(&mut machine, &def, 0.75).entered.is_empty());
        machine.set(2, ParamValue::Bool(true));
        assert!(run(&mut machine, &def, 0.5).entered.is_empty());
        assert_eq!(run(&mut machine, &def, 0.5).entered, [(0, vec![1])]);
    }

    #[test]
    fn a_transition_that_asks_for_nothing_is_never_taken() {
        let mut def = animator();
        def.layers[0].transitions = vec![TransitionDef::new(TransitionFrom::State(0), 1)];
        let mut machine = Machine::new(&def);
        assert!(run(&mut machine, &def, 2.0).entered.is_empty());
    }

    #[test]
    fn a_locked_blend_is_not_taken_over() {
        let mut def = animator();
        def.layers[0].transitions = vec![
            TransitionDef {
                conditions: when("armed", ConditionTest::Is(true)),
                duration: 0.3,
                interruptible: false,
                ..TransitionDef::new(TransitionFrom::State(0), 1)
            },
            TransitionDef {
                conditions: when("speed", ConditionTest::Greater(1.0)),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::State(1), 2)
            },
        ];
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        machine.set(0, ParamValue::Float(2.0));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![1])]);
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![2])]);
    }

    #[test]
    fn a_blended_state_keeps_its_clips_in_step() {
        let mut def = animator();
        def.layers[0].states.push(StateDef::new(
            "move",
            MotionDef::Blend1d {
                param: "speed".into(),
                children: vec![(0.0, MotionDef::Clip(1)), (2.0, MotionDef::Clip(2))],
            },
        ));
        def.layers[0].default_state = 4;
        let mut machine = Machine::new(&def);
        machine.set(0, ParamValue::Float(1.0));
        // half of each: the state takes 0.75 seconds
        assert_eq!(machine.state_timing(&def, &INFOS, 0), Some((0.75, true)));
        let step = run(&mut machine, &def, 0.375);
        assert_eq!(step.ran.len(), 2);
        assert_eq!((step.ran[0].clip, step.ran[0].span.to), (1, 0.5));
        assert_eq!((step.ran[1].clip, step.ran[1].span.to), (2, 0.25));
        let step = run(&mut machine, &def, 0.5);
        assert!(step.ran[0].span.wrapped && step.ran[1].span.wrapped);
    }

    #[test]
    fn a_state_can_run_at_the_speed_of_a_parameter() {
        let mut def = animator();
        def.layers[0].states[0].speed = 2.0;
        def.layers[0].states[0].speed_param = Some("speed".into());
        let mut machine = Machine::new(&def);
        machine.set(0, ParamValue::Float(0.5));
        run(&mut machine, &def, 0.25);
        assert_eq!(machine.leaf(0).unwrap().phase, 0.25);
    }

    #[test]
    fn a_renewed_machine_goes_on_where_names_still_fit() {
        let def = animator();
        let mut machine = Machine::new(&def);
        machine.set(0, ParamValue::Float(3.0));
        machine.go(&def, 0, &[2], 0.0, 0.0);
        run(&mut machine, &def, 0.1);

        let mut changed = animator();
        changed.params.remove(1);
        changed.layers[0].states.swap(0, 2);
        changed.layers.push(LayerDef::new("arms"));
        let renewed = Machine::renewed(&changed, &def, &machine);
        assert_eq!(
            renewed.params,
            [ParamValue::Float(3.0), ParamValue::Bool(false)]
        );
        let current = renewed.leaf(0).unwrap();
        assert_eq!(changed.layers[0].states[current.state].name, "run");
        assert_eq!(current.phase, machine.leaf(0).unwrap().phase);
        assert_eq!(renewed.leaf(1), None);
    }

    /// The animator with a machine "combat": an attack that is played once, then a guard that
    /// loops and is the only way out.
    fn nested(fade: f32) -> AnimatorDef {
        let mut def = animator();
        let combat = SubMachineDef {
            default_state: 0,
            states: vec![
                StateDef::new("attack", MotionDef::Clip(3)),
                StateDef::new("guard", MotionDef::Clip(1)),
            ],
            transitions: vec![
                TransitionDef {
                    exit_time: Some(1.0),
                    duration: fade,
                    ..TransitionDef::new(TransitionFrom::State(0), 1)
                },
                TransitionDef {
                    conditions: when("jump", ConditionTest::Trigger),
                    duration: 0.0,
                    ..TransitionDef::new(TransitionFrom::State(1), 0)
                },
            ],
            exits: vec![1],
        };
        let layer = &mut def.layers[0];
        layer.states.push(StateDef::new(
            "combat",
            MotionDef::Machine(Box::new(combat)),
        ));
        layer.transitions = vec![
            TransitionDef {
                conditions: when("armed", ConditionTest::Is(true)),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::State(0), 4)
            },
            TransitionDef {
                conditions: when("armed", ConditionTest::Is(false)),
                duration: fade,
                ..TransitionDef::new(TransitionFrom::State(4), 0)
            },
            TransitionDef {
                conditions: when("jump", ConditionTest::Trigger),
                duration: 0.0,
                ..TransitionDef::new(TransitionFrom::State(4), 2)
            },
        ];
        def
    }

    #[test]
    fn a_transition_can_lead_to_a_state_inside_a_machine() {
        let mut def = nested(0.0);
        def.layers[0].transitions[0].into = vec![1];
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![4, 1])]);
        assert_eq!(weights(&machine, &def), [(1, 1.0)]);
        // a state the machine does not have leaves it where it starts
        def.layers[0].transitions[0].into = vec![7];
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![4, 0])]);
    }

    #[test]
    fn a_machine_inside_a_state_runs_its_own_states() {
        let def = nested(0.0);
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        // entering the machine enters the state it starts in
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![4, 0])]);
        assert_eq!(machine.path(0), [4, 0]);
        assert_eq!(machine.state_timing(&def, &INFOS, 0), Some((0.5, false)));
        let step = run(&mut machine, &def, 0.25);
        assert_eq!((step.ran[0].clip, step.ran[0].state), (3, 0));
        assert_eq!(step.path(&step.ran[0]), [4, 0]);
        assert_eq!(weights(&machine, &def), [(3, 1.0)]);
        // the attack ends and the machine goes on by itself
        let step = run(&mut machine, &def, 0.25);
        assert_eq!(step.finished, [(0, vec![4, 0])]);
        assert_eq!(step.entered, [(0, vec![4, 1])]);
        assert_eq!(weights(&machine, &def), [(1, 1.0)]);
        // the state that is the machine is where its inner state is
        run(&mut machine, &def, 0.25);
        assert_eq!(
            machine.layers[0].level.current.as_ref().unwrap().phase,
            0.25
        );
    }

    #[test]
    fn a_machine_is_only_left_from_its_exits() {
        let def = nested(0.0);
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        run(&mut machine, &def, 0.1);
        machine.set(2, ParamValue::Bool(false));
        // the attack is no way out
        assert!(run(&mut machine, &def, 0.25).entered.is_empty());
        assert_eq!(machine.path(0), [4, 0]);
        // the guard is, and it is left the moment it is reached
        let step = run(&mut machine, &def, 0.25);
        assert_eq!(step.entered, [(0, vec![4, 1]), (0, vec![0])]);
        assert_eq!(machine.path(0), [0]);
    }

    #[test]
    fn a_trigger_is_used_up_by_the_innermost_transition() {
        let def = nested(0.0);
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        run(&mut machine, &def, 0.1);
        run(&mut machine, &def, 0.5);
        assert_eq!(machine.path(0), [4, 1]);
        // both the machine and the layer wait for it, the machine comes first
        machine.set(1, ParamValue::Trigger(true));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![4, 0])]);
        assert_eq!(machine.params[1], ParamValue::Trigger(false));
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
    }

    #[test]
    fn blends_inside_and_outside_a_machine_add_up_to_one() {
        let def = nested(0.2);
        let mut machine = Machine::new(&def);
        machine.set(2, ParamValue::Bool(true));
        run(&mut machine, &def, 0.1);
        run(&mut machine, &def, 0.5);
        machine.set(2, ParamValue::Bool(false));
        // half way from the attack to the guard the layer starts to leave the machine
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, vec![0])]);
        assert_eq!(weights(&machine, &def), [(3, 0.5), (1, 0.5), (0, 0.0)]);
        // what is left behind plays on, but takes no transitions any more
        machine.set(1, ParamValue::Trigger(true));
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        assert_eq!(machine.params[1], ParamValue::Trigger(true));
        assert_eq!(weights(&machine, &def), [(1, 0.5), (0, 0.5)]);
        run(&mut machine, &def, 0.1);
        assert_eq!(weights(&machine, &def), [(0, 1.0)]);
    }

    #[test]
    fn a_layer_is_sent_into_a_machine_by_a_path() {
        let def = nested(0.0);
        let mut machine = Machine::new(&def);
        // armed, or the layer leaves the machine again right away
        machine.set(2, ParamValue::Bool(true));
        machine.go(&def, 0, &[4, 1], 0.2, 0.0);
        assert_eq!(machine.path(0), [4, 1]);
        run(&mut machine, &def, 0.1);
        assert_eq!(weights(&machine, &def), [(0, 0.5), (1, 0.5)]);
        // inside the machine it is in only the inner state changes
        machine.go(&def, 0, &[4, 0], 0.0, 0.0);
        assert_eq!(machine.path(0), [4, 0]);
        assert_eq!(weights(&machine, &def), [(0, 0.5), (3, 0.5)]);
        machine.set_phase(0, 0.5);
        assert_eq!(machine.leaf(0).unwrap().phase, 0.5);
        // the machine alone starts where it always starts, a path that leads nowhere does nothing
        machine.go(&def, 0, &[4], 0.0, 0.0);
        assert_eq!(machine.path(0), [4, 0]);
        machine.go(&def, 0, &[9], 0.0, 0.0);
        machine.go(&def, 0, &[], 0.0, 0.0);
        assert_eq!(machine.path(0), [4, 0]);
    }

    #[test]
    fn a_renewed_machine_stays_in_its_inner_state() {
        let def = nested(0.0);
        let mut machine = Machine::new(&def);
        // armed, or the layer leaves the machine again right away
        machine.set(2, ParamValue::Bool(true));
        machine.go(&def, 0, &[4, 1], 0.0, 0.0);
        run(&mut machine, &def, 0.25);

        let mut changed = nested(0.0);
        changed.layers[0].states.swap(0, 4);
        let MotionDef::Machine(combat) = &mut changed.layers[0].states[0].motion else {
            panic!("combat is a machine");
        };
        combat.states.swap(0, 1);
        combat.transitions.clear();
        let renewed = Machine::renewed(&changed, &def, &machine);
        assert_eq!(renewed.path(0), [0, 0]);
        assert_eq!(renewed.leaf(0).unwrap().phase, 0.25);
    }
}
