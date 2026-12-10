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

/// Makes the camera on the same entity of a 2d map follow another entity,
/// and draw its pixels whole.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct Follow2dDef {
    #[reflect(ignore)]
    pub target: Option<EntityId>,
    /// Where the camera looks, from the target.
    #[reflect(@crate::inspect::Speed(0.05))]
    pub offset: bevy_math::Vec2,
    /// Half the size of the box around the middle of the view the target
    /// moves in before the camera moves.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Label("dead zone"))]
    pub dead_zone: bevy_math::Vec2,
    /// Seconds the camera lags behind, 0 for none.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.01))]
    pub smoothing: f32,
    /// Keeps the view inside `low` and `high`.
    pub bounded: bool,
    /// Lower left corner of the area the view stays in.
    pub low: bevy_math::Vec2,
    /// Upper right corner of the area the view stays in.
    pub high: bevy_math::Vec2,
    /// Pixels of the pictures in a world unit. More than 0 draws every pixel
    /// as a whole number of screen pixels and puts the camera on the pixel
    /// grid, so pixel art does not shimmer.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(1.0), @crate::inspect::Label("pixels per unit"))]
    pub pixels_per_unit: f32,
}

impl Default for Follow2dDef {
    fn default() -> Self {
        Self {
            target: None,
            offset: bevy_math::Vec2::ZERO,
            dead_zone: bevy_math::Vec2::new(1.0, 0.5),
            smoothing: 0.1,
            bounded: false,
            low: bevy_math::Vec2::splat(-50.0),
            high: bevy_math::Vec2::splat(50.0),
            pixels_per_unit: 0.0,
        }
    }
}

impl Follow2dDef {
    /// Where the middle of the view goes when the target is at `target` and
    /// the view was at `now`: only as far as the dead zone asks.
    pub fn aim(&self, now: bevy_math::Vec2, target: bevy_math::Vec2) -> bevy_math::Vec2 {
        let wanted = target + self.offset;
        let zone = self.dead_zone.max(bevy_math::Vec2::ZERO);
        now + (wanted - now) - (wanted - now).clamp(-zone, zone)
    }

    /// Keeps a view of `size` world units around `centre` inside the bounds.
    /// A view larger than the bounds stays in their middle.
    pub fn bound(&self, centre: bevy_math::Vec2, size: bevy_math::Vec2) -> bevy_math::Vec2 {
        if !self.bounded {
            return centre;
        }
        let (low, high) = (self.low.min(self.high), self.low.max(self.high));
        let half = size * 0.5;
        let middle = (low + high) * 0.5;
        let fits = (high - low).cmpge(size);
        let clamped = centre.clamp(low + half.min(high - low), (high - half).max(low));
        bevy_math::Vec2::select(fits, clamped, middle)
    }

    /// Screen pixels a pixel of the pictures takes: the largest whole number
    /// that still shows `height` world units on `screen` pixels, at least 1.
    pub fn zoom(&self, height: f32, screen: f32) -> f32 {
        if self.pixels_per_unit <= 0.0 || height <= 0.0 {
            return 1.0;
        }
        (screen / (height * self.pixels_per_unit)).floor().max(1.0)
    }

    /// `point` on the grid of the screen pixels, when a pixel of the pictures
    /// takes `zoom` of them.
    pub fn snap(&self, point: bevy_math::Vec2, zoom: f32) -> bevy_math::Vec2 {
        if self.pixels_per_unit <= 0.0 {
            return point;
        }
        let grid = self.pixels_per_unit * zoom.max(1.0);
        (point * grid).round() / grid
    }
}

#[cfg(test)]
mod follow2d_tests {
    use super::*;
    use bevy_math::Vec2;

    #[test]
    fn the_view_moves_only_out_of_the_dead_zone() {
        let def = Follow2dDef {
            dead_zone: Vec2::new(1.0, 0.5),
            ..Default::default()
        };
        assert_eq!(def.aim(Vec2::ZERO, Vec2::new(0.8, 0.2)), Vec2::ZERO);
        assert_eq!(
            def.aim(Vec2::ZERO, Vec2::new(3.0, -2.0)),
            Vec2::new(2.0, -1.5)
        );
    }

    #[test]
    fn bounds_hold_the_view_and_centre_a_larger_one() {
        let def = Follow2dDef {
            bounded: true,
            low: Vec2::ZERO,
            high: Vec2::new(20.0, 4.0),
            ..Default::default()
        };
        let size = Vec2::new(8.0, 6.0);
        // x is held at the edge, y is larger than the bounds
        assert_eq!(def.bound(Vec2::new(-5.0, 9.0), size), Vec2::new(4.0, 2.0));
        assert_eq!(def.bound(Vec2::new(10.0, 0.0), size), Vec2::new(10.0, 2.0));
    }

    #[test]
    fn pixels_stay_whole() {
        let def = Follow2dDef {
            pixels_per_unit: 16.0,
            ..Default::default()
        };
        // 10 units of 16 pixels on 720 screen pixels: 4 screen pixels a pixel
        assert_eq!(def.zoom(10.0, 720.0), 4.0);
        assert_eq!(def.zoom(100.0, 720.0), 1.0);
        assert_eq!(
            def.snap(Vec2::new(0.04, 1.0), 1.0),
            Vec2::new(1.0 / 16.0, 1.0)
        );
        assert_eq!(
            def.snap(Vec2::new(0.04, 1.0), 4.0),
            Vec2::new(3.0 / 64.0, 1.0)
        );
    }
}
