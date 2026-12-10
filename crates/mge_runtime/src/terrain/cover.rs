//! Ground cover: grass, flowers or stones that grow by themselves where a
//! layer of the terrain is painted. Nothing of it is stored, it is grown in
//! chunks near the camera on other threads and let go again behind it.

use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::camera::visibility::VisibilityRange;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future};
use mge_format::{GroundCoverDef, TerrainTile};

use super::mesh::TileLayout;
use super::sync::{
    FlatPart, FlatSources, MgeTerrain, ScatterSource, TerrainDraft, TerrainTiles, surface,
};
use crate::assets::MgeTerrainTile;
use crate::stream::StreamAnchor;
use crate::wind::{WindMaterial, Winds};

/// Edge of a chunk on the ground.
pub const CHUNK: f32 = 16.0;
/// Most blades a chunk holds, more are thinned out.
const MOST_BLADES: usize = 40_000;
/// Most objects a chunk of a cover with a model holds.
const MOST_OBJECTS: usize = 4_000;
/// Chunks that grow at once on other threads.
const GROWING: usize = 8;
/// A chunk is let go this far beyond the reach of its cover.
const LET_GO: f32 = 8.0;
/// Up to this part of the reach a chunk grows fully, beyond it thinner.
const NEAR: f32 = 0.35;
/// How much of a far chunk grows, its blades are wider instead.
const THIN: f32 = 0.34;

/// A chunk of ground cover, child of its terrain tile.
#[derive(Component, Debug, Clone, Copy)]
pub struct CoverChunk {
    pub cover: u16,
    pub tile: IVec2,
}

/// A mesh of ground cover, child of a [`CoverChunk`]. Clicks and drops go
/// through it to the ground.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct CoverMesh;

/// The ground cover a terrain grows.
#[derive(Component, Default)]
pub struct TerrainCover {
    /// What every cover was grown from, a change grows it anew.
    looks: Vec<Look>,
    /// Material of every cover and of every part of its model.
    materials: Vec<Vec<Handle<WindMaterial>>>,
    chunks: HashMap<ChunkKey, Chunk>,
    /// How often every tile changed, chunks of an older one grow anew.
    tiles: HashMap<IVec2, u32>,
    /// Tiles that changed while drawn on, they grow anew once that ends.
    late: HashSet<IVec2>,
}

impl TerrainCover {
    /// Chunks that stand on the ground.
    pub fn grown(&self) -> usize {
        self.chunks
            .values()
            .filter(|chunk| chunk.entity.is_some())
            .count()
    }

