//! Bodies that drive on wheels.
//!
//! A [`Vehicle`] makes the rigid body of its entity a car. Its wheels are not
//! bodies: under each the ground is felt for, a spring carries the body there
//! and a tyre pushes it along and holds it against sliding. The game steers it
//! through the [`VehicleIntent`] of the entity:
//!
//! ```ignore
//! fn drive(actions: Res<Actions>, mut cars: Query<&mut VehicleIntent, With<Player>>) {
//!     let stick = actions.stick("move");
//!     for mut car in &mut cars {
//!         car.throttle = stick.y;
//!         car.steer = stick.x;
//!         car.handbrake = actions.pressed("jump");
//!     }
//! }
//! ```

// without the physics nothing drives, the parts wait for it
#![cfg_attr(not(feature = "avian3d"), allow(dead_code))]

use bevy::prelude::*;
pub use mge_format::{VehicleDef, WheelDef};

/// What the driver wants. It stays until it is changed.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct VehicleIntent {
    /// 1 is full ahead, -1 full back. Against the way it rolls it brakes first.
    pub throttle: f32,
    /// -1 is full left, 1 full right.
    pub steer: f32,
    /// 0 to 1.
    pub brake: f32,
    pub handbrake: bool,
}

/// How a wheel stands at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WheelState {
    /// It touches the ground.
    pub grounded: bool,
    /// Metres it hangs below its place, above it when negative.
    pub drop: f32,
    /// Newton it carries.
    pub load: f32,
    /// Radians it has rolled.
    pub roll: f32,
    /// Metres a second it slides over the ground, sideways.
    pub slip: f32,
    /// What it stands on.
    pub ground: Option<Entity>,
}

/// Makes the rigid body of the entity drive on wheels.
#[derive(Component, Debug, Clone)]
#[require(Transform, VehicleIntent)]
pub struct Vehicle {
    pub def: VehicleDef,
    /// The entities that show the wheels, as many as there are wheels. Found
    /// from the definition, or set by the game.
    pub visuals: Vec<Option<Entity>>,
    linked: bool,
    /// How the visuals were turned before the vehicle moved them.
    rest: Vec<Option<Quat>>,
    wheels: Vec<WheelState>,
    /// -1 to 1, where the steering is now.
    steer: f32,
    /// Metres a second ahead, backwards when negative.
    speed: f32,
}

impl Vehicle {
    pub fn new(def: VehicleDef) -> Self {
        let count = def.wheels.len();
        Self {
            def,
            visuals: vec![None; count],
            linked: false,
            rest: vec![None; count],
            wheels: vec![WheelState::default(); count],
            steer: 0.0,
            speed: 0.0,
        }
    }

    /// Shows the wheels with these entities, whatever the definition names.
    pub fn with_visuals(mut self, visuals: Vec<Option<Entity>>) -> Self {
        self.visuals = visuals;
        self.visuals.resize(self.def.wheels.len(), None);
        self.linked = true;
        self
    }

    /// One state for each wheel of the definition.
    pub fn wheels(&self) -> &[WheelState] {
        &self.wheels
    }

    /// Metres a second ahead, backwards when negative.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// -1 to 1, where the steering is now.
    pub fn steering(&self) -> f32 {
        self.steer
    }

    /// How many wheels touch the ground.
    pub fn grounded(&self) -> usize {
        self.wheels.iter().filter(|wheel| wheel.grounded).count()
    }
}

/// How far the steering wheels are turned, in radians to the left.
fn steer_turn(def: &VehicleDef, steer: f32) -> f32 {
    -steer * def.steer_angle.to_radians()
}

/// How much of the steering is left at `speed`.
fn steer_left(def: &VehicleDef, speed: f32) -> f32 {
    let fast = (speed.abs() / def.top_speed.max(0.1)).clamp(0.0, 1.0);
    1.0 + (def.steer_at_speed.clamp(0.0, 1.0) - 1.0) * fast
}

