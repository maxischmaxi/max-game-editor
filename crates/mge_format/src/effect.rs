//! Particle effects and the component that plays them.

use bevy_math::{UVec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, Rgba};

/// Most keys of a curve and stops of a gradient.
pub const MAX_KEYS: usize = 8;
/// Most particles one emitter may hold.
pub const MAX_PARTICLES: u32 = 4096;
/// Most particles an emitter simulated on the graphics card may hold.
pub const MAX_GPU_PARTICLES: u32 = 262_144;
/// Most points of the trail behind one particle.
pub const MAX_TRAIL_POINTS: usize = 16;

/// Layers of particles that play together, like sparks over smoke.
/// Stored as `vfx/<name>.vfx.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EffectDef {
    pub emitters: Vec<EmitterDef>,
}

impl Default for EffectDef {
    fn default() -> Self {
        Self {
            emitters: vec![EmitterDef::default()],
        }
    }
}

impl EffectDef {
    /// Whether it ends on its own.
    pub fn is_one_shot(&self) -> bool {
        self.emitters.iter().all(|emitter| !emitter.looping)
    }
}

impl Document for EffectDef {
    const KIND: DocumentKind = DocumentKind::Effect;
}

/// A value picked per particle between two ends.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FloatRange {
    pub min: f32,
    pub max: f32,
}

impl FloatRange {
    pub const fn new(min: f32, max: f32) -> Self {
        Self { min, max }
    }

    pub const fn fixed(value: f32) -> Self {
        Self::new(value, value)
    }

    /// The value at `t` of the way from `min` to `max`.
    pub fn at(self, t: f32) -> f32 {
        self.min + (self.max - self.min) * t
    }
}

/// Which picture of a flipbook a particle shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FrameMode {
    /// Plays all of them once while the particle lives.
    #[default]
    OverLife,
    /// One per particle.
    Random,
    Fixed(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EffectBlend {
    #[default]
    Alpha,
    /// Adds light, for sparks and glows.
    Additive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EffectSpace {
    /// Particles stay behind when the emitter moves.
    #[default]
    World,
    /// Particles follow the emitter.
    Local,
}

/// When a sub emitter emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SubEvent {
    /// Where a particle is born.
    Birth,
    /// Where a particle dies, like sparks when a firework bursts.
    #[default]
    Death,
}

/// Another emitter of the effect that emits where particles of this one are
/// born or die.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubEmitterDef {
    /// The name of the other emitter. It emits nothing of its own then, only
    /// set its rate to 0 and give it no bursts.
    pub emitter: String,
    pub on: SubEvent,
    /// Particles per event.
    pub count: FloatRange,
    /// Share of the speed of the particle the new ones keep, 0 to 1.
    pub inherit: f32,
}

impl Default for SubEmitterDef {
    fn default() -> Self {
        Self {
            emitter: String::new(),
            on: SubEvent::Death,
            count: FloatRange::fixed(8.0),
            inherit: 0.0,
        }
    }
}

/// A ribbon behind each particle along the way it went.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrailDef {
    /// Seconds the ribbon reaches back.
    pub time: f32,
    /// Points of the ribbon, at most [`MAX_TRAIL_POINTS`].
    pub points: u32,
    /// Share of the size of the particle the ribbon starts with, it gets
    /// thinner and fades towards its end.
    pub width: f32,
}

impl Default for TrailDef {
    fn default() -> Self {
        Self {
            time: 0.3,
            points: 8,
            width: 1.0,
        }
    }
}

impl TrailDef {
    pub fn points(&self) -> usize {
        (self.points as usize).clamp(2, MAX_TRAIL_POINTS)
    }
}

/// Where the particles of an emitter are moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Simulation {
    /// On the processor: sub emitters and trails work, few thousand particles.
    #[default]
    Cpu,
    /// On the graphics card: hundreds of thousands, but no sub emitters,
    /// trails or sorting. Where there are no compute shaders, as in the
    /// browser, it falls back to the processor and its limit.
    Gpu,
}

/// Particles emitted at once.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BurstDef {
    /// Seconds since the emitter started.
    pub time: f32,
    pub count: FloatRange,
}

impl Default for BurstDef {
    fn default() -> Self {
        Self {
            time: 0.0,
            count: FloatRange::fixed(10.0),
        }
    }
}