    /// Chunks that are growing on other threads.
    pub fn growing(&self) -> usize {
        self.chunks
            .values()
            .filter(|chunk| chunk.task.is_some())
            .count()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Look {
    def: GroundCoverDef,
    source: ScatterSource,
    /// The part of [`crate::graphics::EffectSettings::ground_cover`].
    quality: f32,
}

impl Look {
    fn reach(&self) -> f32 {
        self.def.distance * (0.5 + 0.5 * self.quality)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ChunkKey {
    cover: u16,
    tile: IVec2,
    chunk: UVec2,
}

#[derive(Default)]
struct Chunk {
    entity: Option<Entity>,
    /// What the entity was grown from: the change of its tile and its level.
    grown: Option<(u32, u8)>,
    task: Option<(u32, u8, Task<Grown>)>,
}

/// What grows in a chunk, relative to its middle.
enum Grown {
    Blades(Box<Mesh>),
    Objects(Vec<Place>),
    Nothing,
}

/// Where an object of a cover with a model stands.
#[derive(Debug, Clone, Copy)]
struct Place {
    at: Vec3,
    yaw: f32,
    scale: f32,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        grow.after(super::sync::sync_terrain)
            .after(TransformSystems::Propagate),
    );
}

/// The part of the cover the graphics settings let grow.
fn quality(settings: Option<&crate::graphics::GraphicsSettings>) -> f32 {
    settings.map_or(1.0, |settings| {
        settings.effects.ground_cover.clamp(0.0, 1.0)
    })
}

#[allow(clippy::too_many_arguments)]
fn grow(
    mut commands: Commands,
    mut terrains: Query<(
        Entity,
        &MgeTerrain,
        &TerrainTiles,
        Option<&mut TerrainCover>,
    )>,
    tile_assets: Res<Assets<MgeTerrainTile>>,
    mut events: MessageReader<AssetEvent<MgeTerrainTile>>,
    draft: Res<TerrainDraft>,
    settings: Option<Res<crate::graphics::GraphicsSettings>>,
    anchors: Query<&GlobalTransform, With<StreamAnchor>>,
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    places: Query<&GlobalTransform>,
    mut flat: FlatSources,
    mut winds: Winds,
    bases: Option<Res<Assets<StandardMaterial>>>,
) {
    let changed: HashSet<AssetId<MgeTerrainTile>> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } | AssetEvent::LoadedWithDependencies { id } => Some(*id),
            _ => None,
        })
        .collect();
    let quality = quality(settings.as_deref());
    let eyes = super::sync::eyes(&anchors, &cameras);
    for (entity, terrain, tiles, cover) in &mut terrains {
        let Some(mut cover) = cover else {
            if !terrain.def.cover.is_empty() {
                commands.entity(entity).insert(TerrainCover::default());
            }
            continue;
        };
        let cover = &mut *cover;
        let looks: Vec<Look> = (terrain.def.cover.iter().enumerate())
            .map(|(index, def)| Look {
                def: def.clamped(),
                source: terrain.cover.get(index).cloned().unwrap_or_default(),
                quality,
            })
            .collect();
        if looks != cover.looks {
            for chunk in cover.chunks.drain().map(|(_, chunk)| chunk) {
                if let Some(entity) = chunk.entity {
                    commands.entity(entity).try_despawn();
                }
            }
            cover.materials = (looks.iter())
                .map(|look| blade_material(&mut winds, &look.def).into_iter().collect())
                .collect();
            cover.looks = looks;
        }
        // tiles that changed grow anew, after the brush let go of them
        for (coord, handle) in &terrain.tiles {
            if changed.contains(&handle.id()) {
                cover.late.insert(*coord);
            }
        }
        if !draft.0 {
            for coord in std::mem::take(&mut cover.late) {
                *cover.tiles.entry(coord).or_default() += 1;
            }
        }
        // chunks of tiles that are gone go with them
        let present: HashMap<IVec2, Entity> = tiles.iter().collect();
        cover
            .chunks
            .retain(|key, _| present.contains_key(&key.tile));
        if cover.looks.is_empty() {
            continue;
        }
        let layout = terrain.layout();
        let across = (layout.tile_size / CHUNK).ceil().max(1.0) as u32;
        let size = layout.tile_size / across as f32;
        let mut wanted: Vec<(f32, ChunkKey, u8)> = Vec::new();
        for (coord, tile_entity) in &present {
            let Ok(place) = places.get(*tile_entity) else {
                continue;
            };
            let inverse = place.affine().inverse();
            let local_eyes: Vec<Vec2> = (eyes.iter())
                .map(|eye| inverse.transform_point3(*eye).xz())
                .collect();
            let half = layout.tile_size * 0.5;
            for (index, look) in cover.looks.iter().enumerate() {
                let reach = look.reach();
                if look.quality <= 0.0 || look.def.density <= 0.0 || reach <= 0.0 {
                    continue;
                }
                for x in 0..across {
                    for z in 0..across {
                        let low = Vec2::new(x as f32, z as f32) * size - half;
                        let high = low + size;
                        let middle = (low + high) / 2.0;
                        let near = (local_eyes.iter())
                            .map(|eye| eye.clamp(low, high).distance(*eye))
                            .fold(f32::INFINITY, f32::min);
                        let to_middle = (local_eyes.iter())
                            .map(|eye| eye.distance(middle))
                            .fold(f32::INFINITY, f32::min);
                        let key = ChunkKey {
                            cover: index as u16,
                            tile: *coord,
                            chunk: UVec2::new(x, z),
                        };
                        let chunk = cover.chunks.get(&key);
                        let shown = chunk
                            .is_some_and(|chunk| chunk.entity.is_some() || chunk.task.is_some());
                        let keep = if shown { reach + LET_GO } else { reach };
                        if near > keep {
                            continue;
                        }
                        // a level is kept a little beyond where it ends
                        let level_now = chunk.and_then(|chunk| chunk.grown.map(|(_, level)| level));
                        let edge = reach * NEAR;
                        let level = match level_now {
                            Some(0) if to_middle < edge + 4.0 => 0,
                            Some(1) if to_middle > edge - 4.0 => 1,
                            _ => u8::from(to_middle >= edge),
                        };
                        wanted.push((near, key, level));
                    }
                }
            }
        }
        // what is not wanted any more goes
        let wanted_keys: HashSet<ChunkKey> = wanted.iter().map(|(_, key, _)| *key).collect();
        cover.chunks.retain(|key, chunk| {
            let keep = wanted_keys.contains(key);
            if !keep && let Some(entity) = chunk.entity {
                commands.entity(entity).try_despawn();
            }
            keep
        });
        // what has grown is put down
        let keys: Vec<ChunkKey> = cover.chunks.keys().copied().collect();
        for key in keys {
            let chunk = cover.chunks.get_mut(&key).expect("the key was just taken");
            let Some((version, level, task)) = &mut chunk.task else {
                continue;
            };
            let Some(grown) = block_on(future::poll_once(task)) else {
                continue;
            };
            let (version, level) = (*version, *level);
            chunk.task = None;
            let Some(tile_entity) = present.get(&key.tile) else {
                continue;
            };
            let look = &cover.looks[key.cover as usize];
            let middle = chunk_middle(layout, size, key.chunk, &tile_assets, terrain, key.tile);
            let parts = match grown {
                Grown::Blades(mesh) => {
                    let (Some(meshes), Some(material)) = (
                        flat.meshes(),
                        cover.materials[key.cover as usize].first().cloned(),
                    ) else {
                        continue;
                    };
                    vec![(meshes.add(*mesh), material)]
                }
                Grown::Objects(objects) => {
                    let Some(Some(parts)) = flat.cover_parts(&look.source) else {
                        // the model is not there yet, it grows again later
                        continue;
                    };
                    let materials = &mut cover.materials[key.cover as usize];
                    model_parts(
                        &mut flat,
                        &mut winds,
                        bases.as_deref(),
                        materials,
                        &look.def,
                        &parts,
                        &objects,
                    )
                }
                Grown::Nothing => Vec::new(),
            };
            if let Some(old) = chunk.entity.take() {
                commands.entity(old).try_despawn();
            }
            chunk.grown = Some((version, level));
            if parts.is_empty() {
                continue;
            }
            let reach = look.reach();
            let range = VisibilityRange {
                start_margin: 0.0..0.0,
                end_margin: reach * 0.8..reach + size * 0.5,
                use_aabb: false,
            };
            let root = commands
                .spawn((
                    Name::new(format!("{} {}", look.def.name, key.chunk)),
                    CoverChunk {
                        cover: key.cover,
                        tile: key.tile,
                    },
                    Transform::from_translation(middle),
                    Visibility::default(),
                    ChildOf(*tile_entity),
                ))
                .id();
            for (mesh, material) in parts {
                commands.spawn((
                    Mesh3d(mesh),
                    MeshMaterial3d(material),
                    CoverMesh,
                    NotShadowCaster,
                    range.clone(),
                    ChildOf(root),
                ));
            }
            chunk.entity = Some(root);
        }
        // what is wanted and not grown starts to grow, the nearest first
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut growing = cover.growing();
        for (_, key, level) in wanted {
            if growing >= GROWING {
                break;
            }
            let version = cover.tiles.get(&key.tile).copied().unwrap_or_default();
            let chunk = cover.chunks.entry(key).or_default();
            let fresh = chunk.grown == Some((version, level));
            let started = chunk
                .task
                .as_ref()
                .is_some_and(|(at, at_level, _)| (*at, *at_level) == (version, level));
            if fresh || started {
                continue;
            }
            let Some(tile) = (terrain.tiles.get(&key.tile))
                .and_then(|handle| tile_assets.get(handle))
                .filter(|tile| tile.tile.fits(layout.cells))
                .map(|tile| tile.tile.clone())
            else {
                continue;
            };
            let look = cover.looks[key.cover as usize].clone();
            let model = !matches!(look.source, ScatterSource::Missing);
            let task = AsyncComputeTaskPool::get().spawn(async move {
                let objects = places_in(layout, &tile, &look, key, size, level);
                let middle = middle_of(layout, &tile, size, key.chunk);
                match (objects.is_empty(), model) {
                    (true, _) => Grown::Nothing,
                    (false, true) => Grown::Objects(
                        objects
                            .into_iter()
                            .map(|place| Place {
                                at: place.at - middle,
                                ..place
                            })
                            .collect(),
                    ),
                    (false, false) => Grown::Blades(Box::new(blades(
                        &look, &objects, middle, level, &tile, layout,
                    ))),
                }
            });
            chunk.task = Some((version, level, task));
            growing += 1;
        }
    }
}

