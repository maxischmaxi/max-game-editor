//! Decals: images projected onto what lies under them.

use bevy_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Rgba};

/// How a decal mixes with the surface under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DecalBlend {
    #[default]
    Alpha,
    Multiply,
    Additive,
}

/// An image projected along the local -Y of its entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecalDef {
    pub image: Option<AssetRef>,
    /// Along x and z, in metres. The scale of the entity stays out of it.
    pub size: Vec2,
    pub color: Rgba,
    /// How much of its colour the decal gives off as light.
    pub emissive: f32,
    /// Metres below the decal over which it fades, more reaches deeper.
    pub depth_fade: f32,
    pub blend: DecalBlend,
    /// Decals of a higher order lie above those of a lower one.
    pub order: i8,
}

impl Default for DecalDef {
    fn default() -> Self {
        Self {
            image: None,
            size: Vec2::splat(2.0),
            color: Rgba::WHITE,
            emissive: 0.0,
            depth_fade: 8.0,
            blend: DecalBlend::Alpha,
            order: 0,
        }
    }
}
