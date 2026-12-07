//! Water: surfaces placed in a map and the sea around it.

use bevy_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Rgba};

/// The outline of a water surface, flat in the space of its entity.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum WaterShape {
    /// Along x and z, in metres.
    Rect {
        size: Vec2,
    },
    Circle {
        radius: f32,
    },
}

impl Default for WaterShape {
    fn default() -> Self {
        Self::Rect {
            size: Vec2::splat(20.0),
        }
    }
}

impl WaterShape {
    /// Whether a point of the surface's own space lies on it.
    pub fn holds(&self, x: f32, z: f32) -> bool {
        match *self {
            Self::Rect { size } => x.abs() <= size.x * 0.5 && z.abs() <= size.y * 0.5,
            Self::Circle { radius } => x * x + z * z <= radius * radius,
        }
    }

    /// Half of its extent along x and z.
    pub fn reach(&self) -> Vec2 {
        match *self {
            Self::Rect { size } => size * 0.5,
            Self::Circle { radius } => Vec2::splat(radius),
        }
    }
}

/// What water looks like.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaterLook {
    /// Colour at the shore, its alpha is how much it covers.
    pub shallow: Rgba,
    pub deep: Rgba,
    /// Depth in metres at which `deep` is reached.
    pub depth_range: f32,
    pub roughness: f32,
    /// Metres one tile of the waves spans.
    pub wave_scale: f32,
    pub wave_strength: f32,
    /// Metres per second.
    pub wave_speed: f32,
    /// Where the waves run to, in degrees around y.
    pub wave_direction: f32,
    /// How far the surface rises and sinks, in metres.
    pub bob_height: f32,
    /// Metres of foam from the shore, zero for none.
    pub foam_width: f32,
    pub foam_color: Rgba,
    /// Metres over which the water fades in where it meets the ground.
    pub edge_fade: f32,
    /// Own normal map, none uses the built-in waves.
    pub normal_map: Option<AssetRef>,
}

impl Default for WaterLook {
    fn default() -> Self {
        Self {
            shallow: Rgba([0.25, 0.75, 0.75, 0.55]),
            deep: Rgba([0.02, 0.18, 0.32, 0.95]),
            depth_range: 4.0,
            roughness: 0.08,
            wave_scale: 6.0,
            wave_strength: 0.35,
            wave_speed: 0.4,
            wave_direction: 0.0,
            bob_height: 0.03,
            foam_width: 0.4,
            foam_color: Rgba::WHITE,
            edge_fade: 0.15,
            normal_map: None,
        }
    }
}

/// A flat water surface.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WaterDef {
    pub shape: WaterShape,
    pub look: WaterLook,
}

/// Water at one height all around a map.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeaDef {
    pub level: f32,
    pub look: WaterLook,
}