/// The material of the blades of a cover: the colour is in their vertices.
fn blade_material(winds: &mut Winds, def: &GroundCoverDef) -> Option<Handle<WindMaterial>> {
    winds.grass(
        StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.85,
            reflectance: 0.15,
            double_sided: true,
            cull_mode: None,
            ..default()
        },
        def.sway,
    )
}

/// Where the middle of a chunk is below its tile, on the ground.
fn middle_of(layout: TileLayout, tile: &TerrainTile, size: f32, chunk: UVec2) -> Vec3 {
    let corner = (chunk.as_vec2() + 0.5) * size;
    let (height, _) = surface(layout, tile, corner);
    let half = layout.tile_size * 0.5;
    Vec3::new(corner.x - half, height, corner.y - half)
}

fn chunk_middle(
    layout: TileLayout,
    size: f32,
    chunk: UVec2,
    tiles: &Assets<MgeTerrainTile>,
    terrain: &MgeTerrain,
    coord: IVec2,
) -> Vec3 {
    match terrain
        .tiles
        .get(&coord)
        .and_then(|handle| tiles.get(handle))
    {
        Some(tile) if tile.tile.fits(layout.cells) => middle_of(layout, &tile.tile, size, chunk),
        _ => {
            let corner = (chunk.as_vec2() + 0.5) * size - layout.tile_size * 0.5;
            Vec3::new(corner.x, 0.0, corner.y)
        }
    }
}

