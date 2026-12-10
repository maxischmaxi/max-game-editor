use bevy_math::IVec2;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// Number of material layers a terrain can blend.
pub const MAX_TERRAIN_LAYERS: usize = 8;

/// Heightmap terrain of a map, made of square tiles that exist on demand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainDef {
    /// Edge length of a tile in world units.
    pub tile_size: f32,
    /// Cells along one edge of a tile, a tile has `cells + 1` samples per edge.
    pub cells: u32,
    pub layers: Vec<TerrainLayerDef>,
    pub scatter: Vec<ScatterKindDef>,
    /// Grass and the like that grows by itself where its layer is painted.
    pub cover: Vec<GroundCoverDef>,
    pub tiles: Vec<TerrainTileRef>,
    /// Tiles farther than this from every camera are not kept in memory, 0
    /// loads the whole terrain with the map. With a distance the map is ready
    /// before its ground is: the first tiles arrive some frames later.
    pub load_distance: f32,
}

impl Default for TerrainDef {
    fn default() -> Self {
        Self {
            tile_size: 64.0,
            cells: 64,
            layers: Vec::new(),
            scatter: Vec::new(),
            cover: Vec::new(),
            tiles: Vec::new(),
            load_distance: 0.0,
        }
    }
}

/// Most ground cover a terrain has.
pub const MAX_GROUND_COVER: usize = 8;

/// Grass, flowers or stones that grow by themselves on a layer of the
/// terrain: they are not stored, the runtime places them near the camera
/// as often as the layer is painted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroundCoverDef {
    pub name: String,
    /// The layer it grows on.
    pub layer: u8,
    /// Blades or objects per square metre where the layer is painted fully.
    pub density: f32,
    /// Below this much of the layer, from 0 to 1, nothing grows.
    pub min_weight: f32,
    /// How tall a blade is, in metres, and how wide at its foot.
    pub height: f32,
    pub width: f32,
    /// How much the size of a blade or object differs, as a part of it.
    pub size_spread: f32,
    /// Colour at the foot and at the tip of a blade, linear rgb.
    pub base_color: [f32; 3],
    pub tip_color: [f32; 3],
    /// How much the colour of a blade differs, as a part of it.
    pub color_spread: f32,
    /// A model or prefab of static meshes grown instead of blades.
    pub source: Option<AssetRef>,
    /// Farther than this from the camera nothing grows, it fades before.
    pub distance: f32,
    /// How much it sways in the wind, 0 stands still.
    pub sway: f32,
    /// On steeper ground than this, in degrees, nothing grows.
    pub max_slope: f32,
}

impl Default for GroundCoverDef {
    fn default() -> Self {
        Self {
            name: "Grass".into(),
            layer: 0,
            density: 24.0,
            min_weight: 0.3,
            height: 0.45,
            width: 0.06,
            size_spread: 0.35,
            base_color: [0.05, 0.12, 0.02],
            tip_color: [0.3, 0.45, 0.08],
            color_spread: 0.2,
            source: None,
            distance: 60.0,
            sway: 1.0,
            max_slope: 40.0,
        }
    }
}

impl GroundCoverDef {
    /// Most grown per square metre.
    pub const MAX_DENSITY: f32 = 200.0;
    /// Farthest it grows.
    pub const MAX_DISTANCE: f32 = 300.0;

    /// The same cover with every value in its bounds.
    pub fn clamped(&self) -> Self {
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        let color = |color: [f32; 3]| color.map(|c| finite(c, 0.0).clamp(0.0, 4.0));
        Self {
            name: self.name.clone(),
            layer: self.layer.min(MAX_TERRAIN_LAYERS as u8 - 1),
            density: finite(self.density, 0.0).clamp(0.0, Self::MAX_DENSITY),
            min_weight: finite(self.min_weight, 0.0).clamp(0.0, 1.0),
            height: finite(self.height, 0.4).clamp(0.01, 20.0),
            width: finite(self.width, 0.05).clamp(0.001, 5.0),
            size_spread: finite(self.size_spread, 0.0).clamp(0.0, 0.95),
            base_color: color(self.base_color),
            tip_color: color(self.tip_color),
            color_spread: finite(self.color_spread, 0.0).clamp(0.0, 1.0),
            source: self.source.clone(),
            distance: finite(self.distance, 0.0).clamp(0.0, Self::MAX_DISTANCE),
            sway: finite(self.sway, 0.0).clamp(0.0, 10.0),
            max_slope: finite(self.max_slope, 90.0).clamp(0.0, 90.0),
        }
    }
}

