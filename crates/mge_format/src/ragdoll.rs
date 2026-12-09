//! A body that falls as its bones fall.

use serde::{Deserialize, Serialize};

use crate::CollisionLayersDef;

/// Lets the bones of a model with the build of a human fall: each part of
/// the body becomes a body of the physics, joined to the part it hangs on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RagdollDef {
    /// Whether it falls from the start. The game switches it while it runs.
    pub active: bool,
    /// Kilograms of the whole body.
    pub mass: f32,
    /// How thick the parts are, 1 for a body of usual build.
    pub thickness: f32,
    /// How fast the parts come to rest, 0 lets them swing on.
    pub damping: f32,
    pub layers: CollisionLayersDef,
}

impl Default for RagdollDef {
    fn default() -> Self {
        Self {
            active: false,
            mass: 70.0,
            thickness: 1.0,
            damping: 0.5,
            layers: CollisionLayersDef::default(),
        }
    }
}
