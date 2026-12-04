//! Runs the states of an animator: which clips play, where they are and how much each counts.

use mge_format::{
    AnimatorDef, ConditionDef, ConditionTest, ParamKind, StateDef, TransitionDef, TransitionFrom,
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playing {
    pub state: usize,
    /// How often the state was played through, 1.5 is the middle of the second time.
    pub phase: f32,
    /// A state that does not loop reached its end.
    pub finished: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Fade {
    elapsed: f32,
    duration: f32,
    /// Nothing takes over until it is done.
    locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerState {
    pub weight: f32,
    pub current: Option<Playing>,
    /// States the layer blends away from, they keep playing. Their weights add up to one.
    sources: Vec<(Playing, f32)>,
    fade: Option<Fade>,
}

impl LayerState {
    /// How much of the current state shows.
    fn amount(&self) -> f32 {
        let Some(fade) = self.fade else {
            return 1.0;
        };
        let part = (fade.elapsed / fade.duration).clamp(0.0, 1.0);
        part * part * (3.0 - 2.0 * part)
    }

    /// Everything that plays, with how much it counts in the layer.
    fn playing(&self) -> impl Iterator<Item = (Playing, f32)> + '_ {
        let amount = self.amount();
        self.sources
            .iter()
            .map(move |(playing, weight)| (*playing, weight * (1.0 - amount)))
            .chain(self.current.map(|current| (current, amount)))
    }
}

/// A clip that ran in a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ran {
    pub layer: usize,
    pub state: usize,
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
#[derive(Debug, Default)]
pub struct Step {
    pub ran: Vec<Ran>,
    /// Layer and state of every state that was entered.
    pub entered: Vec<(usize, usize)>,
    /// Layer and state of every state that reached its end.
    pub finished: Vec<(usize, usize)>,
}

impl Step {
    pub fn clear(&mut self) {
        self.ran.clear();
        self.entered.clear();
        self.finished.clear();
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
                    current: (!layer.states.is_empty()).then(|| Playing {
                        state: (layer.default_state as usize).min(layer.states.len() - 1),
                        phase: 0.0,
                        finished: false,
                    }),
                    sources: Vec::new(),
                    fade: None,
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
            machine.layers[index].weight = old_state.weight;
            let state = old_state
                .current
                .and_then(|current| Some((current, old_layer.states.get(current.state)?)))
                .and_then(|(current, state)| Some((current, layer.state(&state.name)?)));
            if let Some((current, state)) = state {
                machine.layers[index].current = Some(Playing { state, ..current });
            }
        }
        machine
    }

    /// A float or int parameter as a number, zero for everything else.
    pub fn float(&self, def: &AnimatorDef, name: &str) -> f32 {
        match def.param(name).and_then(|index| self.params.get(index)) {
            Some(ParamValue::Float(value)) => *value,
            Some(ParamValue::Int(value)) => *value as f32,
            _ => 0.0,
        }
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

    /// The clips of a state with how much each counts, adding up to one.
    fn clips(&self, def: &AnimatorDef, state: &StateDef, known: usize) -> Vec<(u32, f32)> {
        let mut clips = Vec::new();
        motion_clips(
            &state.motion,
            &|name| self.float(def, name),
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

    /// Length in seconds of the state a layer is in, and whether it loops.
    pub fn state_timing(
        &self,
        def: &AnimatorDef,
        infos: &[ClipInfo],
        layer: usize,
    ) -> Option<(f32, bool)> {
        let current = self.layers.get(layer)?.current?;
        let state = def.layers.get(layer)?.states.get(current.state)?;
        Some(Self::timing(infos, &self.clips(def, state, infos.len())))
    }

    /// Sends a layer to a state, blending over `duration` seconds.
    pub fn go(&mut self, layer: usize, state: usize, duration: f32, offset: f32) {
        self.enter(layer, state, duration, offset, false);
    }

    fn enter(&mut self, layer: usize, state: usize, duration: f32, offset: f32, locked: bool) {
        let Some(layer) = self.layers.get_mut(layer) else {
            return;
        };
        let amount = layer.amount();
        if let Some(current) = layer.current.take() {
            for source in &mut layer.sources {
                source.1 *= 1.0 - amount;
            }
            layer.sources.push((current, amount));
        }
        layer.sources.retain(|source| source.1 > LEAST);
        layer.sources.sort_by(|a, b| b.1.total_cmp(&a.1));
        layer.sources.truncate(SOURCES);
        let sum: f32 = layer.sources.iter().map(|source| source.1).sum();
        layer.sources.iter_mut().for_each(|source| source.1 /= sum);
        layer.fade = (duration > 0.0 && !layer.sources.is_empty()).then_some(Fade {
            elapsed: 0.0,
            duration,
            locked,
        });
        if layer.fade.is_none() {
            layer.sources.clear();
        }
        layer.current = Some(Playing {
            state,
            phase: offset,
            finished: false,
        });
    }

    /// Puts the state a layer is in at a part of its length.
    pub fn set_phase(&mut self, layer: usize, phase: f32) {
        if let Some(current) = self
            .layers
            .get_mut(layer)
            .and_then(|layer| layer.current.as_mut())
        {
            current.phase = phase;
            current.finished = false;
        }
    }

    fn holds(&self, def: &AnimatorDef, condition: &ConditionDef) -> bool {
        let Some(value) = def
            .param(&condition.param)
            .and_then(|at| self.params.get(at))
        else {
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
        &self,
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
                .all(|condition| self.holds(def, condition))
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
        for index in 0..self.layers.len().min(def.layers.len()) {
            let layer_def = &def.layers[index];
            if let Some(fade) = &mut self.layers[index].fade {
                fade.elapsed += seconds.abs();
                if fade.elapsed >= fade.duration {
                    self.layers[index].fade = None;
                    self.layers[index].sources.clear();
                }
            }

            let amount = self.layers[index].amount();
            let count = self.layers[index].sources.len();
            let mut current_ran = None;
            // the sources first, the current state last
            for at in 0..=count {
                let (mut playing, weight) = match self.layers[index].sources.get(at) {
                    Some((playing, weight)) => (*playing, weight * (1.0 - amount)),
                    None => match self.layers[index].current {
                        Some(current) => (current, amount),
                        None => continue,
                    },
                };
                let Some(state) = layer_def.states.get(playing.state) else {
                    continue;
                };
                let clips = self.clips(def, state, infos.len());
                let (duration, loops) = Self::timing(infos, &clips);
                let speed = state.speed
                    * state
                        .speed_param
                        .as_deref()
                        .map_or(1.0, |param| self.float(def, param));
                let from = playing.phase;
                let mut to = if duration > 1e-6 {
                    from + seconds * speed / duration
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
                for (clip, part) in &clips {
                    let info = infos[*clip as usize];
                    step.ran.push(Ran {
                        layer: index,
                        state: playing.state,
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
                match self.layers[index].sources.get_mut(at) {
                    Some(source) => source.0 = playing,
                    None => {
                        self.layers[index].current = Some(playing);
                        if stopped {
                            step.finished.push((index, playing.state));
                        }
                        current_ran = Some((playing.state, (from, to, loops)));
                    }
                }
            }

            let Some((state, ran)) = current_ran else {
                continue;
            };
            if self.layers[index].fade.is_some_and(|fade| fade.locked) {
                continue;
            }
            let taken = layer_def
                .transitions
                .iter()
                .find(|transition| self.open(def, transition, state, ran))
                .filter(|transition| (transition.to as usize) < layer_def.states.len());
            if let Some(transition) = taken {
                for condition in &transition.conditions {
                    if matches!(condition.test, ConditionTest::Trigger)
                        && let Some(at) = def.param(&condition.param)
                        && let Some(ParamValue::Trigger(set)) = self.params.get_mut(at)
                    {
                        *set = false;
                    }
                }
                let to = transition.to as usize;
                self.enter(
                    index,
                    to,
                    transition.duration,
                    transition.offset,
                    !transition.interruptible,
                );
                step.entered.push((index, to));
            }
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
        let (Some(state), Some(layer_def)) = (self.layers.get(layer), def.layers.get(layer)) else {
            return;
        };
        for (playing, weight) in state.playing() {
            let Some(state) = layer_def.states.get(playing.state) else {
                continue;
            };
            let clips = self.clips(def, state, infos.len());
            let (_, loops) = Self::timing(infos, &clips);
            for (clip, part) in clips {
                out.push(Sample {
                    clip,
                    time: clip_time(infos[clip as usize], playing.phase, loops),
                    weight: weight * part,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{AssetRef, LayerDef, MotionDef, NamedRef, ParamDef};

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
        assert_eq!(machine.layers[0].current.unwrap().state, 1);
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
        machine.go(0, 1, 0.2, 0.0);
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
        machine.go(0, 1, 0.2, 0.0);
        run(&mut machine, &def, 0.1);
        machine.go(0, 2, 0.2, 0.0);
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
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, 1)]);
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        // a whole number fits a float, a flag does not
        assert!(machine.set(0, ParamValue::Int(0)));
        assert!(!machine.set(0, ParamValue::Bool(true)));
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, 0)]);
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
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, 3)]);
        assert_eq!(machine.params[1], ParamValue::Trigger(false));
        // the state it leads to is not entered again by it, and left at its end
        machine.set(1, ParamValue::Trigger(true));
        assert!(run(&mut machine, &def, 0.25).entered.is_empty());
        let step = run(&mut machine, &def, 0.25);
        assert_eq!(step.finished, [(0, 3)]);
        assert_eq!(step.entered, [(0, 0)]);
        assert!(step.ran[0].span.stopped);
        // back in idle the trigger that was left over opens it again
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, 3)]);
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
        assert_eq!(run(&mut machine, &def, 0.5).entered, [(0, 1)]);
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
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, 1)]);
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        assert!(run(&mut machine, &def, 0.1).entered.is_empty());
        assert_eq!(run(&mut machine, &def, 0.1).entered, [(0, 2)]);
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
        assert_eq!(machine.layers[0].current.unwrap().phase, 0.25);
    }

    #[test]
    fn a_renewed_machine_goes_on_where_names_still_fit() {
        let def = animator();
        let mut machine = Machine::new(&def);
        machine.set(0, ParamValue::Float(3.0));
        machine.go(0, 2, 0.0, 0.0);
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
        let current = renewed.layers[0].current.unwrap();
        assert_eq!(changed.layers[0].states[current.state].name, "run");
        assert_eq!(current.phase, machine.layers[0].current.unwrap().phase);
        assert_eq!(renewed.layers[1].current, None);
    }
}
