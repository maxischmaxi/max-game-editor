use std::collections::BTreeMap;

use bevy_math::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Path of a file relative to the world root, always with forward slashes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AssetRef(pub String);

impl AssetRef {
    pub fn new(path: impl Into<String>) -> Self {
        Self(path.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for AssetRef {
    fn from(path: &str) -> Self {
        Self(path.to_owned())
    }
}

/// Stable id of an entity inside a map or prefab.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct EntityId(pub u64);

/// Linear RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Rgba(pub [f32; 4]);

impl Rgba {
    pub const WHITE: Self = Self([1.0, 1.0, 1.0, 1.0]);
    pub const BLACK: Self = Self([0.0, 0.0, 0.0, 1.0]);

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self([r, g, b, 1.0])
    }

    /// Blend towards `other`, `t` of 0 keeps this color.
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self(std::array::from_fn(|i| {
            self.0[i] + (other.0[i] - self.0[i]) * t
        }))
    }

    /// Scales the color channels, alpha stays.
    pub fn scaled(self, factor: f32) -> Self {
        let [r, g, b, a] = self.0;
        Self([r * factor, g * factor, b * factor, a])
    }
}

impl Default for Rgba {
    fn default() -> Self {
        Self::WHITE
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransformDef {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl TransformDef {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn from_translation(translation: Vec3) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }
}

impl Default for TransformDef {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Free form value the game can read from an entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PropertyValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Vec3(Vec3),
    Color(Rgba),
    Asset(AssetRef),
    Vec2(Vec2),
    /// Another entity of the same map or prefab, `None` when not set.
    Entity(Option<EntityId>),
    /// Name of an enum variant.
    Enum(String),
    List(Vec<PropertyValue>),
    Struct(BTreeMap<String, PropertyValue>),
    Big(mge_num::Big),
    Growth(mge_num::Growth),
    Modifier(mge_num::Modifier),
}

impl PropertyValue {
    /// Calls `visit` for every entity reference inside the value.
    pub fn visit_entities(&mut self, visit: &mut dyn FnMut(&mut Option<EntityId>)) {
        match self {
            PropertyValue::Entity(entity) => visit(entity),
            PropertyValue::List(items) => {
                items.iter_mut().for_each(|item| item.visit_entities(visit));
            }
            PropertyValue::Struct(fields) => {
                fields
                    .values_mut()
                    .for_each(|field| field.visit_entities(visit));
            }
            _ => {}
        }
    }
}
