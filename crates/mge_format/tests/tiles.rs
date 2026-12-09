use bevy_math::{IVec2, UVec2, Vec2};
use mge_format::{AssetRef, EMPTY_TILE, TilemapLayerDef};

fn layer() -> TilemapLayerDef {
    TilemapLayerDef {
        tileset: AssetRef::new("tiles.png"),
        tile_size: UVec2::splat(16),
        world_tile_size: Vec2::ONE,
        chunk_size: 4,
        chunks: vec![],
        autotiles: Vec::new(),
    }
}

#[test]
fn tiles_are_set_and_read_across_chunks() {
    let mut layer = layer();
    assert!(layer.set_tile(IVec2::new(1, 2), 7));
    assert!(layer.set_tile(IVec2::new(-1, -5), 3));
    assert!(!layer.set_tile(IVec2::new(1, 2), 7));

    assert_eq!(layer.tile(IVec2::new(1, 2)), 7);
    assert_eq!(layer.tile(IVec2::new(-1, -5)), 3);
    assert_eq!(layer.tile(IVec2::new(0, 0)), EMPTY_TILE);
    assert_eq!(layer.chunks.len(), 2);

    // row major from the bottom row
    let chunk = layer
        .chunks
        .iter()
        .find(|c| c.position == IVec2::ZERO)
        .unwrap();
    assert_eq!(chunk.tiles[2 * 4 + 1], 7);
    let chunk = layer
        .chunks
        .iter()
        .find(|c| c.position == IVec2::new(-1, -2))
        .unwrap();
    assert_eq!(chunk.tiles[3 * 4 + 3], 3);
}

#[test]
fn erasing_the_last_tile_drops_the_chunk() {
    let mut layer = layer();
    assert!(!layer.set_tile(IVec2::new(9, 9), EMPTY_TILE));
    assert!(layer.chunks.is_empty());

    layer.set_tile(IVec2::new(9, 9), 1);
    assert!(layer.set_tile(IVec2::new(9, 9), EMPTY_TILE));
    assert!(layer.chunks.is_empty());
}