/// A number from 0 to 1 that only depends on its seeds.
fn hash(seeds: [u32; 5], salt: u32) -> f32 {
    let mut h = 0x9e37_79b9u32 ^ salt.wrapping_mul(0x85eb_ca6b);
    for seed in seeds {
        h ^= seed;
        h = h.wrapping_mul(0x27d4_eb2d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x1656_67b1);
        h ^= h >> 13;
    }
    (h >> 8) as f32 / (1 << 24) as f32
}

/// How much of a layer is painted at a point of a tile, from 0 to 1.
fn weight_at(layout: TileLayout, tile: &TerrainTile, layer: u8, point: Vec2) -> f32 {
    let samples = layout.cells as i32 + 1;
    let local = (point / layout.cell_size()).clamp(Vec2::ZERO, Vec2::splat(layout.cells as f32));
    let cell = local
        .floor()
        .as_ivec2()
        .min(IVec2::splat(samples - 2))
        .max(IVec2::ZERO);
    let f = local - cell.as_vec2();
    let at = |x: i32, z: i32| {
        tile.weight(layer, ((cell.x + x) + (cell.y + z) * samples) as usize) as f32 / 255.0
    };
    let bottom = at(0, 0) + (at(1, 0) - at(0, 0)) * f.x;
    let top = at(0, 1) + (at(1, 1) - at(0, 1)) * f.x;
    bottom + (top - bottom) * f.y
}

