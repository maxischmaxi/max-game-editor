//! Heightmap terrain: the data model shared by game and editor.

pub mod brush;
pub mod cover;
pub mod field;
pub mod generate;
pub mod material;
pub mod mesh;
pub mod noise;
pub mod sync;

pub use brush::{Brush, BrushEdit};
pub use cover::{CHUNK as COVER_CHUNK, CoverChunk, CoverMesh, TerrainCover};
pub use field::{TerrainField, TerrainPatch, TilePatch};
pub use generate::{GenerateSettings, Landscape};
pub use material::{MgeTerrainMaterial, TerrainExt, TerrainLook, TerrainParams};
pub use mesh::{TileLayout, build_tile_mesh};
pub use noise::Rng;
pub use sync::{
    MgeTerrain, MgeTerrainCollider, ScatterSource, TERRAIN_LODS, Terrain, TerrainDraft,
    TerrainScatter, TerrainSurface, TerrainTileEntity, TerrainTiles,
};
