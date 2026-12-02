use bevy_math::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, TransformDef};

/// Engine neutral collision shape. Sizes are full extents, not half extents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ColliderShape {
    // 3d
    Box {
        size: Vec3,
    },
    Sphere {
        radius: f32,
    },
    /// Capsule along the local y axis, `height` includes the two caps.
    Capsule {
        radius: f32,
        height: f32,
    },
    Cylinder {
        radius: f32,
        height: f32,
    },
    /// Convex hull of a mesh, `None` uses the mesh of the entity itself.
    ConvexHull {
        mesh: Option<AssetRef>,
    },
    /// Triangle mesh, only meant for static bodies.
    Trimesh {
        mesh: Option<AssetRef>,
    },
    // 2d
    Rect {
        size: Vec2,
    },
    Circle {
        radius: f32,
    },
    /// Capsule along the local y axis, `height` includes the two caps.
    Capsule2d {
        radius: f32,
        height: f32,
    },
    /// Convex polygon, points in counter clockwise order.
    Polygon {
        points: Vec<Vec2>,
    },
    /// Shapes baked into a collider file, see [`crate::ColliderAssetDef`].
    // new variants go last, binary files store the variant index
    Baked {
        asset: AssetRef,
    },
}

impl ColliderShape {
    pub fn is_2d(&self) -> bool {
        matches!(
            self,
            Self::Rect { .. } | Self::Circle { .. } | Self::Capsule2d { .. } | Self::Polygon { .. }
        )
    }
}

/// Bitmasks referring to the layer names in the world manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollisionLayersDef {
    pub memberships: u32,
    pub filters: u32,
}

impl Default for CollisionLayersDef {
    fn default() -> Self {
        Self {
            memberships: 1,
            filters: u32::MAX,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColliderDef {
    pub shape: ColliderShape,
    /// Offset relative to the entity.
    #[serde(default)]
    pub offset: TransformDef,
    /// Sensors report overlaps but do not block.
    #[serde(default)]
    pub sensor: bool,
    #[serde(default = "default_friction")]
    pub friction: f32,
    #[serde(default)]
    pub restitution: f32,
    /// Used to derive the mass when the body uses [`MassDef::Auto`].
    #[serde(default = "default_density")]
    pub density: f32,
    #[serde(default)]
    pub layers: CollisionLayersDef,
}

fn default_friction() -> f32 {
    0.5
}

fn default_density() -> f32 {
    1.0
}

impl ColliderDef {
    pub fn new(shape: ColliderShape) -> Self {
        Self {
            shape,
            offset: TransformDef::IDENTITY,
            sensor: false,
            friction: default_friction(),
            restitution: 0.0,
            density: default_density(),
            layers: CollisionLayersDef::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BodyKind {
    /// Never moves.
    #[default]
    Static,
    /// Fully simulated: gravity, forces, collisions.
    Dynamic,
    /// Moved by the game, pushes dynamic bodies but is not pushed itself.
    Kinematic,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum MassDef {
    /// Computed from the colliders and their density.
    #[default]
    Auto,
    /// Fixed mass in kilograms.
    Explicit(f32),
}

/// Axes a dynamic body is not allowed to move along or rotate around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LockedAxesDef {
    pub translation: [bool; 3],
    pub rotation: [bool; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RigidBodyDef {
    pub kind: BodyKind,
    pub mass: MassDef,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_scale: f32,
    pub locked_axes: LockedAxesDef,
    /// Continuous collision detection for fast moving bodies.
    pub ccd: bool,
    pub initial_linear_velocity: Vec3,
    pub initial_angular_velocity: Vec3,
}

impl Default for RigidBodyDef {
    fn default() -> Self {
        Self {
            kind: BodyKind::Static,
            mass: MassDef::Auto,
            linear_damping: 0.0,
            angular_damping: 0.0,
            gravity_scale: 1.0,
            locked_axes: LockedAxesDef::default(),
            ccd: false,
            initial_linear_velocity: Vec3::ZERO,
            initial_angular_velocity: Vec3::ZERO,
        }
    }
}

impl RigidBodyDef {
    pub fn dynamic() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            ..Self::default()
        }
    }
}
