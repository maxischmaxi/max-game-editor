//! The simulation of one emitter. Plain data, no engine types beyond math.

use bevy::math::{Quat, Vec3};
use mge_format::{EffectSpace, EmitShape, EmitterDef};

/// Longest step simulated at once, a hitch does not fling particles away.
pub const MAX_STEP: f32 = 0.1;

/// Where the emitter is. Local emitters are simulated around the origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Origin {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl Default for Origin {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    pub position: Vec3,
    pub velocity: Vec3,
    pub age: f32,
    pub life: f32,
    pub size: f32,
    /// Radians.
    pub rotation: f32,
    pub spin: f32,
    /// Decides everything that is random per particle.
    pub seed: u32,
}

impl Particle {
    /// 0 when born, 1 when it dies.
    pub fn progress(&self) -> f32 {
        (self.age / self.life).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct EmitterState {
    pub particles: Vec<Particle>,
    /// Seconds since the start, the delay included.
    pub time: f32,
    /// No new particles, the ones there finish.
    pub stopped: bool,
    carry: f32,
    rng: u32,
    last: Option<Vec3>,
}

impl EmitterState {
    /// Takes `by` from every place, the origin of the scene moved. Particles
    /// of a local emitter are kept around their emitter and stay.
    pub(crate) fn shift(&mut self, by: Vec3, world: bool) {
        self.last = self.last.map(|last| last - by);
        if world {
            for particle in &mut self.particles {
                particle.position -= by;
            }
        }
    }

    pub fn new(seed: u32) -> Self {
        Self {
            particles: Vec::new(),
            time: 0.0,
            stopped: false,
            carry: 0.0,
            // xorshift never leaves zero
            rng: seed.max(1),
            last: None,
        }
    }

    /// Back to the start, the random numbers go on.
    pub fn restart(&mut self) {
        self.particles.clear();
        self.time = 0.0;
        self.carry = 0.0;
        self.stopped = false;
        self.last = None;
    }

    fn next(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    /// 0..1
    fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / 16_777_216.0
    }

    fn direction(&mut self) -> Vec3 {
        let y = self.unit() * 2.0 - 1.0;
        let turn = self.unit() * std::f32::consts::TAU;
        let ring = (1.0 - y * y).max(0.0).sqrt();
        Vec3::new(ring * turn.cos(), y, ring * turn.sin())
    }

    /// Where a particle starts and which way it goes, in the space of the shape.
    fn start(&mut self, shape: EmitShape) -> (Vec3, Vec3) {
        match shape {
            EmitShape::Point => (Vec3::ZERO, self.direction()),
            EmitShape::Cone { angle, radius } => {
                let lowest = angle.clamp(0.0, 180.0).to_radians().cos();
                let y = 1.0 - self.unit() * (1.0 - lowest);
                let turn = self.unit() * std::f32::consts::TAU;
                let ring = (1.0 - y * y).max(0.0).sqrt();
                let direction = Vec3::new(ring * turn.cos(), y, ring * turn.sin());
                let around = self.unit() * std::f32::consts::TAU;
                let out = self.unit().sqrt() * radius.max(0.0);
                (
                    Vec3::new(around.cos() * out, 0.0, around.sin() * out),
                    direction,
                )
            }
            EmitShape::Sphere { radius, surface } => {
                let direction = self.direction();
                let out = if surface { 1.0 } else { self.unit().cbrt() };
                (direction * out * radius.max(0.0), direction)
            }
            EmitShape::Box { size } => {
                let at = Vec3::new(self.unit() - 0.5, self.unit() - 0.5, self.unit() - 0.5);
                (at * size, Vec3::Y)
            }
            EmitShape::Circle { radius } => {
                let turn = self.unit() * std::f32::consts::TAU;
                let direction = Vec3::new(turn.cos(), 0.0, turn.sin());
                (direction * radius.max(0.0), direction)
            }
        }
    }

    fn spawn(&mut self, def: &EmitterDef, origin: &Origin, at: Vec3) {
        if self.particles.len() >= def.limit() {
            return;
        }
        let (offset, direction) = self.start(def.shape);
        let (offset, direction) = match def.space {
            EffectSpace::World => (
                at + origin.rotation * (offset * origin.scale),
                origin.rotation * direction,
            ),
            EffectSpace::Local => (offset * origin.scale, direction),
        };
        let speed = def.speed.at(self.unit()) * origin.scale;
        let particle = Particle {
            position: offset,
            velocity: direction * speed,
            age: 0.0,
            life: def.lifetime.at(self.unit()).max(0.01),
            size: def.size.at(self.unit()) * origin.scale,
            rotation: def.rotation.at(self.unit()).to_radians(),
            spin: def.spin.at(self.unit()).to_radians(),
            seed: self.next(),
        };
        self.particles.push(particle);
    }

    /// Seconds after the delay at which nothing new comes any more.
    fn end(def: &EmitterDef) -> f32 {
        let last = def
            .bursts
            .iter()
            .map(|burst| burst.time)
            .fold(0.0, f32::max);
        def.duration.max(last).max(0.0)
    }

    /// Moves what is there, then emits. `rate_scale` thins the emission out.
    pub fn step(&mut self, def: &EmitterDef, origin: &Origin, dt: f32, rate_scale: f32) {
        let dt = dt.clamp(0.0, MAX_STEP);
        let gravity = def.gravity * origin.scale;
        let keep = (1.0 - def.drag * dt).max(0.0);
        let steady = def.speed_over_life.is_constant();
        let pace = def.speed_over_life.sample(0.0);
        let mut index = 0;
        while index < self.particles.len() {
            let particle = &mut self.particles[index];
            particle.age += dt;
            if particle.age >= particle.life {
                self.particles.swap_remove(index);
                continue;
            }
            particle.velocity = (particle.velocity + gravity * dt) * keep;
            let pace = if steady {
                pace
            } else {
                def.speed_over_life.sample(particle.progress())
            };
            particle.position += particle.velocity * pace * dt;
            particle.rotation += particle.spin * dt;
            index += 1;
        }

        let before = self.time - def.delay;
        self.time += dt;
        let now = self.time - def.delay;
        let from = self.last.replace(origin.translation);
        if self.stopped || now <= 0.0 || dt <= 0.0 {
            return;
        }
        let before = before.max(0.0);
        let from = from.unwrap_or(origin.translation);

        // seconds of this step in which the rate runs
        let running = if def.looping {
            now - before
        } else {
            (now.min(def.duration) - before.min(def.duration)).max(0.0)
        };
        self.carry += def.rate.max(0.0) * rate_scale * running;
        let mut count = self.carry.floor();
        self.carry -= count;

        let cycle = def.duration.max(0.05);
        let (start, stop) = if def.looping {
            (before % cycle, now % cycle)
        } else {
            (before, now)
        };
        for index in 0..def.bursts.len() {
            let burst = def.bursts[index];
            let crossed = if stop >= start {
                (start..stop).contains(&burst.time)
            } else {
                burst.time >= start || burst.time < stop
            };
            if crossed {
                let wanted = burst.count.at(self.unit()) * rate_scale;
                count += wanted.round().max(1.0);
            }
        }

        let count = count as usize;
        for index in 0..count {
            // spread along the way the emitter went, or a fast one leaves gaps
            let share = (index + 1) as f32 / count as f32;
            self.spawn(def, origin, from.lerp(origin.translation, share));
        }
    }

    /// Whether nothing is left and nothing will come.
    pub fn done(&self, def: &EmitterDef) -> bool {
        let over = self.stopped || (!def.looping && self.time > def.delay + Self::end(def));
        over && self.particles.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{BurstDef, FloatRange};

    use super::*;

    fn steady() -> EmitterDef {
        EmitterDef {
            rate: 10.0,
            duration: 1.0,
            looping: false,
            lifetime: FloatRange::fixed(5.0),
            speed: FloatRange::fixed(0.0),
            ..Default::default()
        }
    }

    fn run(state: &mut EmitterState, def: &EmitterDef, seconds: f32, steps: usize) {
        for _ in 0..steps {
            state.step(def, &Origin::default(), seconds / steps as f32, 1.0);
        }
    }

    #[test]
    fn the_rate_emits_over_time() {
        let mut state = EmitterState::new(1);
        run(&mut state, &steady(), 1.0, 60);
        assert!((9..=11).contains(&state.particles.len()));
    }

    #[test]
    fn fractional_emission_is_carried() {
        let def = EmitterDef {
            rate: 1.0,
            looping: true,
            ..steady()
        };
        let mut state = EmitterState::new(1);
        // far less than one particle per step
        run(&mut state, &def, 3.5, 350);
        assert_eq!(state.particles.len(), 3);
    }

    #[test]
    fn bursts_fire_once() {
        let def = EmitterDef {
            rate: 0.0,
            bursts: vec![BurstDef {
                time: 0.0,
                count: FloatRange::fixed(7.0),
            }],
            ..steady()
        };
        let mut state = EmitterState::new(1);
        run(&mut state, &def, 0.9, 90);
        assert_eq!(state.particles.len(), 7);
    }

    #[test]
    fn particles_die_after_their_life() {
        let def = EmitterDef {
            lifetime: FloatRange::fixed(0.5),
            ..steady()
        };
        let mut state = EmitterState::new(1);
        run(&mut state, &def, 1.0, 60);
        assert!(!state.particles.is_empty());
        run(&mut state, &def, 0.6, 36);
        assert!(state.particles.is_empty());
    }

    #[test]
    fn the_limit_is_respected() {
        let def = EmitterDef {
            rate: 1000.0,
            max_particles: 20,
            ..steady()
        };
        let mut state = EmitterState::new(1);
        run(&mut state, &def, 1.0, 60);
        assert_eq!(state.particles.len(), 20);
    }

    #[test]
    fn gravity_accelerates() {
        let def = EmitterDef {
            rate: 0.0,
            bursts: vec![BurstDef {
                time: 0.0,
                count: FloatRange::fixed(1.0),
            }],
            gravity: Vec3::new(0.0, -10.0, 0.0),
            ..steady()
        };
        let mut state = EmitterState::new(1);
        run(&mut state, &def, 1.0, 100);
        let particle = state.particles[0];
        assert!((particle.velocity.y + 10.0).abs() < 0.2);
        assert!((particle.position.y + 5.0).abs() < 0.2);
    }

    #[test]
    fn a_finished_emitter_is_done() {
        let def = EmitterDef {
            lifetime: FloatRange::fixed(0.5),
            ..steady()
        };
        let mut state = EmitterState::new(1);
        run(&mut state, &def, 1.0, 60);
        assert!(!state.done(&def));
        run(&mut state, &def, 0.6, 36);
        assert!(state.done(&def));
    }

    #[test]
    fn a_looping_emitter_never_finishes() {
        let def = EmitterDef {
            looping: true,
            lifetime: FloatRange::fixed(0.5),
            ..steady()
        };
        let mut state = EmitterState::new(1);
        run(&mut state, &def, 5.0, 300);
        assert!(!state.done(&def));
        assert!(!state.particles.is_empty());
        // until it is told to stop
        state.stopped = true;
        run(&mut state, &def, 0.6, 36);
        assert!(state.done(&def));
    }

    #[test]
    fn long_frames_are_clamped() {
        let def = EmitterDef {
            rate: 0.0,
            bursts: vec![BurstDef {
                time: 0.0,
                count: FloatRange::fixed(1.0),
            }],
            speed: FloatRange::fixed(1.0),
            shape: EmitShape::Box { size: Vec3::ZERO },
            ..steady()
        };
        let mut state = EmitterState::new(1);
        state.step(&def, &Origin::default(), 0.01, 1.0);
        state.step(&def, &Origin::default(), 30.0, 1.0);
        assert_eq!(state.particles.len(), 1);
        assert!(state.particles[0].position.y <= MAX_STEP + 0.001);
    }

    #[test]
    fn the_same_seed_gives_the_same_effect() {
        let def = EmitterDef {
            looping: true,
            ..Default::default()
        };
        let (mut one, mut other) = (EmitterState::new(42), EmitterState::new(42));
        run(&mut one, &def, 2.0, 120);
        run(&mut other, &def, 2.0, 120);
        assert_eq!(one.particles, other.particles);
        let mut third = EmitterState::new(43);
        run(&mut third, &def, 2.0, 120);
        assert_ne!(one.particles, third.particles);
    }

    #[test]
    fn a_moving_emitter_leaves_no_gaps() {
        let def = EmitterDef {
            rate: 100.0,
            looping: true,
            shape: EmitShape::Box { size: Vec3::ZERO },
            ..steady()
        };
        let mut state = EmitterState::new(1);
        state.step(&def, &Origin::default(), 0.1, 1.0);
        let moved = Origin {
            translation: Vec3::X * 10.0,
            ..Default::default()
        };
        state.particles.clear();
        state.step(&def, &moved, 0.1, 1.0);
        let mut along: Vec<f32> = state.particles.iter().map(|p| p.position.x).collect();
        along.sort_by(f32::total_cmp);
        assert!(along.windows(2).all(|pair| pair[1] - pair[0] < 1.5));
        assert!(along[0] < 2.0 && along[along.len() - 1] > 9.0);
    }
}