/// Newton the engine gives at `throttle` when the vehicle rolls at `speed`
/// ahead, negative for backwards. Nothing when the driver wants the other
/// way than it rolls: then it brakes.
fn engine_push(def: &VehicleDef, throttle: f32, speed: f32) -> f32 {
    let throttle = throttle.clamp(-1.0, 1.0);
    if throttle == 0.0 || braking(throttle, speed) {
        return 0.0;
    }
    let top = if throttle > 0.0 {
        def.top_speed
    } else {
        def.reverse_speed
    };
    let left = 1.0 - (speed * throttle.signum() / top.max(0.1)).clamp(0.0, 1.0);
    throttle * def.engine.max(0.0) * left
}

/// Whether the throttle is against the way the vehicle rolls.
fn braking(throttle: f32, speed: f32) -> bool {
    throttle * speed < 0.0 && speed.abs() > ROLLING
}

/// Metres a second below which a vehicle counts as standing.
const ROLLING: f32 = 0.5;
/// How much of the sideways slide a tyre takes away in a step.
const HOLD: f32 = 0.6;
/// Newton a tyre holds with for each newton it carries, at a grip of 1.
const FRICTION: f32 = 1.4;
/// Part of its speed a vehicle loses in a second to its rolling wheels.
const ROLL_LOSS: f32 = 0.06;
/// The most a spring pushes with, in times of what the wheel carries at rest.
const SPRING_LIMIT: f32 = 6.0;

#[cfg(feature = "avian3d")]
mod physics {
    use avian3d::prelude::*;

    use super::*;
    use crate::cast::{CastFilter, Casts};
    use crate::game::MgeIndex;

    /// Finds the entities that show the wheels.
    pub(super) fn link(
        mut vehicles: Query<(Entity, &mut Vehicle)>,
        parents: Query<&ChildOf>,
        indexes: Query<&MgeIndex>,
    ) {
        for (entity, mut vehicle) in &mut vehicles {
            if vehicle.linked {
                continue;
            }
            let vehicle = &mut *vehicle;
            vehicle.linked = true;
            let index = (std::iter::once(entity).chain(parents.iter_ancestors(entity)))
                .find_map(|above| indexes.get(above).ok());
            for (visual, wheel) in vehicle.visuals.iter_mut().zip(&vehicle.def.wheels) {
                *visual =
                    (wheel.visual).and_then(|wanted| index.and_then(|index| index.get(wanted)));
            }
        }
    }

    /// Carries the bodies on their springs and drives them.
    #[allow(clippy::type_complexity)]
    /// Pushes the body, and only keeps it awake when it is driven.
    fn shove(
        forces: &mut avian3d::dynamics::rigid_body::forces::ForcesItem,
        wakes: bool,
        force: Vec3,
        at: Vec3,
    ) {
        if wakes {
            forces.apply_force_at_point(force, at);
        } else {
            forces.non_waking().apply_force_at_point(force, at);
        }
    }