impl TerrainDef {
    /// Samples along one edge of a tile.
    pub fn samples(&self) -> u32 {
        self.cells + 1
    }

    /// Distance between two samples in world units.
    pub fn cell_size(&self) -> f32 {
        self.tile_size / self.cells as f32
    }

    pub fn tile(&self, coord: IVec2) -> Option<&TerrainTileRef> {
        self.tiles.iter().find(|tile| tile.coord == coord)
    }

    /// File of a tile, flat so a map name can never look like a document folder.
    pub fn tile_path(map: &str, coord: IVec2) -> AssetRef {
        AssetRef(format!("terrain/{map}.{}_{}.tile.bin", coord.x, coord.y))
    }
}

/// A material painted onto the terrain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainLayerDef {
    pub name: String,
    pub material: Option<AssetRef>,
    /// World units covered by one repeat of the textures.
    pub size: f32,
}

impl Default for TerrainLayerDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            material: None,
            size: 4.0,
        }
    }
}

/// Something the scatter brush can place, a prefab or a model file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScatterKindDef {
    pub name: String,
    pub source: Option<AssetRef>,
    pub scale_min: f32,
    pub scale_max: f32,
    pub random_yaw: bool,
    /// 0 keeps instances upright, 1 tilts them fully onto the slope.
    pub align_to_normal: f32,
    /// Instances further away than this are not drawn, 0 draws them always.
    pub cull_distance: f32,
    /// Detail levels of the model, see [`crate::LodAssetDef`].
    pub lod: Option<AssetRef>,
    /// How much the wind of the map moves the objects, 0 leaves them stiff.
    /// Their foot stays where it is, the top moves most.
    pub sway: f32,
}

impl Default for ScatterKindDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            source: None,
            scale_min: 0.8,
            scale_max: 1.2,
            random_yaw: true,
            align_to_normal: 0.0,
            cull_distance: 150.0,
            lod: None,
            sway: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainTileRef {
    pub coord: IVec2,
    pub path: AssetRef,
}

/// A scattered object, positioned inside its tile. The height follows the terrain.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScatterInstance {
    /// Index into [`TerrainDef::scatter`].
    pub kind: u16,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub scale: f32,
}

/// Data of one terrain tile, always stored as a binary document.
///
/// Samples are row-major, `x + z * samples`. Edge samples exist in both
/// neighbouring tiles and must hold the same value.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TerrainTile {
    pub heights: Vec<f32>,
    /// Layers this tile has weights for, indices into [`TerrainDef::layers`].
    pub layer_ids: Vec<u8>,
    /// One plane of sample weights per entry of `layer_ids`, plane after plane.
    /// Without any plane the tile is fully covered by layer 0.
    pub weights: Vec<u8>,
    /// One bit per cell, `x + z * cells`, set where the cell is cut out.
    /// Empty when the tile has no holes.
    pub holes: Vec<u8>,
    pub instances: Vec<ScatterInstance>,
}

impl TerrainTile {
    pub fn flat(cells: u32, height: f32) -> Self {
        let samples = (cells + 1) as usize;
        Self {
            heights: vec![height; samples * samples],
            ..Self::default()
        }
    }

    /// Whether the data fits a terrain with this many cells per tile edge.
    pub fn fits(&self, cells: u32) -> bool {
        let cells = u64::from(cells);
        let samples = ((cells + 1) * (cells + 1)) as usize;
        let cell_bytes = ((cells * cells) as usize).div_ceil(8);
        self.heights.len() == samples
            && self.weights.len() == self.layer_ids.len() * samples
            && (self.holes.is_empty() || self.holes.len() == cell_bytes)
    }