/// Where particles start and which way they go.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum EmitShape {
    /// All directions from one spot.
    Point,
    /// Directions inside a cone around +Y, angle in degrees (180 = sphere).
    Cone {
        angle: f32,
        radius: f32,
    },
    Sphere {
        radius: f32,
        surface: bool,
    },
    /// Inside a box, upwards.
    Box {
        size: Vec3,
    },
    /// Ring in the XZ plane, particles move outwards.
    Circle {
        radius: f32,
    },
}

/// Piecewise linear over the life of a particle, keys sorted by `t` in 0..=1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectCurve {
    pub keys: Vec<(f32, f32)>,
}

impl EffectCurve {
    pub fn constant(value: f32) -> Self {
        Self {
            keys: vec![(0.0, value), (1.0, value)],
        }
    }

    pub fn line(from: f32, to: f32) -> Self {
        Self {
            keys: vec![(0.0, from), (1.0, to)],
        }
    }

    pub fn is_constant(&self) -> bool {
        (self.keys.first()).is_none_or(|first| self.keys.iter().all(|key| key.1 == first.1))
    }

    pub fn sample(&self, t: f32) -> f32 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 1.0;
        };
        if t <= first.0 {
            return first.1;
        }
        if t >= last.0 {
            return last.1;
        }
        for pair in self.keys.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if t <= to.0 {
                let span = to.0 - from.0;
                let share = if span > 0.0 { (t - from.0) / span } else { 1.0 };
                return from.1 + (to.1 - from.1) * share;
            }
        }
        last.1
    }

    /// Adds a key and keeps them sorted. Returns where it went, `None` when full.
    pub fn insert(&mut self, t: f32, value: f32) -> Option<usize> {
        if self.keys.len() >= MAX_KEYS {
            return None;
        }
        let t = t.clamp(0.0, 1.0);
        let at = self.keys.partition_point(|key| key.0 <= t);
        self.keys.insert(at, (t, value));
        Some(at)
    }

    /// Moves a key. The ends keep their time, the others stay between their
    /// neighbours.
    pub fn set(&mut self, index: usize, t: f32, value: f32) {
        let count = self.keys.len();
        if index >= count {
            return;
        }
        let t = if index == 0 {
            0.0
        } else if index + 1 == count {
            1.0
        } else {
            // keys out of order in a file leave no room between the neighbours
            let (low, high) = (self.keys[index - 1].0, self.keys[index + 1].0);
            if low <= high {
                t.clamp(low, high)
            } else {
                t.clamp(high, low)
            }
        };
        self.keys[index] = (t, value);
    }

    /// Removes a key, two always stay.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.keys.len() <= 2 || index >= self.keys.len() {
            return false;
        }
        self.keys.remove(index);
        // the ends reach from the start to the end again
        if let Some(first) = self.keys.first_mut() {
            first.0 = 0.0;
        }
        if let Some(last) = self.keys.last_mut() {
            last.0 = 1.0;
        }
        true
    }
}

/// Colours over the life of a particle, stops sorted by `t` in 0..=1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectGradient {
    pub stops: Vec<(f32, Rgba)>,
}

impl Default for EffectGradient {
    fn default() -> Self {
        Self {
            stops: vec![(0.0, Rgba::WHITE), (1.0, Rgba::WHITE)],
        }
    }
}

impl EffectGradient {
    pub fn sample(&self, t: f32) -> Rgba {
        let (Some(first), Some(last)) = (self.stops.first(), self.stops.last()) else {
            return Rgba::WHITE;
        };
        if t <= first.0 {
            return first.1;
        }
        if t >= last.0 {
            return last.1;
        }
        for pair in self.stops.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if t <= to.0 {
                let span = to.0 - from.0;
                let share = if span > 0.0 { (t - from.0) / span } else { 1.0 };
                return from.1.mix(to.1, share);
            }
        }
        last.1
    }

    /// Adds a stop with the colour that is there. `None` when full.
    pub fn insert(&mut self, t: f32) -> Option<usize> {
        if self.stops.len() >= MAX_KEYS {
            return None;
        }
        let t = t.clamp(0.0, 1.0);
        let color = self.sample(t);
        let at = self.stops.partition_point(|stop| stop.0 <= t);
        self.stops.insert(at, (t, color));
        Some(at)
    }

    /// Moves a stop and returns where it is afterwards.
    pub fn slide(&mut self, index: usize, t: f32) -> usize {
        if index >= self.stops.len() {
            return index;
        }
        let (_, color) = self.stops.remove(index);
        let t = t.clamp(0.0, 1.0);
        let at = self.stops.partition_point(|stop| stop.0 < t);
        self.stops.insert(at, (t, color));
        at
    }

    /// Removes a stop, one always stays.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.stops.len() <= 1 || index >= self.stops.len() {
            return false;
        }
        self.stops.remove(index);
        true
    }
}