    pub(super) fn drive(
        time: Res<Time>,
        gravity: Option<Res<Gravity>>,
        casts: Option<Casts>,
        mut vehicles: Query<(
            Entity,
            &mut Vehicle,
            &VehicleIntent,
            &ComputedMass,
            &ComputedCenterOfMass,
            Option<&GravityScale>,
            Has<Sleeping>,
            Forces,
        )>,
    ) {
        // without the physics there is nothing to drive
        let (Some(casts), Some(gravity)) = (casts, gravity) else {
            return;
        };
        let step = time.delta_secs();
        if step <= 0.0 {
            return;
        }
        for (entity, mut vehicle, intent, mass, centre, scale, asleep, mut forces) in &mut vehicles
        {
            let vehicle = &mut *vehicle;
            let def = &vehicle.def;
            let count = def.wheels.len();
            vehicle.wheels.resize(count, WheelState::default());
            // one that nobody drives may fall asleep, and then costs nothing
            let wakes = intent.throttle != 0.0 || intent.steer != 0.0;
            if count == 0 || (asleep && !wakes) {
                continue;
            }
            let origin = forces.position();
            let turn = forces.rotation();
            let up = turn * Vec3::Y;
            let ahead = turn * Vec3::NEG_Z;
            let speed = forces.linear_velocity().dot(ahead);
            vehicle.speed = speed;

            // the steering follows the hand
            let wanted = intent.steer.clamp(-1.0, 1.0) * steer_left(def, speed);
            let reach = step / def.steer_time.max(0.01);
            vehicle.steer += (wanted - vehicle.steer).clamp(-reach, reach);

            let share = mass.value() / count as f32;
            let weight = share * gravity.0.length() * scale.map_or(1.0, |scale| scale.0);
            let rate = std::f32::consts::TAU * def.spring.max(0.1);
            let stiffness = share * rate * rate;
            let damping = 2.0 * def.damping.max(0.0) * share * rate;
            let travel = def.travel.max(0.01);
            let driven = def
                .wheels
                .iter()
                .filter(|wheel| wheel.drives)
                .count()
                .max(1);
            let push = engine_push(def, intent.throttle, speed) / driven as f32;
            let parked = def.parks && intent.throttle == 0.0 && speed.abs() < ROLLING;
            let foot = if braking(intent.throttle, speed) {
                intent.throttle.abs().max(intent.brake)
            } else {
                intent.brake
            };
            let foot = if parked { 1.0 } else { foot.clamp(0.0, 1.0) };
            let brake = foot * def.brake.max(0.0) / count as f32;
            let mass_point = origin + turn * centre.0;
            let filter = CastFilter::ignoring(entity);

            for (wheel, state) in def.wheels.iter().zip(&mut vehicle.wheels) {
                let radius = wheel.radius.max(0.01);
                let top = origin + turn * wheel.place + up * travel;
                let down = Dir3::new(-up).unwrap_or(Dir3::NEG_Y);
                let hit = casts.raycast(top, down, travel * 2.0 + radius, &filter);
                let turned = if wheel.steers {
                    Quat::from_rotation_y(steer_turn(def, vehicle.steer))
                } else {
                    Quat::IDENTITY
                };
                let Some(hit) = hit else {
                    *state = WheelState {
                        drop: travel,
                        roll: state.roll + speed / radius * step,
                        ..default()
                    };
                    continue;
                };
                let drop = hit.distance - radius - travel;
                let normal = hit.normal;
                let moves = forces.velocity_at_point(hit.point);

                // the spring carries what rests on the wheel when it is at its place
                let sinks = -moves.dot(normal);
                let load =
                    (weight - stiffness * drop + damping * sinks).clamp(0.0, weight * SPRING_LIMIT);
                shove(&mut forces, wakes, normal * load, hit.point);

                // the tyre, along the ground
                let along = (turn * turned * Vec3::NEG_Z)
                    .reject_from(normal)
                    .normalize_or_zero();
                let across = along.cross(normal);
                let rolls = moves.dot(along);
                let slides = moves.dot(across);
                let stops = share / step;
                let mut forward = if wheel.drives { push } else { 0.0 };
                let held = if wheel.handbrake && intent.handbrake {
                    def.brake.max(0.0) / count as f32
                } else {
                    brake
                };
                forward -= (rolls * stops).clamp(-held, held);
                forward -= rolls * share * ROLL_LOSS;
                let sideways = -slides * stops * HOLD;
                let most = load * FRICTION * def.grip.max(0.0);
                let wants = Vec2::new(forward, sideways);
                let gets = wants.clamp_length_max(most);
                shove(&mut forces, wakes, along * gets.x, hit.point);
                // lifted towards the height of the mass, so that it leans less
                let lift = (mass_point - hit.point).dot(up) * (1.0 - def.roll.clamp(0.0, 1.0));
                shove(&mut forces, wakes, across * gets.y, hit.point + up * lift);

                let locked = wheel.handbrake && intent.handbrake;
                *state = WheelState {
                    grounded: true,
                    drop,
                    load,
                    roll: if locked {
                        state.roll
                    } else {
                        state.roll + rolls / radius * step
                    },
                    slip: if wants.length() > most { slides } else { 0.0 },
                    ground: Some(hit.body),
                };
            }
        }
    }