    pub fn is_hole(&self, cell: usize) -> bool {
        self.holes
            .get(cell / 8)
            .is_some_and(|byte| byte & (1 << (cell % 8)) != 0)
    }

    pub fn set_hole(&mut self, cells: u32, cell: usize, hole: bool) {
        if self.holes.is_empty() {
            if !hole {
                return;
            }
            self.holes = vec![0; ((cells * cells) as usize).div_ceil(8)];
        }
        let bit = 1 << (cell % 8);
        if hole {
            self.holes[cell / 8] |= bit;
        } else {
            self.holes[cell / 8] &= !bit;
            if self.holes.iter().all(|byte| *byte == 0) {
                self.holes.clear();
            }
        }
    }

    /// Weight plane of a layer, if the tile has one.
    pub fn plane(&self, layer: u8) -> Option<&[u8]> {
        let samples = self.heights.len();
        let index = self.layer_ids.iter().position(|id| *id == layer)?;
        self.weights.get(index * samples..(index + 1) * samples)
    }

    /// Weight of a layer at a sample, layer 0 covers tiles without planes.
    pub fn weight(&self, layer: u8, sample: usize) -> u8 {
        if self.layer_ids.is_empty() {
            return if layer == 0 { 255 } else { 0 };
        }
        self.plane(layer).map_or(0, |plane| plane[sample])
    }
}

impl Document for TerrainTile {
    const KIND: DocumentKind = DocumentKind::TerrainTile;
    const OLDEST_BINARY: u32 = 2;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MapDef, References};

    #[test]
    fn a_tile_survives_the_binary_round_trip() {
        let mut tile = TerrainTile::flat(4, 2.5);
        tile.layer_ids = vec![0, 3];
        tile.weights = vec![7; 2 * 25];
        tile.set_hole(4, 5, true);
        tile.instances.push(ScatterInstance {
            kind: 1,
            x: 1.0,
            z: 2.0,
            yaw: 0.5,
            scale: 1.1,
        });
        assert!(tile.fits(4));
        let back = TerrainTile::from_bytes(&tile.to_bytes().unwrap()).unwrap();
        assert_eq!(back, tile);
    }

    #[test]
    fn holes_are_dropped_once_the_last_one_is_filled() {
        let mut tile = TerrainTile::flat(4, 0.0);
        tile.set_hole(4, 9, true);
        assert!(tile.is_hole(9) && !tile.is_hole(8));
        tile.set_hole(4, 9, false);
        assert!(tile.holes.is_empty());
    }

    #[test]
    fn a_map_without_terrain_still_loads() {
        let map = MapDef::from_ron("(version: 1, data: (entities: []))").unwrap();
        assert!(map.terrain.is_none());
    }

    #[test]
    fn a_map_lists_everything_its_terrain_needs() {
        let coord = IVec2::new(-1, 2);
        let map = MapDef {
            terrain: Some(TerrainDef {
                layers: vec![TerrainLayerDef {
                    material: Some("materials/grass.mat.ron".into()),
                    ..Default::default()
                }],
                scatter: vec![ScatterKindDef {
                    source: Some("assets/models/tree.glb".into()),
                    ..Default::default()
                }],
                tiles: vec![TerrainTileRef {
                    coord,
                    path: TerrainDef::tile_path("island", coord),
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let refs = map.refs();
        assert_eq!(refs.len(), 3);
        assert_eq!(refs[2].as_str(), "terrain/island.-1_2.tile.bin");
        assert!(refs[2].is_document());
        assert_eq!(refs[2].to_binary(), refs[2]);

        let back = MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap();
        assert_eq!(back, map);
        let back = MapDef::from_ron(&map.to_ron().unwrap()).unwrap();
        assert_eq!(back, map);
    }
}
