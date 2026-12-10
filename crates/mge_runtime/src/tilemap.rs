//! Spawns the chunks of tile layers with bevy's tilemap chunk renderer.

use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureViewDescriptor, TextureViewDimension,
};
use bevy::sprite_render::{
    AlphaMode2d, TileData, TilemapChunk, TilemapChunkPlugin, TilemapChunkTileData,
};
use mge_format::{EMPTY_TILE, TilemapLayerDef};

use crate::components::MgeTilemapLayer;

pub(crate) fn plugin(app: &mut App) {
    // chunks need the sprite renderer, headless apps only keep the layer component
    if app.is_plugin_added::<TilemapChunkPlugin>() {
        app.init_resource::<TilesetArrays>()
            .add_systems(PostUpdate, sync_tilemaps);
    }
}

/// Tilesets cut into one texture layer per tile, which is what the renderer samples.
#[derive(Resource, Default)]
struct TilesetArrays(HashMap<(AssetId<Image>, UVec2), Tileset>);

#[derive(Clone)]
struct Tileset {
    image: Handle<Image>,
    tiles: u32,
}

/// Spawned chunks of a layer and the values they were built from.
#[derive(Component)]
struct TilemapChunks {
    layout: Layout,
    chunks: HashMap<IVec2, (Entity, Vec<u16>)>,
}

#[derive(Clone, PartialEq)]
struct Layout {
    tileset: AssetId<Image>,
    tile_size: UVec2,
    world_tile_size: Vec2,
    chunk_size: u32,
}

impl Layout {
    fn of(layer: &MgeTilemapLayer) -> Self {
        Self {
            tileset: layer.tileset.id(),
            tile_size: layer.def.tile_size,
            world_tile_size: layer.def.world_tile_size,
            chunk_size: layer.def.chunk_size,
        }
    }
}

fn sync_tilemaps(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut arrays: ResMut<TilesetArrays>,
    mut image_events: MessageReader<AssetEvent<Image>>,
    mut layers: Query<(Entity, Ref<MgeTilemapLayer>, Option<&mut TilemapChunks>)>,
    mut tile_data: Query<&mut TilemapChunkTileData>,
    mut removed: RemovedComponents<MgeTilemapLayer>,
) {
    // a tileset no layer cuts this way anymore keeps a whole copy alive
    let gone = removed.read().count() > 0;
    if gone || layers.iter().any(|(_, layer, _)| layer.is_changed()) {
        let used: HashSet<_> = (layers.iter())
            .map(|(_, layer, _)| (layer.tileset.id(), layer.def.tile_size))
            .collect();
        arrays.0.retain(|key, _| used.contains(key));
    }

    let mut reloaded: Vec<AssetId<Image>> = Vec::new();
    // images that just arrived, layers that waited for them try again
    let mut arrived: Vec<AssetId<Image>> = Vec::new();
    for event in image_events.read() {
        match event {
            AssetEvent::Modified { id } | AssetEvent::Removed { id } => reloaded.push(*id),
            AssetEvent::Added { id } | AssetEvent::LoadedWithDependencies { id } => {
                arrived.push(*id);
            }
            _ => {}
        }
    }
    if !reloaded.is_empty() {
        arrays.0.retain(|(source, _), _| !reloaded.contains(source));
    }

    for (entity, layer, chunks) in &mut layers {
        let layout = Layout::of(&layer);
        let stale = reloaded.contains(&layout.tileset);
        let retry = arrived.contains(&layout.tileset)
            && chunks
                .as_ref()
                .is_some_and(|chunks| chunks.chunks.is_empty());
        if !layer.is_changed() && !stale && !retry && chunks.is_some() {
            continue;
        }
        // nothing can be kept if the tileset or the sizes changed
        let mut spawned = match chunks {
            Some(mut chunks) if chunks.layout == layout && !stale => {
                std::mem::take(&mut chunks.chunks)
            }
            Some(chunks) => {
                for (chunk, _) in chunks.chunks.values() {
                    commands.entity(*chunk).despawn();
                }
                HashMap::default()
            }
            None => HashMap::default(),
        };
        let Some(tileset) = tileset_of(&layer, &mut images, &mut arrays) else {
            // the tileset is not usable yet, try again when the layer or image changes
            commands.entity(entity).insert(TilemapChunks {
                layout,
                chunks: HashMap::default(),
            });
            continue;
        };

        let def = &layer.def;
        let count = (def.chunk_size * def.chunk_size) as usize;
        let mut kept = HashMap::default();
        for chunk in &def.chunks {
            if chunk.tiles.len() != count {
                warn!(
                    "tile chunk {} has the wrong amount of tiles",
                    chunk.position
                );
                continue;
            }
            let data = || {
                let tiles = chunk.tiles.iter().map(|&index| {
                    (index != EMPTY_TILE && u32::from(index) < tileset.tiles)
                        .then(|| TileData::from_tileset_index(index))
                });
                TilemapChunkTileData(tiles.collect())
            };
            let id = match spawned.remove(&chunk.position) {
                Some((id, tiles)) => {
                    if tiles != chunk.tiles
                        && let Ok(mut current) = tile_data.get_mut(id)
                    {
                        *current = data();
                    }
                    id
                }
                None => commands
                    .spawn((
                        TilemapChunk {
                            chunk_size: UVec2::splat(def.chunk_size),
                            tile_display_size: def.tile_size,
                            tileset: tileset.image.clone(),
                            alpha_mode: AlphaMode2d::Blend,
                        },
                        data(),
                        chunk_transform(def, chunk.position),
                        ChildOf(entity),
                    ))
                    .id(),
            };
            kept.insert(chunk.position, (id, chunk.tiles.clone()));
        }
        for (chunk, _) in spawned.values() {
            commands.entity(*chunk).despawn();
        }
        commands.entity(entity).insert(TilemapChunks {
            layout,
            chunks: kept,
        });
    }
}

