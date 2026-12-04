use std::collections::BTreeMap;

use bevy_math::{IVec2, UVec2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    AssetRef, ColliderDef, Document, DocumentKind, EntityId, LodDef, PropertyValue, Rgba,
    RigidBodyDef, TransformDef,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityDef {
    pub id: EntityId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub parent: Option<EntityId>,
    #[serde(default)]
    pub transform: TransformDef,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    #[serde(default)]
    pub components: Vec<ComponentDef>,
}

impl EntityDef {
    pub fn new(id: EntityId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            parent: None,
            transform: TransformDef::IDENTITY,
            tags: Vec::new(),
            properties: BTreeMap::new(),
            components: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ComponentDef {
    Model(ModelDef),
    Mesh(MeshDef),
    Sprite(SpriteDef),
    TilemapLayer(TilemapLayerDef),
    Light(LightDef),
    Camera(CameraDef),
    Collider(ColliderDef),
    RigidBody(RigidBodyDef),
    PrefabInstance(PrefabInstanceDef),
    /// Detail levels of the model on the same entity.
    Lod(LodDef),
    /// Blurs what is out of focus for the camera on the same entity.
    DepthOfField(DepthOfFieldDef),
    /// Animates the model on the same entity.
    Animator(crate::AnimatorRefDef),
}

/// A scene of a gltf file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelDef {
    pub source: AssetRef,
    #[serde(default)]
    pub scene: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MeshShape {
    Cuboid {
        size: Vec3,
    },
    Sphere {
        radius: f32,
    },
    Capsule {
        radius: f32,
        height: f32,
    },
    Cylinder {
        radius: f32,
        height: f32,
    },
    Plane {
        size: Vec2,
    },
    /// A single mesh primitive of a gltf file.
    Asset {
        source: AssetRef,
        mesh: u32,
        primitive: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshDef {
    pub shape: MeshShape,
    /// `None` renders with the default material.
    #[serde(default)]
    pub material: Option<AssetRef>,
    #[serde(default = "default_true")]
    pub cast_shadows: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpriteDef {
    pub image: AssetRef,
    #[serde(default)]
    pub color: Rgba,
    /// Size in world units, `None` uses the image size.
    #[serde(default)]
    pub size: Option<Vec2>,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    /// Custom 2d material, `None` uses the default sprite rendering.
    #[serde(default)]
    pub material: Option<AssetRef>,
}

/// Marks a tile slot without a tile.
pub const EMPTY_TILE: u16 = u16::MAX;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileChunkDef {
    /// Position in chunk coordinates.
    pub position: IVec2,
    /// Row major tileset indices starting at the bottom row, `chunk_size * chunk_size`
    /// entries. An index counts the tiles of the tileset image from its top left.
    pub tiles: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TilemapLayerDef {
    pub tileset: AssetRef,
    /// Size of one tile inside the tileset image in pixels.
    pub tile_size: UVec2,
    /// Size of one tile in world units.
    pub world_tile_size: Vec2,
    /// Edge length of a chunk in tiles.
    pub chunk_size: u32,
    #[serde(default)]
    pub chunks: Vec<TileChunkDef>,
}

impl TilemapLayerDef {
    /// Chunk position and index inside the chunk of a tile position.
    fn locate(&self, cell: IVec2) -> Option<(IVec2, usize)> {
        let size = i32::try_from(self.chunk_size)
            .ok()
            .filter(|size| *size > 0)?;
        let chunk = cell.div_euclid(IVec2::splat(size));
        let local = cell.rem_euclid(IVec2::splat(size));
        Some((chunk, (local.y * size + local.x) as usize))
    }

    /// Tileset index at a tile position, [`EMPTY_TILE`] where nothing is placed.
    pub fn tile(&self, cell: IVec2) -> u16 {
        self.locate(cell)
            .and_then(|(position, index)| {
                let chunk = self
                    .chunks
                    .iter()
                    .find(|chunk| chunk.position == position)?;
                chunk.tiles.get(index).copied()
            })
            .unwrap_or(EMPTY_TILE)
    }

    /// Places a tile, [`EMPTY_TILE`] removes it. Chunks are added and dropped as needed.
    /// Returns whether the layer changed.
    pub fn set_tile(&mut self, cell: IVec2, tile: u16) -> bool {
        let Some((position, index)) = self.locate(cell) else {
            return false;
        };
        let count = (self.chunk_size as usize).pow(2);
        let found = self
            .chunks
            .iter()
            .position(|chunk| chunk.position == position);
        let slot = match found {
            Some(slot) => slot,
            None if tile == EMPTY_TILE => return false,
            None => {
                self.chunks.push(TileChunkDef {
                    position,
                    tiles: vec![EMPTY_TILE; count],
                });
                self.chunks.len() - 1
            }
        };
        let chunk = &mut self.chunks[slot];
        chunk.tiles.resize(count, EMPTY_TILE);
        if chunk.tiles[index] == tile {
            return false;
        }
        chunk.tiles[index] = tile;
        if chunk.tiles.iter().all(|tile| *tile == EMPTY_TILE) {
            self.chunks.remove(slot);
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LightKind {
    Directional {
        illuminance: f32,
    },
    Point {
        intensity: f32,
        range: f32,
    },
    Spot {
        intensity: f32,
        range: f32,
        inner_angle: f32,
        outer_angle: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LightDef {
    pub kind: LightKind,
    #[serde(default)]
    pub color: Rgba,
    #[serde(default)]
    pub shadows: bool,
}

/// A camera placement. The game decides whether and how to use it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum CameraDef {
    Perspective { fov_y: f32 },
    Orthographic { height: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DofMode {
    /// Cheap separable blur.
    #[default]
    Gaussian,
    /// Hexagonal highlights, costs more.
    Bokeh,
}

/// Depth of field of a perspective camera.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DepthOfFieldDef {
    pub mode: DofMode,
    /// Distance that is in focus.
    pub focal_distance: f32,
    /// Smaller values blur more.
    pub aperture_f_stops: f32,
    /// Sensor height in meters, larger sensors blur more.
    pub sensor_height: f32,
    /// Largest blur in pixels.
    pub max_blur: f32,
    /// Everything further away is blurred as if it were this far, 0 is unlimited.
    pub max_depth: f32,
}

impl Default for DepthOfFieldDef {
    fn default() -> Self {
        Self {
            mode: DofMode::Gaussian,
            focal_distance: 10.0,
            aperture_f_stops: 1.0,
            sensor_height: 0.01866,
            max_blur: 64.0,
            max_depth: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OverridePatch {
    Transform(TransformDef),
    /// Replaces the component of the same variant or adds it.
    Component(ComponentDef),
    Property(String, PropertyValue),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefabOverride {
    /// Entity inside the prefab.
    pub target: EntityId,
    pub patch: OverridePatch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefabInstanceDef {
    pub prefab: AssetRef,
    #[serde(default)]
    pub overrides: Vec<PrefabOverride>,
}

/// Reusable entity tree. Entities without a parent become children of the
/// entity the prefab is spawned on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PrefabDef {
    #[serde(default)]
    pub entities: Vec<EntityDef>,
}

impl Document for PrefabDef {
    const KIND: DocumentKind = DocumentKind::Prefab;
    const OLDEST_BINARY: u32 = 2;
}

fn default_true() -> bool {
    true
}
