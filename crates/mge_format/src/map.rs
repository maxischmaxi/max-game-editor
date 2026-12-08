use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    Document, DocumentKind, EntityDef, EntityId, NavSettingsDef, Rgba, SkyDef, TerrainDef,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MapKind {
    D2,
    #[default]
    D3,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapSettings {
    pub clear_color: Rgba,
    pub ambient_color: Rgba,
    pub ambient_brightness: f32,
    pub gravity: Vec3,
    /// Scenery far from the cameras is not spawned, none spawns all of the map.
    #[serde(default)]
    pub streaming: Option<StreamingDef>,
    /// The game moves the whole scene so that its camera or stream anchor
    /// stays closer than this to the origin, which keeps the coordinates of a
    /// big map precise. 0 never moves it.
    #[serde(default)]
    pub origin_distance: f32,
}

/// How far around a camera the scenery of a map is spawned.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamingDef {
    /// Scenery closer than this is spawned.
    pub radius: f32,
    /// Scenery leaves this much further out, so it does not flicker at the edge.
    pub margin: f32,
    /// Edge of the squares the scenery is sorted into.
    pub cell: f32,
}

impl Default for StreamingDef {
    fn default() -> Self {
        Self {
            radius: 300.0,
            margin: 40.0,
            cell: 64.0,
        }
    }
}

impl Default for MapSettings {
    fn default() -> Self {
        Self {
            clear_color: Rgba::rgb(0.1, 0.1, 0.12),
            ambient_color: Rgba::WHITE,
            ambient_brightness: 80.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            streaming: None,
            origin_distance: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MapDef {
    #[serde(default)]
    pub kind: MapKind,
    #[serde(default)]
    pub settings: MapSettings,
    #[serde(default)]
    pub entities: Vec<EntityDef>,
    #[serde(default)]
    pub terrain: Option<TerrainDef>,
    /// Sky and day night cycle, none keeps the plain clear color.
    #[serde(default)]
    pub sky: Option<SkyDef>,
    /// Where creatures can walk.
    #[serde(default)]
    pub nav: NavSettingsDef,
    /// Water all around the map.
    #[serde(default)]
    pub sea: Option<crate::SeaDef>,
}

impl MapDef {
    /// Smallest id not used by any entity yet.
    pub fn next_entity_id(&self) -> EntityId {
        next_entity_id(&self.entities)
    }
}

pub fn next_entity_id(entities: &[EntityDef]) -> EntityId {
    EntityId(entities.iter().map(|e| e.id.0 + 1).max().unwrap_or(1))
}

impl Document for MapDef {
    const KIND: DocumentKind = DocumentKind::Map;
}