/// Where a cover grows in a chunk, below the tile.
fn places_in(
    layout: TileLayout,
    tile: &TerrainTile,
    look: &Look,
    key: ChunkKey,
    size: f32,
    level: u8,
) -> Vec<Place> {
    let def = &look.def;
    let model = !matches!(look.source, ScatterSource::Missing);
    let most = if model { MOST_OBJECTS } else { MOST_BLADES };
    let thin = if level == 0 { 1.0 } else { THIN };
    // never more than a chunk holds: then they stand farther apart
    let density = (def.density * look.quality).min(most as f32 / (size * size));
    if density <= 0.0 {
        return Vec::new();
    }
    let spacing = 1.0 / density.sqrt();
    let low = key.chunk.as_vec2() * size;
    let high = (low + size).min(Vec2::splat(layout.tile_size));
    // the grid is the same for the whole tile, so chunks meet without seams
    let first = (low / spacing).floor().as_ivec2();
    let last = (high / spacing).ceil().as_ivec2();
    let half = layout.tile_size * 0.5;
    let cells = layout.cells as usize;
    let steep = def.max_slope.to_radians().cos();
    let seeds = |x: i32, z: i32| {
        [
            key.cover as u32,
            key.tile.x as u32,
            key.tile.y as u32,
            x as u32,
            z as u32,
        ]
    };
    let mut places = Vec::new();
    for z in first.y..last.y {
        for x in first.x..last.x {
            let seed = seeds(x, z);
            if hash(seed, 7) > thin {
                continue;
            }
            let point =
                (Vec2::new(x as f32, z as f32) + Vec2::new(hash(seed, 1), hash(seed, 2))) * spacing;
            if point.cmplt(low).any() || point.cmpge(high).any() {
                continue;
            }
            let weight = weight_at(layout, tile, def.layer, point);
            if weight < def.min_weight.max(1.0e-3) || hash(seed, 3) > weight {
                continue;
            }
            let cell = (point / layout.cell_size())
                .as_uvec2()
                .min(UVec2::splat(layout.cells - 1));
            if tile.is_hole(cell.x as usize + cell.y as usize * cells) {
                continue;
            }
            let (height, normal) = surface(layout, tile, point);
            if normal.y < steep {
                continue;
            }
            let scale = 1.0 + def.size_spread * (hash(seed, 4) * 2.0 - 1.0);
            places.push(Place {
                at: Vec3::new(point.x - half, height, point.y - half),
                yaw: hash(seed, 5) * std::f32::consts::TAU,
                scale,
            });
        }
    }
    places
}

