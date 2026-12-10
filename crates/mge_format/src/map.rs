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
    /// What the cameras showing the map do to the picture.
    #[serde(default)]
    pub look: LookDef,
    /// Moves the scattered objects that sway.
    #[serde(default)]
    pub wind: WindDef,
}

/// The wind of a map.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindDef {
    /// Where it blows to, in degrees around the up axis: 0 is along -z, 90 along -x.
    pub heading: f32,
    /// 0 is calm, 1 a fresh breeze, more a storm.
    pub strength: f32,
    /// How much it comes and goes, 0 blows evenly.
    pub gusts: f32,
}

impl Default for WindDef {
    fn default() -> Self {
        Self {
            heading: 0.0,
            strength: 1.0,
            gusts: 0.5,
        }
    }
}

/// What a map asks of the cameras showing it, beyond what its sky asks.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LookDef {
    /// The picture gets brighter in the dark and darker in the light, like
    /// an eye does. Needs a camera with hdr.
    pub auto_exposure: Option<AutoExposureDef>,
    pub grading: GradingDef,
    /// Fog that the sun shines through in shafts.
    pub volumetric_fog: Option<VolumetricFogDef>,
}

/// How far and how fast the exposure follows the brightness of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoExposureDef {
    /// The darkest picture it still follows, in stops.
    pub darkest: f32,
    /// The brightest picture it still follows, in stops.
    pub brightest: f32,
    /// Stops per second when the picture gets brighter.
    pub brighten: f32,
    /// Stops per second when the picture gets darker.
    pub darken: f32,
}

impl Default for AutoExposureDef {
    fn default() -> Self {
        Self {
            darkest: -8.0,
            brightest: 8.0,
            brighten: 3.0,
            darken: 1.0,
        }
    }
}

/// The colors of the finished picture. The default changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GradingDef {
    /// Stops the picture is brighter by.
    pub exposure: f32,
    /// -1 is cold and blue, 1 warm and orange.
    pub temperature: f32,
    /// -1 is green, 1 magenta.
    pub tint: f32,
    /// Turns every color around the color wheel, in degrees.
    pub hue: f32,
    /// 0 is gray, 1 as drawn.
    pub saturation: f32,
    pub contrast: f32,
    pub gamma: f32,
}

impl Default for GradingDef {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            hue: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            gamma: 1.0,
        }
    }
}

impl GradingDef {
    /// Whether it leaves the picture as it is.
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

/// Fog around the camera that is lit by the directional lights with shadows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumetricFogDef {
    pub color: Rgba,
    /// How much of the light a metre of fog holds back.
    pub density: f32,
    /// Light the fog has without any light shining into it.
    pub ambient: f32,
    /// How far around the camera the fog reaches.
    pub reach: f32,
    /// Steps through the fog, more look smoother and cost more.
    pub steps: u32,
    /// How fast the fog thins out going up: per metre above `floor` its
    /// density falls to `exp(-falloff)` of what it was. 0 is as thick
    /// everywhere.
    pub falloff: f32,
    /// Height up to which the fog is as thick as `density`, above it thins.
    pub floor: f32,
}

impl Default for VolumetricFogDef {
    fn default() -> Self {
        Self {
            color: Rgba::WHITE,
            density: 0.004,
            ambient: 0.1,
            reach: 200.0,
            steps: 64,
            falloff: 0.0,
            floor: 0.0,
        }
    }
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
            look: LookDef::default(),
            wind: WindDef::default(),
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
