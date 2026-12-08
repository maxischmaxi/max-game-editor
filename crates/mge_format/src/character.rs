//! A body that walks the world, and the camera that follows it.

use serde::{Deserialize, Serialize};

use crate::{CollisionLayersDef, EntityId};

/// A capsule that walks, jumps and slides along what is in its way. The
/// entity sits at its feet. Angles are in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CharacterControllerDef {
    pub radius: f32,
    /// From the feet to the top of the head.
    pub height: f32,
    /// Metres a second.
    pub speed: f32,
    pub sprint_speed: f32,
    /// Seconds from standing to full speed.
    pub acceleration_time: f32,
    /// How much of the acceleration is left in the air, 0 to 1.
    pub air_control: f32,
    /// How high a jump gets, 0 for none.
    pub jump_height: f32,
    pub gravity_scale: f32,
    /// Steeper ground is slid down.
    pub max_slope: f32,
    /// Ledges up to this height are walked onto.
    pub step_height: f32,
    /// Degrees a second the body turns to where it walks, 0 leaves the
    /// facing to the game.
    pub turn_speed: f32,
    /// How hard dynamic bodies in the way are pushed, 0 for not at all.
    pub push_force: f32,
    pub layers: CollisionLayersDef,
}

impl Default for CharacterControllerDef {
    fn default() -> Self {
        Self {
            radius: 0.35,
            height: 1.8,
            speed: 5.0,
            sprint_speed: 8.0,
            acceleration_time: 0.08,
            air_control: 0.3,
            jump_height: 1.2,
            gravity_scale: 1.0,
            max_slope: 45.0,
            step_height: 0.3,
            turn_speed: 720.0,
            push_force: 0.0,
            layers: CollisionLayersDef::default(),
        }
    }
}

impl CharacterControllerDef {
    /// The height the capsule really has: never less than a ball.
    pub fn capsule_height(&self) -> f32 {
        self.height.max(self.radius * 2.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FollowMode {
    /// Turns around the target as the player looks.
    #[default]
    Orbit,
    /// Looks down at the target from a fixed angle.
    TopDown,
    /// Keeps its angles, only follows.
    Fixed,
    /// Sits at the height of the eyes and looks where the player looks.
    FirstPerson,
    /// An orbit close behind the target, moved to the side by `side`.
    Shoulder,
}

impl FollowMode {
    /// The player turns the camera.
    pub fn turns(self) -> bool {
        matches!(self, Self::Orbit | Self::FirstPerson | Self::Shoulder)
    }
}

/// Makes the camera on the same entity follow another entity. Angles are
/// in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FollowCameraDef {
    pub target: Option<EntityId>,
    pub mode: FollowMode,
    pub distance: f32,
    /// How far above the target's origin the camera looks.
    pub height: f32,
    /// Looking down is positive.
    pub pitch: f32,
    pub yaw: f32,
    pub min_pitch: f32,
    pub max_pitch: f32,
    /// Seconds the camera lags behind the target, 0 for none.
    pub smoothing: f32,
    /// Comes closer rather than looking through a wall.
    pub collide: bool,
    /// Metres to the right of the target for a shoulder camera, less than
    /// zero is the left shoulder.
    pub side: f32,
}

impl Default for FollowCameraDef {
    fn default() -> Self {
        Self {
            target: None,
            mode: FollowMode::Orbit,
            distance: 6.0,
            height: 1.6,
            pitch: 15.0,
            yaw: 0.0,
            min_pitch: -30.0,
            max_pitch: 75.0,
            smoothing: 0.12,
            collide: true,
            side: 0.5,
        }
    }
}

impl FollowCameraDef {
    /// The pitch a camera freshly set to `mode` starts with.
    pub fn pitch_of(mode: FollowMode) -> f32 {
        match mode {
            FollowMode::TopDown => 55.0,
            FollowMode::Orbit | FollowMode::Fixed => 15.0,
            FollowMode::FirstPerson => 0.0,
            FollowMode::Shoulder => 10.0,
        }
    }
}