/// One layer of an effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmitterDef {
    pub name: String,
    /// `None` is a soft round dot.
    pub texture: Option<AssetRef>,
    /// Columns and rows of a flipbook in the texture, (1, 1) for one picture.
    pub frames: UVec2,
    pub frame_mode: FrameMode,
    pub blend: EffectBlend,
    pub space: EffectSpace,
    pub max_particles: u32,

    /// Particles per second while it emits.
    pub rate: f32,
    pub bursts: Vec<BurstDef>,
    /// Seconds it emits, 0 for bursts only.
    pub duration: f32,
    pub looping: bool,
    /// Seconds before it starts.
    pub delay: f32,

    pub shape: EmitShape,
    /// Seconds.
    pub lifetime: FloatRange,
    /// Metres per second along the direction of the shape.
    pub speed: FloatRange,
    /// Metres, pixels in 2d.
    pub size: FloatRange,
    /// Degrees.
    pub rotation: FloatRange,
    /// Degrees per second.
    pub spin: FloatRange,
    /// Multiplied with the gradient.
    pub color: Rgba,

    pub gravity: Vec3,
    /// Share of the velocity lost per second.
    pub drag: f32,
    pub size_over_life: EffectCurve,
    pub alpha_over_life: EffectCurve,
    pub color_over_life: EffectGradient,
    pub speed_over_life: EffectCurve,
    /// Stretches the particle along its way, 0 for off.
    pub stretch: f32,

    pub simulation: Simulation,
    pub sub_emitters: Vec<SubEmitterDef>,
    pub trail: Option<TrailDef>,
}

impl Default for EmitterDef {
    fn default() -> Self {
        Self {
            name: "emitter".to_owned(),
            texture: None,
            frames: UVec2::ONE,
            frame_mode: FrameMode::OverLife,
            blend: EffectBlend::Alpha,
            space: EffectSpace::World,
            max_particles: 256,
            rate: 30.0,
            bursts: Vec::new(),
            duration: 1.0,
            looping: true,
            delay: 0.0,
            shape: EmitShape::Cone {
                angle: 25.0,
                radius: 0.0,
            },
            lifetime: FloatRange::new(0.8, 1.2),
            speed: FloatRange::new(1.5, 2.5),
            size: FloatRange::new(0.12, 0.18),
            rotation: FloatRange::fixed(0.0),
            spin: FloatRange::fixed(0.0),
            color: Rgba::WHITE,
            gravity: Vec3::ZERO,
            drag: 0.0,
            size_over_life: EffectCurve::constant(1.0),
            alpha_over_life: EffectCurve::line(1.0, 0.0),
            color_over_life: EffectGradient::default(),
            speed_over_life: EffectCurve::constant(1.0),
            stretch: 0.0,
            simulation: Simulation::Cpu,
            sub_emitters: Vec::new(),
            trail: None,
        }
    }
}

impl EmitterDef {
    /// The limit that is kept, whatever the file says.
    pub fn limit(&self) -> usize {
        let most = match self.simulation {
            Simulation::Cpu => MAX_PARTICLES,
            Simulation::Gpu => MAX_GPU_PARTICLES,
        };
        self.max_particles.min(most) as usize
    }

    /// The limit on the processor, also of an emitter meant for the graphics
    /// card where there is none.
    pub fn cpu_limit(&self) -> usize {
        self.max_particles.min(MAX_PARTICLES) as usize
    }

    /// Pictures in the flipbook.
    pub fn frame_count(&self) -> u32 {
        (self.frames.x.max(1)) * (self.frames.y.max(1))
    }
}

/// Plays an effect where the entity is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleEmitterDef {
    pub effect: Option<AssetRef>,
    /// Starts with the map.
    pub autoplay: bool,
    pub scale: f32,
}

impl Default for ParticleEmitterDef {
    fn default() -> Self {
        Self {
            effect: None,
            autoplay: true,
            scale: 1.0,
        }
    }
}