/// One mesh of the blades of a chunk, around its middle. Every blade is
/// five vertices: two at its foot, two half up and its tip.
fn blades(
    look: &Look,
    places: &[Place],
    middle: Vec3,
    level: u8,
    tile: &TerrainTile,
    layout: TileLayout,
) -> Mesh {
    let def = &look.def;
    let wide = if level == 0 { 1.0 } else { 1.0 / THIN.sqrt() };
    let count = places.len();
    let mut positions = Vec::with_capacity(count * 5);
    let mut normals = Vec::with_capacity(count * 5);
    let mut colors = Vec::with_capacity(count * 5);
    let mut heights = Vec::with_capacity(count * 5);
    let mut uvs = Vec::with_capacity(count * 5);
    let mut indices = Vec::with_capacity(count * 9);
    let base = Vec3::from(def.base_color);
    let tip = Vec3::from(def.tip_color);
    let half = layout.tile_size * 0.5;
    for (index, place) in places.iter().enumerate() {
        let seed = [
            index as u32,
            place.at.x.to_bits(),
            place.at.z.to_bits(),
            0,
            0,
        ];
        let tall = def.height * place.scale;
        let width = def.width * place.scale * wide;
        let side = Vec3::new(place.yaw.cos(), 0.0, place.yaw.sin());
        // blades lean a little, each its own way
        let lean_way = Vec3::new(-side.z, 0.0, side.x) * (hash(seed, 6) - 0.5) * 0.6 * tall;
        let (_, normal) = surface(
            layout,
            tile,
            Vec2::new(place.at.x + half, place.at.z + half),
        );
        let shade = 1.0 + def.color_spread * (hash(seed, 8) * 2.0 - 1.0);
        let hue = Vec3::new(1.0 + def.color_spread * (hash(seed, 9) - 0.5), 1.0, 1.0);
        let foot = place.at - middle;
        let start = positions.len() as u32;
        let rows = [(0.0, 0.5), (0.5, 0.35), (1.0, 0.0)];
        for (up, narrow) in rows {
            let at = foot + Vec3::Y * tall * up + lean_way * up * up;
            let color = (base.lerp(tip, up) * shade * hue).max(Vec3::ZERO);
            let sides: &[f32] = if narrow > 0.0 { &[-1.0, 1.0] } else { &[0.0] };
            for sign in sides {
                positions.push((at + side * width * narrow * sign).to_array());
                normals.push(normal.to_array());
                colors.push([color.x, color.y, color.z, 1.0]);
                heights.push([tall, up]);
                uvs.push([0.5 + sign * 0.5, 1.0 - up]);
            }
        }
        indices.extend([0, 1, 2, 1, 3, 2, 2, 3, 4].map(|corner| start + corner));
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    // the shaders want a first uv where there is a second
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, heights);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// The meshes of the objects of a chunk, one per part of the model, each
/// with every object in it.
fn model_parts(
    flat: &mut FlatSources,
    winds: &mut Winds,
    bases: Option<&Assets<StandardMaterial>>,
    materials: &mut Vec<Handle<WindMaterial>>,
    def: &GroundCoverDef,
    parts: &[FlatPart],
    objects: &[Place],
) -> Vec<(Handle<Mesh>, Handle<WindMaterial>)> {
    let Some(meshes) = flat.meshes() else {
        return Vec::new();
    };
    // how high the model reaches, its foot is where it stands
    let mut foot = f32::INFINITY;
    let mut top = f32::NEG_INFINITY;
    for (mesh, _, local) in parts {
        if let Some(VertexAttributeValues::Float32x3(points)) = meshes
            .get(mesh)
            .and_then(|mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION))
        {
            for point in points {
                let y = local.transform_point(Vec3::from(*point)).y;
                foot = foot.min(y);
                top = top.max(y);
            }
        }
    }
    if !foot.is_finite() {
        return Vec::new();
    }
    let tall = (top - foot).max(1.0e-3);
    let mut out = Vec::new();
    for (index, (mesh, material, local)) in parts.iter().enumerate() {
        let Some(source) = meshes.get(mesh) else {
            continue;
        };
        let Some(merged) = merge_objects(source, local, objects, foot, tall) else {
            continue;
        };
        // the material of every part sways as grass does, made once
        if materials.len() <= index + 1 {
            let Some(base) = bases.and_then(|bases| bases.get(material)) else {
                continue;
            };
            let Some(wind) = winds.grass(base.clone(), def.sway) else {
                continue;
            };
            materials.resize(index + 2, wind.clone());
            materials[index + 1] = wind;
        }
        out.push((meshes.add(merged), materials[index + 1].clone()));
    }
    out
}