    /// Moves what shows the wheels.
    pub(super) fn show(
        time: Res<Time>,
        mut vehicles: Query<(Entity, &mut Vehicle)>,
        mut visuals: Query<(&mut Transform, Option<&ChildOf>)>,
    ) {
        // the drop of a wheel jumps on rough ground, what shows it follows softly
        let follow = (time.delta_secs() * 30.0).min(1.0);
        for (entity, mut vehicle) in &mut vehicles {
            let vehicle = &mut *vehicle;
            let count = vehicle.def.wheels.len();
            vehicle.rest.resize(count, None);
            let wheels = vehicle.def.wheels.iter().zip(&vehicle.wheels);
            for ((wheel, state), (visual, rest)) in
                wheels.zip(vehicle.visuals.iter().zip(&mut vehicle.rest))
            {
                let Some((mut transform, parent)) =
                    visual.and_then(|visual| visuals.get_mut(visual).ok())
                else {
                    continue;
                };
                let rest = *rest.get_or_insert(transform.rotation);
                let turned = if wheel.steers {
                    Quat::from_rotation_y(steer_turn(&vehicle.def, vehicle.steer))
                } else {
                    Quat::IDENTITY
                };
                transform.rotation = turned * Quat::from_rotation_x(-state.roll) * rest;
                // only a child of the vehicle itself is in its space
                if parent.is_some_and(|parent| parent.parent() == entity) {
                    let place = wheel.place - Vec3::Y * state.drop;
                    transform.translation = transform.translation.lerp(place, follow);
                }
            }
        }
    }

    pub(super) fn plugin(app: &mut App) {
        app.add_systems(FixedUpdate, (link, drive).chain().in_set(VehicleTick))
            .add_systems(Update, show);
    }
}

/// When the vehicles are carried and driven.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VehicleTick;

pub(crate) fn plugin(app: &mut App) {
    #[cfg(feature = "avian3d")]
    physics::plugin(app);
    let _ = (app, HOLD, FRICTION, ROLL_LOSS, SPRING_LIMIT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_gives_nothing_at_top_speed_and_brakes_against_the_roll() {
        let def = VehicleDef::default();
        assert_eq!(engine_push(&def, 1.0, 0.0), def.engine);
        assert!(engine_push(&def, 1.0, def.top_speed * 0.5) < def.engine * 0.6);
        assert_eq!(engine_push(&def, 1.0, def.top_speed), 0.0);
        assert_eq!(engine_push(&def, -1.0, 0.0), -def.engine);
        assert_eq!(engine_push(&def, -1.0, -def.reverse_speed), 0.0);
        // back while it rolls ahead is the brake
        assert_eq!(engine_push(&def, -1.0, 10.0), 0.0);
        assert!(braking(-1.0, 10.0) && !braking(-1.0, 0.2) && !braking(1.0, 10.0));
    }

    #[test]
    fn less_of_the_steering_is_left_when_it_is_fast() {
        let def = VehicleDef::default();
        assert_eq!(steer_left(&def, 0.0), 1.0);
        assert!((steer_left(&def, def.top_speed) - def.steer_at_speed).abs() < 1e-6);
        assert!(
            steer_turn(&def, 1.0) < 0.0,
            "right is a turn the other way around up"
        );
    }

    #[test]
    fn a_car_has_wheels_at_its_corners() {
        let car = VehicleDef::car(2.0, 2.6, 0.25, 0.35);
        assert_eq!(car.wheels.len(), 4);
        assert!(car.wheels[0].steers && !car.wheels[0].drives);
        assert!(car.wheels[3].drives && !car.wheels[3].steers);
        assert_eq!(car.wheels[1].place, Vec3::new(1.0, -0.25, -1.3));
    }
}
