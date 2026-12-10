//! A body that drives on wheels.

use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::EntityId;

/// One wheel of a vehicle. It is not a body of its own: the vehicle feels
/// for the ground below where the wheel hangs and is carried by a spring.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WheelDef {
    /// Where the wheel hangs when its spring is at rest, in the space of the vehicle.
    pub place: Vec3,
    pub radius: f32,
    /// Turns with the steering.
    pub steers: bool,
    /// Is driven by the engine.
    pub drives: bool,
    /// Is held by the handbrake.
    pub handbrake: bool,
    /// The entity that shows the wheel, a child of the vehicle. It is moved
    /// with the spring, turned with the steering and rolled.
    pub visual: Option<EntityId>,
}

impl Default for WheelDef {
    fn default() -> Self {
        Self {
            place: Vec3::ZERO,
            radius: 0.35,
            steers: false,
            drives: true,
            handbrake: false,
            visual: None,
        }
    }
}

/// Makes the rigid body of the entity a vehicle. Forward is -z, up is +y.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VehicleDef {
    pub wheels: Vec<WheelDef>,
    /// Metres a wheel moves up and down from its place, to either side.
    pub travel: f32,
    /// How often a second the body bounces on its springs. Soft at 1, hard at 4.
    pub spring: f32,
    /// How fast the bouncing dies away: 0 never, 1 at once without swinging.
    pub damping: f32,
    /// Newton the engine pushes with, shared by the driven wheels.
    pub engine: f32,
    /// Metres a second at which the engine has nothing left to give.
    pub top_speed: f32,
    /// Top speed backwards.
    pub reverse_speed: f32,
    /// Newton the brakes hold with, shared by all wheels.
    pub brake: f32,
    /// Degrees the steering wheels turn at most.
    pub steer_angle: f32,
    /// How much of the steering is left at top speed, 0 to 1.
    pub steer_at_speed: f32,
    /// Seconds from straight ahead to full lock.
    pub steer_time: f32,
    /// How hard the tyres hold against sliding sideways, 1 is dry road.
    pub grip: f32,
    /// How much of the sideways push leans the body, 0 to 1. Less keeps it upright.
    pub roll: f32,
    /// Brakes by itself when nobody steers it.
    pub parks: bool,
}

impl Default for VehicleDef {
    fn default() -> Self {
        Self {
            wheels: Vec::new(),
            travel: 0.15,
            spring: 2.0,
            damping: 0.5,
            engine: 6000.0,
            top_speed: 30.0,
            reverse_speed: 8.0,
            brake: 10_000.0,
            steer_angle: 32.0,
            steer_at_speed: 0.35,
            steer_time: 0.25,
            grip: 1.0,
            roll: 0.6,
            parks: true,
        }
    }
}

impl VehicleDef {
    /// Four wheels at the corners of a box `width` wide and `length` long,
    /// `below` under the origin: the front ones steer, the rear ones drive.
    pub fn car(width: f32, length: f32, below: f32, radius: f32) -> Self {
        let wheel = |x: f32, z: f32| WheelDef {
            place: Vec3::new(x * width * 0.5, -below, z * length * 0.5),
            radius,
            steers: z < 0.0,
            drives: z > 0.0,
            handbrake: z > 0.0,
            visual: None,
        };
        Self {
            wheels: vec![
                wheel(-1.0, -1.0),
                wheel(1.0, -1.0),
                wheel(-1.0, 1.0),
                wheel(1.0, 1.0),
            ],
            ..Self::default()
        }
    }
}