/// A mesh with a copy of `source` for every object.
fn merge_objects(
    source: &Mesh,
    local: &Transform,
    objects: &[Place],
    foot: f32,
    tall: f32,
) -> Option<Mesh> {
    if source.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let Some(VertexAttributeValues::Float32x3(points)) = source.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return None;
    };
    let normals = match source.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(normals)) if normals.len() == points.len() => {
            Some(normals)
        }
        _ => None,
    };
    let uvs = match source.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(uvs)) if uvs.len() == points.len() => Some(uvs),
        _ => None,
    };
    let indices: Vec<u32> = match source.indices() {
        Some(indices) => indices.iter().map(|index| index as u32).collect(),
        None => (0..points.len() as u32).collect(),
    };
    let total = points.len() * objects.len();
    if total > u32::MAX as usize / 2 {
        return None;
    }
    let mut out_points = Vec::with_capacity(total);
    let mut out_normals = Vec::with_capacity(if normals.is_some() { total } else { 0 });
    let mut out_uvs = Vec::with_capacity(if uvs.is_some() { total } else { 0 });
    let mut out_heights = Vec::with_capacity(total);
    let mut out_indices = Vec::with_capacity(indices.len() * objects.len());
    for object in objects {
        let place = Transform::from_translation(object.at)
            .with_rotation(Quat::from_rotation_y(object.yaw))
            .with_scale(Vec3::splat(object.scale))
            * *local;
        let start = out_points.len() as u32;
        for point in points {
            let model = local.transform_point(Vec3::from(*point));
            out_points.push(place.transform_point(Vec3::from(*point)).to_array());
            out_heights.push([
                tall * object.scale,
                ((model.y - foot) / tall).clamp(0.0, 1.0),
            ]);
        }
        if let Some(normals) = normals {
            out_normals.extend(normals.iter().map(|normal| {
                (place.rotation * Vec3::from(*normal))
                    .normalize_or(Vec3::Y)
                    .to_array()
            }));
        }
        if let Some(uvs) = uvs {
            out_uvs.extend_from_slice(uvs);
        }
        out_indices.extend(indices.iter().map(|index| start + index));
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, out_points);
    if normals.is_some() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, out_normals);
    }
    // the shaders want a first uv where there is a second
    if uvs.is_none() {
        out_uvs = vec![[0.0, 0.0]; out_heights.len()];
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, out_uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, out_heights);
    mesh.insert_indices(Indices::U32(out_indices));
    if normals.is_none() {
        mesh.compute_smooth_normals();
    }
    Some(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_tile(layout: TileLayout, layers: &[(u8, u8)]) -> TerrainTile {
        let samples = ((layout.cells + 1) * (layout.cells + 1)) as usize;
        TerrainTile {
            heights: vec![2.0; samples],
            layer_ids: layers.iter().map(|(layer, _)| *layer).collect(),
            weights: layers
                .iter()
                .flat_map(|(_, weight)| vec![*weight; samples])
                .collect(),
            holes: vec![0; ((layout.cells * layout.cells) as usize).div_ceil(8)],
            instances: Vec::new(),
        }
    }

    fn look(def: GroundCoverDef) -> Look {
        Look {
            def,
            source: ScatterSource::Missing,
            quality: 1.0,
        }
    }

    const LAYOUT: TileLayout = TileLayout {
        tile_size: 32.0,
        cells: 16,
    };

    fn key(chunk: UVec2) -> ChunkKey {
        ChunkKey {
            cover: 0,
            tile: IVec2::ZERO,
            chunk,
        }
    }

    #[test]
    fn grass_grows_as_densely_as_asked_where_its_layer_is() {
        let tile = flat_tile(LAYOUT, &[]);
        let grass = look(GroundCoverDef {
            density: 10.0,
            ..default()
        });
        let places = places_in(LAYOUT, &tile, &grass, key(UVec2::ZERO), CHUNK, 0);
        let expected = 10.0 * CHUNK * CHUNK;
        assert!(
            (places.len() as f32 - expected).abs() < expected * 0.05,
            "{}",
            places.len()
        );
        // inside the chunk, on the ground, below the tile middle
        assert!(
            places
                .iter()
                .all(|place| place.at.x >= -16.0 && place.at.x < 0.0 && place.at.y == 2.0)
        );
        // and the same every time
        let again = places_in(LAYOUT, &tile, &grass, key(UVec2::ZERO), CHUNK, 0);
        assert_eq!(places.len(), again.len());
        assert_eq!(places[7].at, again[7].at);
    }

    #[test]
    fn nothing_grows_where_its_layer_is_not_or_thin() {
        let grass = look(GroundCoverDef {
            layer: 1,
            min_weight: 0.5,
            ..default()
        });
        let bare = flat_tile(LAYOUT, &[(0, 255)]);
        assert!(places_in(LAYOUT, &bare, &grass, key(UVec2::ZERO), CHUNK, 0).is_empty());
        let thin = flat_tile(LAYOUT, &[(0, 155), (1, 100)]);
        assert!(places_in(LAYOUT, &thin, &grass, key(UVec2::ZERO), CHUNK, 0).is_empty());
        let half = flat_tile(LAYOUT, &[(0, 0), (1, 191)]);
        let some = places_in(LAYOUT, &half, &grass, key(UVec2::ZERO), CHUNK, 0).len();
        let full = places_in(
            LAYOUT,
            &flat_tile(LAYOUT, &[(1, 255)]),
            &grass,
            key(UVec2::ZERO),
            CHUNK,
            0,
        )
        .len();
        assert!(some > full / 2 && some < full, "{some} of {full}");
    }

    #[test]
    fn nothing_grows_in_holes_or_on_cliffs() {
        let grass = look(GroundCoverDef::default());
        let mut holed = flat_tile(LAYOUT, &[]);
        holed.holes.fill(0xff);
        assert!(places_in(LAYOUT, &holed, &grass, key(UVec2::ZERO), CHUNK, 0).is_empty());
        let mut steep = flat_tile(LAYOUT, &[]);
        let samples = LAYOUT.cells as usize + 1;
        for (index, height) in steep.heights.iter_mut().enumerate() {
            *height = (index % samples) as f32 * LAYOUT.cell_size() * 2.0;
        }
        assert!(places_in(LAYOUT, &steep, &grass, key(UVec2::ZERO), CHUNK, 0).is_empty());
    }

    #[test]
    fn far_chunks_grow_thinner_and_a_chunk_has_a_limit() {
        let tile = flat_tile(LAYOUT, &[]);
        let grass = look(GroundCoverDef::default());
        let near = places_in(LAYOUT, &tile, &grass, key(UVec2::ONE), CHUNK, 0).len();
        let far = places_in(LAYOUT, &tile, &grass, key(UVec2::ONE), CHUNK, 1).len();
        let ratio = far as f32 / near as f32;
        assert!((ratio - THIN).abs() < 0.05, "{ratio}");
        let dense = look(GroundCoverDef {
            density: GroundCoverDef::MAX_DENSITY,
            ..default()
        });
        assert!(places_in(LAYOUT, &tile, &dense, key(UVec2::ZERO), CHUNK, 0).len() <= MOST_BLADES);
    }

    #[test]
    fn a_blade_carries_its_height_for_the_wind() {
        let tile = flat_tile(LAYOUT, &[]);
        let grass = look(GroundCoverDef::default());
        let places = vec![Place {
            at: Vec3::new(1.0, 2.0, 1.0),
            yaw: 0.3,
            scale: 1.0,
        }];
        let mesh = blades(&grass, &places, Vec3::new(0.0, 2.0, 0.0), 0, &tile, LAYOUT);
        assert_eq!(mesh.count_vertices(), 5);
        let Some(VertexAttributeValues::Float32x2(heights)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1)
        else {
            panic!("no heights");
        };
        assert_eq!(heights[0], [grass.def.height, 0.0]);
        assert_eq!(heights[4], [grass.def.height, 1.0]);
        let Some(VertexAttributeValues::Float32x3(points)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("no points");
        };
        assert!((points[0][1]).abs() < 1.0e-5);
        assert!((points[4][1] - grass.def.height).abs() < 1.0e-5);
    }

    #[test]
    fn objects_are_merged_with_their_height() {
        let source = Mesh::from(Cuboid::new(1.0, 2.0, 1.0));
        let objects = [
            Place {
                at: Vec3::ZERO,
                yaw: 0.0,
                scale: 1.0,
            },
            Place {
                at: Vec3::new(3.0, 0.0, 0.0),
                yaw: 1.0,
                scale: 0.5,
            },
        ];
        let local = Transform::from_xyz(0.0, 1.0, 0.0);
        let merged = merge_objects(&source, &local, &objects, 0.0, 2.0).unwrap();
        assert_eq!(merged.count_vertices(), source.count_vertices() * 2);
        let Some(VertexAttributeValues::Float32x2(heights)) =
            merged.attribute(Mesh::ATTRIBUTE_UV_1)
        else {
            panic!("no heights");
        };
        assert!(heights.iter().all(|[_, up]| (0.0..=1.0).contains(up)));
        assert!(heights.iter().any(|[tall, _]| *tall == 1.0));
    }
}