/// Chunks are rendered in tileset pixels and scaled to world units.
fn chunk_transform(def: &TilemapLayerDef, position: IVec2) -> Transform {
    let size = def.chunk_size as f32 * def.world_tile_size;
    let center = (position.as_vec2() + 0.5) * size;
    let scale = def.world_tile_size / def.tile_size.as_vec2();
    Transform::from_translation(center.extend(0.0)).with_scale(scale.extend(1.0))
}

fn tileset_of(
    layer: &MgeTilemapLayer,
    images: &mut Assets<Image>,
    arrays: &mut TilesetArrays,
) -> Option<Tileset> {
    let def = &layer.def;
    if def.chunk_size == 0 || def.world_tile_size.min_element() <= 0.0 {
        return None;
    }
    let key = (layer.tileset.id(), def.tile_size);
    if let Some(tileset) = arrays.0.get(&key) {
        return Some(tileset.clone());
    }
    let (array, tiles) = tileset_array(images.get(&layer.tileset)?, def.tile_size)?;
    let tileset = Tileset {
        image: images.add(array),
        tiles,
    };
    arrays.0.insert(key, tileset.clone());
    Some(tileset)
}

/// Cuts a tileset image into an array texture, tiles counted row major from the top left.
fn tileset_array(image: &Image, tile: UVec2) -> Option<(Image, u32)> {
    let format = image.texture_descriptor.format;
    // compressed formats cannot be cut per pixel
    if format.block_dimensions() != (1, 1) || tile.min_element() == 0 {
        return None;
    }
    let pixel = format.block_copy_size(None)? as usize;
    let size = image.size();
    let (columns, rows) = (size.x / tile.x, size.y / tile.y);
    let data = image.data.as_ref()?;
    if columns * rows == 0 || data.len() < (size.x * size.y) as usize * pixel {
        return None;
    }
    let row = tile.x as usize * pixel;
    let mut out = Vec::with_capacity((columns * rows * tile.y) as usize * row);
    for index in 0..columns * rows {
        let origin = UVec2::new(index % columns, index / columns) * tile;
        for y in 0..tile.y {
            let start = ((origin.y + y) * size.x + origin.x) as usize * pixel;
            out.extend_from_slice(&data[start..start + row]);
        }
    }
    let mut array = Image::new(
        Extent3d {
            width: tile.x,
            height: tile.y,
            depth_or_array_layers: columns * rows,
        },
        TextureDimension::D2,
        out,
        format,
        RenderAssetUsages::default(),
    );
    array.sampler = image.sampler.clone();
    // a single tile would otherwise be seen as a plain 2d texture
    array.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    Some((array, columns * rows))
}

#[cfg(test)]
mod tests {
    use bevy::render::render_resource::TextureFormat;

    use super::*;

    #[test]
    fn cuts_tiles_row_major_from_the_top_left() {
        // 4x2 pixels, one byte each, tiles of 2x1
        let image = Image::new(
            Extent3d {
                width: 4,
                height: 2,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![0, 1, 2, 3, 4, 5, 6, 7],
            TextureFormat::R8Unorm,
            RenderAssetUsages::default(),
        );
        let (array, tiles) = tileset_array(&image, UVec2::new(2, 1)).unwrap();
        assert_eq!(tiles, 4);
        assert_eq!(array.data.unwrap(), [0, 1, 2, 3, 4, 5, 6, 7]);

        let (array, tiles) = tileset_array(&image, UVec2::new(2, 2)).unwrap();
        assert_eq!(tiles, 2);
        assert_eq!(array.data.unwrap(), [0, 1, 4, 5, 2, 3, 6, 7]);
        assert!(tileset_array(&image, UVec2::new(8, 8)).is_none());
    }
}
