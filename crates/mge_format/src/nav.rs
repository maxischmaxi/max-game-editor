//! Where creatures can walk: the settings a map is baked with, the mesh
//! that comes out, and the components that take part.

use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// The most areas a map can name, the default one not counted.
pub const NAV_AREAS: usize = 7;

/// How the navigation mesh of a map is baked. Lengths are in metres,
/// angles in degrees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavSettingsDef {
    pub enabled: bool,
    pub agent_radius: f32,
    pub agent_height: f32,
    pub max_slope: f32,
    pub step_height: f32,
    /// Finer cells follow the world closer and take longer to bake.
    pub cell_size: f32,
    /// The baked mesh, written by the editor.
    pub mesh: Option<AssetRef>,
    /// What the world looked like when the mesh was baked.
    pub baked_from: u64,
    /// Area 1 is the first of these, area 0 is plain ground.
    pub areas: Vec<NavAreaDef>,
}

impl Default for NavSettingsDef {
    fn default() -> Self {
        Self {
            enabled: false,
            agent_radius: 0.4,
            agent_height: 1.8,
            max_slope: 45.0,
            step_height: 0.3,
            cell_size: 0.2,
            mesh: None,
            baked_from: 0,
            areas: Vec::new(),
        }
    }
}

impl NavSettingsDef {
    /// What a metre in the area costs, plain ground costs 1.
    pub fn cost(&self, area: u8) -> f32 {
        match area {
            0 => 1.0,
            area => (self.areas.get(area as usize - 1)).map_or(1.0, |area| area.cost.max(0.01)),
        }
    }
}

/// Ground that is cheaper or dearer to cross than plain ground.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavAreaDef {
    pub name: String,
    pub cost: f32,
}

impl Default for NavAreaDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            cost: 1.0,
        }
    }
}

/// No polygon on the other side of an edge.
pub const NO_NEIGHBOUR: u32 = u32::MAX;

/// The walkable ground of a map as convex polygons.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NavMeshDef {
    pub vertices: Vec<Vec3>,
    /// Indices into `vertices`, counter clockwise seen from above.
    pub polygons: Vec<Vec<u32>>,
    /// The area of every polygon.
    pub areas: Vec<u8>,
    /// For every polygon the polygon behind each edge, edge `i` goes
    /// from vertex `i` to the next. [`NO_NEIGHBOUR`] where there is none.
    pub neighbours: Vec<Vec<u32>>,
    /// What a metre in each area costs, the first is plain ground.
    pub costs: Vec<f32>,
}

impl Document for NavMeshDef {
    const KIND: DocumentKind = DocumentKind::NavMesh;
}

impl NavMeshDef {
    /// What is wrong with the mesh, nothing when it can be walked.
    pub fn problem(&self) -> Option<String> {
        let count = self.polygons.len();
        if self.areas.len() != count || self.neighbours.len() != count {
            return Some("areas and neighbours do not match the polygons".into());
        }
        for (index, polygon) in self.polygons.iter().enumerate() {
            if polygon.len() < 3 || self.neighbours[index].len() != polygon.len() {
                return Some(format!("polygon {index} is broken"));
            }
            if polygon
                .iter()
                .any(|vertex| *vertex as usize >= self.vertices.len())
            {
                return Some(format!("polygon {index} names a vertex that is not there"));
            }
            let wrong = |other: &u32| *other != NO_NEIGHBOUR && *other as usize >= count;
            if self.neighbours[index].iter().any(wrong) {
                return Some(format!(
                    "polygon {index} names a neighbour that is not there"
                ));
            }
        }
        None
    }
}

/// What a navigation modifier does to the ground inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NavEffect {
    /// Nobody walks here.
    #[default]
    Block,
    /// The ground belongs to this area, 1 to [`NAV_AREAS`].
    Area(u8),
}

/// A box that changes the navigation mesh where it stands. It only
/// counts when the mesh is baked.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavModifierDef {
    /// Edge lengths, the entity is in the middle.
    pub size: Vec3,
    pub effect: NavEffect,
}

impl Default for NavModifierDef {
    fn default() -> Self {
        Self {
            size: Vec3::splat(2.0),
            effect: NavEffect::Block,
        }
    }
}

/// Makes the entity walk the navigation mesh to where the game sends it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct NavAgentDef {
    /// Metres a second. A character controller on the entity walks at
    /// its own speed instead.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.05))]
    pub speed: f32,
    /// How close to the goal counts as there.
    #[reflect(@crate::inspect::Min(0.0))]
    pub stop_distance: f32,
    /// How far it keeps away from other agents, 0 lets them overlap.
    #[reflect(@crate::inspect::Min(0.0))]
    pub separation: f32,
    /// Seconds it looks ahead to step out of the way of agents it would
    /// walk into, 0 for not at all.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.05))]
    pub avoidance: f32,
}

impl Default for NavAgentDef {
    fn default() -> Self {
        Self {
            speed: 3.0,
            stop_distance: 0.2,
            separation: 0.6,
            avoidance: 1.5,
        }
    }
}

/// A box nobody walks through, cut out of the navigation mesh where it
/// stands while the game runs. It may move, the hole follows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct NavObstacleDef {
    /// The box nobody walks through while the game runs, the entity is in
    /// the middle. It may move.
    #[reflect(@crate::inspect::Min(0.01), @crate::inspect::Speed(0.05))]
    pub size: Vec3,
    /// How far around the box nobody walks, about as wide as an agent.
    #[reflect(@crate::inspect::Min(0.0))]
    pub margin: f32,
}

impl Default for NavObstacleDef {
    fn default() -> Self {
        Self {
            size: Vec3::ONE,
            margin: 0.4,
        }
    }
}
