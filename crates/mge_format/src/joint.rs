//! What holds two bodies together.

use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::EntityId;

/// How the two bodies of a joint may still move against each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum JointKind {
    /// Not at all, as if they were one.
    #[default]
    Fixed,
    /// They turn around the axis, like a door.
    Hinge,
    /// They turn every way around the anchor, like a shoulder.
    Ball,
    /// They slide along the axis, like a drawer.
    Slider,
    /// The anchors keep their distance, like on a rope or a rod.
    Distance,
}

impl JointKind {
    pub const ALL: [JointKind; 5] = [
        JointKind::Fixed,
        JointKind::Hinge,
        JointKind::Ball,
        JointKind::Slider,
        JointKind::Distance,
    ];

    pub fn label(self) -> &'static str {
        match self {
            JointKind::Fixed => "Fixed",
            JointKind::Hinge => "Hinge",
            JointKind::Ball => "Ball",
            JointKind::Slider => "Slider",
            JointKind::Distance => "Distance",
        }
    }

    /// Whether the axis means something.
    pub fn has_axis(self) -> bool {
        matches!(self, JointKind::Hinge | JointKind::Ball | JointKind::Slider)
    }

    /// Whether a motor can drive it.
    pub fn has_motor(self) -> bool {
        matches!(self, JointKind::Hinge | JointKind::Slider)
    }
}

/// Turns a hinge or pushes a slider by itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JointMotorDef {
    /// Degrees a second for a hinge, metres a second for a slider.
    pub speed: f32,
    /// The most it pushes with, newton metres for a hinge, newton for a slider.
    pub strength: f32,
}

impl Default for JointMotorDef {
    fn default() -> Self {
        Self {
            speed: 90.0,
            strength: 100.0,
        }
    }
}

/// Joins the body of the entity to another body, or to where it stands.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JointDef {
    /// The entity with the other body. Without one the body hangs on the
    /// world, at the place the anchor has when the game starts.
    pub other: Option<EntityId>,
    pub kind: JointKind,
    /// Where the bodies are joined, in the space of this entity.
    pub anchor: Vec3,
    /// What a hinge turns around, a slider slides along and a ball twists
    /// around, in the space of this entity.
    pub axis: Vec3,
    /// How far it may go, from the pose the game starts with: degrees of a
    /// hinge, metres of a slider, the shortest and the longest distance.
    pub limits: Option<[f32; 2]>,
    /// Degrees a ball may swing away from its axis.
    pub swing: Option<f32>,
    /// Degrees a ball may twist around its axis, to either side.
    pub twist: Option<f32>,
    pub motor: Option<JointMotorDef>,
    /// 0 is stiff, more gives way like a spring.
    pub softness: f32,
    /// Whether the two bodies still collide with each other.
    pub collide: bool,
    /// Newton at which it breaks, 0 for never.
    pub breaks_at: f32,
}

impl Default for JointDef {
    fn default() -> Self {
        Self {
            other: None,
            kind: JointKind::Fixed,
            anchor: Vec3::ZERO,
            axis: Vec3::Y,
            limits: None,
            swing: None,
            twist: None,
            motor: None,
            softness: 0.0,
            collide: false,
            breaks_at: 0.0,
        }
    }
}

impl JointDef {
    /// The limits in order, whatever order they were written in.
    pub fn span(&self) -> Option<(f32, f32)> {
        self.limits.map(|[a, b]| (a.min(b), a.max(b)))
    }
}
