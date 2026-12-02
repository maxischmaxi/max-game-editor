//! Keeps the tile entities of a spawned terrain in line with its tile assets.

use bevy::asset::AssetId;
use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::system::SystemParam;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot};
use mge_format::{ScatterInstance, TerrainDef, TerrainTile};

use super::field::march;
use super::material::TerrainLook;
use super::mesh::{TileLayout, build_tile_mesh};
use crate::assets::{Deps, MgeMaterial, MgePrefab, MgeTerrainTile};
use crate::components::PrefabRoot;

/// Detail levels of a tile, each one halves the resolution.
pub const TERRAIN_LODS: usize = 3;

/// Terrain of a spawned map, lives on the map root.
///
/// Its tiles are child entities of the root. Replace a tile handle or change
/// a tile asset and the affected tiles are rebuilt.
#[derive(Component, Debug, Clone)]
#[require(TerrainTiles, TerrainLook)]
pub struct MgeTerrain {
    pub def: TerrainDef,
    pub tiles: HashMap<IVec2, Handle<MgeTerrainTile>>,
    /// Material of every layer, in the order of `def.layers`.
    pub materials: Vec<Option<Handle<MgeMaterial>>>,
    /// What every scatter kind spawns, in the order of `def.scatter`.
    pub scatter: Vec<ScatterSource>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum ScatterSource {
    #[default]
    Missing,
    Prefab(Handle<MgePrefab>),
    Model(Handle<WorldAsset>),
}

impl MgeTerrain {
    pub fn new(def: &TerrainDef, deps: &Deps) -> Self {
        let materials = def
            .layers
            .iter()
            .map(|layer| {
                let material = layer.material.as_ref()?;
                deps.materials.get(material).cloned()
            })
            .collect();
        let scatter = def
            .scatter
            .iter()
            .map(|kind| {
                let Some(source) = &kind.source else {
                    return ScatterSource::Missing;
                };
                if let Some(prefab) = deps.prefabs.get(source) {
                    ScatterSource::Prefab(prefab.clone())
                } else if let Some(scene) = deps.scenes.get(&(source.clone(), 0)) {
                    ScatterSource::Model(scene.clone())
                } else {
                    ScatterSource::Missing
                }
            })
            .collect();
        Self {
            def: def.clone(),
            tiles: deps.tiles.clone(),
            materials,
            scatter,
        }
    }

    pub fn layout(&self) -> TileLayout {
        TileLayout::of(&self.def)
    }
}

/// The tile entities of a terrain.
#[derive(Component, Debug, Default)]
pub struct TerrainTiles {
    layout: Option<TileLayout>,
    tiles: HashMap<IVec2, TileState>,
    /// What the scattered objects were built from.
    kinds: Vec<ScatterLook>,
}

/// The parts of a scatter kind its spawned objects depend on.
#[derive(Debug, Clone, PartialEq)]
struct ScatterLook {
    source: ScatterSource,
    align_to_normal: f32,
    cull_distance: f32,
}

#[derive(Debug)]
struct TileState {
    entity: Entity,
    asset: AssetId<MgeTerrainTile>,
    meshes: Vec<Handle<Mesh>>,
    /// Parent of the objects of every scatter kind, made on demand.
    holders: Vec<Option<Entity>>,
    placed: Vec<Placed>,
}

/// A scattered object as it was spawned.
#[derive(Debug)]
struct Placed {
    instance: ScatterInstance,
    entity: Option<Entity>,
    transform: Transform,
}

impl TerrainTiles {
    /// Entity of the tile at a coordinate.
    pub fn entity(&self, coord: IVec2) -> Option<Entity> {
        self.tiles.get(&coord).map(|tile| tile.entity)
    }

    pub fn iter(&self) -> impl Iterator<Item = (IVec2, Entity)> + '_ {
        self.tiles.iter().map(|(coord, tile)| (*coord, tile.entity))
    }
}

/// A tile of a terrain, child of the map root and placed at the tile's center.
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform, Visibility)]
pub struct TerrainTileEntity {
    pub terrain: Entity,
    pub coord: IVec2,
}

/// An entity that renders one detail level of a tile.
#[derive(Component, Debug, Clone, Copy)]
pub struct TerrainSurface {
    pub terrain: Entity,
}

/// Parent of the scattered objects of one kind on one tile.
///
/// Hidden while every 3d camera is further away than `cull_distance`.
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform, Visibility)]
pub struct TerrainScatter {
    pub kind: u16,
    /// Zero keeps the objects visible at any distance.
    pub cull_distance: f32,
    /// Furthest an object can be from the holder.
    reach: f32,
}

/// Physics-engine independent collider of a tile: a heightfield centered on the entity.
///
/// Inserted again whenever the heights or holes of the tile change.
#[derive(Component, Debug, Clone)]
pub struct MgeTerrainCollider {
    pub tile: Handle<MgeTerrainTile>,
    pub layout: TileLayout,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (
            sync_terrain,
            cull_scatter.run_if(any_with_component::<TerrainScatter>),
        ),
    )
    .add_observer(despawn_tiles);
}

fn cull_scatter(
    cameras: Query<&GlobalTransform, With<Camera3d>>,
    mut holders: Query<(&TerrainScatter, &GlobalTransform, &mut Visibility)>,
) {
    for (scatter, transform, mut visibility) in &mut holders {
        let limit = scatter.cull_distance + scatter.reach;
        let near = scatter.cull_distance <= 0.0
            || cameras.is_empty()
            || cameras.iter().any(|camera| {
                camera
                    .translation()
                    .distance_squared(transform.translation())
                    <= limit * limit
            });
        let wanted = if near {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }
}

/// Height and normal of a tile at a position measured from its corner, holes ignored.
fn surface(layout: TileLayout, tile: &TerrainTile, position: Vec2) -> (f32, Vec3) {
    let cells = layout.cells as i32;
    let local = position / layout.cell_size();
    let cell = local
        .floor()
        .as_ivec2()
        .clamp(IVec2::ZERO, IVec2::splat(cells - 1));
    let f = (local - cell.as_vec2()).clamp(Vec2::ZERO, Vec2::ONE);
    let at = |x: i32, z: i32| tile.heights[(cell.x + x + (cell.y + z) * (cells + 1)) as usize];
    let (h00, h10, h01, h11) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
    let size = layout.cell_size();
    // same split as the mesh and the collider
    if f.x + f.y <= 1.0 {
        (
            h00 + f.x * (h10 - h00) + f.y * (h01 - h00),
            Vec3::new(h00 - h10, size, h00 - h01).normalize(),
        )
    } else {
        (
            h11 + (1.0 - f.x) * (h01 - h11) + (1.0 - f.y) * (h10 - h11),
            Vec3::new(h01 - h11, size, h10 - h11).normalize(),
        )
    }
}

/// Brings the scattered objects of a tile in line with its data.
fn place_scatter(
    commands: &mut Commands,
    layout: TileLayout,
    tile: &TerrainTile,
    state: &mut TileState,
    kinds: &[ScatterLook],
    rebuild: bool,
) {
    // sculpting and adding objects keep what is there, anything else starts over
    let grown = !rebuild
        && state.placed.len() <= tile.instances.len()
        && state
            .placed
            .iter()
            .zip(&tile.instances)
            .all(|(placed, instance)| placed.instance == *instance);
    if rebuild {
        for holder in state.holders.drain(..).flatten() {
            commands.entity(holder).try_despawn();
        }
        state.placed.clear();
    } else if !grown {
        for entity in state.placed.drain(..).filter_map(|placed| placed.entity) {
            commands.entity(entity).try_despawn();
        }
    }
    state.holders.resize(kinds.len(), None);
    let kept = state.placed.len();
    let half = layout.tile_size * 0.5;
    for (index, instance) in tile.instances.iter().enumerate() {
        let kind = usize::from(instance.kind);
        let look = kinds.get(kind);
        let (height, normal) = surface(layout, tile, Vec2::new(instance.x, instance.z));
        let lean = Quat::IDENTITY.slerp(
            Quat::from_rotation_arc(Vec3::Y, normal),
            look.map_or(0.0, |look| look.align_to_normal),
        );
        let transform = Transform {
            translation: Vec3::new(instance.x - half, height, instance.z - half),
            rotation: lean * Quat::from_rotation_y(instance.yaw),
            scale: Vec3::splat(instance.scale),
        };
        if index < kept {
            let placed = &mut state.placed[index];
            if placed.transform != transform {
                placed.transform = transform;
                if let Some(entity) = placed.entity {
                    commands.entity(entity).insert(transform);
                }
            }
            continue;
        }
        let entity = look
            .filter(|look| look.source != ScatterSource::Missing)
            .map(|look| {
                let holder = match state.holders[kind] {
                    Some(holder) => holder,
                    None => {
                        let holder = commands
                            .spawn((
                                TerrainScatter {
                                    kind: instance.kind,
                                    cull_distance: look.cull_distance,
                                    reach: layout.tile_size * std::f32::consts::FRAC_1_SQRT_2,
                                },
                                ChildOf(state.entity),
                            ))
                            .id();
                        state.holders[kind] = Some(holder);
                        holder
                    }
                };
                let mut object =
                    commands.spawn((transform, Visibility::default(), ChildOf(holder)));
                match &look.source {
                    ScatterSource::Prefab(prefab) => object.insert(PrefabRoot(prefab.clone())),
                    ScatterSource::Model(model) => object.insert(WorldAssetRoot(model.clone())),
                    ScatterSource::Missing => &mut object,
                };
                object.id()
            });
        state.placed.push(Placed {
            instance: *instance,
            entity,
            transform,
        });
    }
}

fn despawn_tiles(
    remove: On<Remove<MgeTerrain>>,
    mut terrains: Query<&mut TerrainTiles>,
    mut commands: Commands,
) {
    let Ok(mut state) = terrains.get_mut(remove.entity) else {
        return;
    };
    for (_, tile) in state.tiles.drain() {
        commands.entity(tile.entity).try_despawn();
    }
    state.layout = None;
}

fn lod_range(layout: TileLayout, lod: usize, lods: usize) -> Option<VisibilityRange> {
    if lods < 2 {
        return None;
    }
    let margin = layout.tile_size * 0.5;
    let edge = |index: usize| {
        let start = layout.tile_size * 4.0 * (1 << index) as f32;
        start..start + margin
    };
    Some(VisibilityRange {
        start_margin: if lod == 0 { 0.0..0.0 } else { edge(lod - 1) },
        end_margin: if lod + 1 == lods {
            f32::MAX..f32::MAX
        } else {
            edge(lod)
        },
        use_aabb: false,
    })
}

pub(crate) fn sync_terrain(
    mut commands: Commands,
    mut events: MessageReader<AssetEvent<MgeTerrainTile>>,
    assets: Res<Assets<MgeTerrainTile>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut terrains: Query<(Entity, Ref<MgeTerrain>, &mut TerrainTiles)>,
) {
    let changed: HashSet<AssetId<MgeTerrainTile>> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Added { id }
            | AssetEvent::Modified { id }
            | AssetEvent::LoadedWithDependencies { id } => Some(*id),
            _ => None,
        })
        .collect();
    for (root, terrain, mut state) in &mut terrains {
        let waiting = terrain.tiles.len() != state.tiles.len();
        if !terrain.is_changed() && !waiting && changed.is_empty() {
            continue;
        }
        let layout = terrain.layout();
        if state.layout != Some(layout) {
            for (_, tile) in state.tiles.drain() {
                commands.entity(tile.entity).try_despawn();
            }
            state.layout = Some(layout);
        }
        let lods: Vec<u32> = (0..TERRAIN_LODS as u32)
            .map(|lod| layout.stride(lod))
            .enumerate()
            .take_while(|(lod, stride)| *lod == 0 || *stride > 1)
            .map(|(_, stride)| stride)
            .collect();

        // tiles whose own data changed, their neighbours only need new normals
        let mut own: HashSet<IVec2> = HashSet::default();
        let gone: Vec<IVec2> = state
            .tiles
            .iter()
            .filter(|(coord, tile)| {
                terrain.tiles.get(*coord).map(|handle| handle.id()) != Some(tile.asset)
            })
            .map(|(coord, _)| *coord)
            .collect();
        for coord in gone {
            if let Some(tile) = state.tiles.remove(&coord) {
                commands.entity(tile.entity).try_despawn();
            }
            own.insert(coord);
        }
        for (coord, handle) in &terrain.tiles {
            let Some(asset) = assets.get(handle) else {
                continue;
            };
            if !asset.tile.fits(layout.cells) {
                if !state.tiles.contains_key(coord) && changed.contains(&handle.id()) {
                    warn!("terrain tile {coord} does not match the terrain's resolution");
                }
                continue;
            }
            if let Some(tile) = state.tiles.get(coord) {
                if changed.contains(&handle.id()) {
                    own.insert(*coord);
                    commands.entity(tile.entity).insert(MgeTerrainCollider {
                        tile: handle.clone(),
                        layout,
                    });
                }
                continue;
            }
            let entity = commands
                .spawn((
                    Name::new(format!("terrain {} {}", coord.x, coord.y)),
                    TerrainTileEntity {
                        terrain: root,
                        coord: *coord,
                    },
                    Transform::from_translation(layout.center(*coord)),
                    MgeTerrainCollider {
                        tile: handle.clone(),
                        layout,
                    },
                    ChildOf(root),
                ))
                .id();
            let tile_meshes: Vec<Handle<Mesh>> = lods
                .iter()
                .enumerate()
                .map(|(lod, _)| {
                    let mesh = meshes.reserve_handle();
                    let surface = (Mesh3d(mesh.clone()), TerrainSurface { terrain: root });
                    let mut target = if lod == 0 {
                        commands.entity(entity)
                    } else {
                        commands.spawn((
                            Transform::default(),
                            Visibility::default(),
                            ChildOf(entity),
                        ))
                    };
                    target.insert(surface);
                    if let Some(range) = lod_range(layout, lod, lods.len()) {
                        target.insert(range);
                    }
                    mesh
                })
                .collect();
            state.tiles.insert(
                *coord,
                TileState {
                    entity,
                    asset: handle.id(),
                    meshes: tile_meshes,
                    holders: Vec::new(),
                    placed: Vec::new(),
                },
            );
            own.insert(*coord);
        }

        let mut dirty = own.clone();
        for coord in &own {
            for z in -1..=1 {
                for x in -1..=1 {
                    dirty.insert(*coord + IVec2::new(x, z));
                }
            }
        }
        let tile_at = |coord: IVec2| -> Option<&TerrainTile> {
            let tile = &assets.get(terrain.tiles.get(&coord)?)?.tile;
            tile.fits(layout.cells).then_some(tile)
        };
        for coord in dirty {
            let (Some(tile_state), Some(tile)) = (state.tiles.get(&coord), tile_at(coord)) else {
                continue;
            };
            for (handle, stride) in tile_state.meshes.iter().zip(&lods) {
                let mesh = build_tile_mesh(layout, tile, |offset| tile_at(coord + offset), *stride);
                let _ = meshes.insert(handle.id(), mesh);
            }
        }

        let kinds: Vec<ScatterLook> = terrain
            .def
            .scatter
            .iter()
            .zip(&terrain.scatter)
            .map(|(kind, source)| ScatterLook {
                source: source.clone(),
                align_to_normal: kind.align_to_normal,
                cull_distance: kind.cull_distance,
            })
            .collect();
        let rebuild = state.kinds != kinds;
        if !rebuild && own.is_empty() {
            continue;
        }
        let state = &mut *state;
        state.kinds = kinds;
        let coords: Vec<IVec2> = if rebuild {
            state.tiles.keys().copied().collect()
        } else {
            own.into_iter().collect()
        };
        for coord in coords {
            if let (Some(tile_state), Some(tile)) = (state.tiles.get_mut(&coord), tile_at(coord)) {
                place_scatter(
                    &mut commands,
                    layout,
                    tile,
                    tile_state,
                    &state.kinds,
                    rebuild,
                );
            }
        }
    }
}

/// Queries the terrain of every spawned map, in world space.
#[derive(SystemParam)]
pub struct Terrain<'w, 's> {
    terrains: Query<'w, 's, (&'static MgeTerrain, &'static GlobalTransform)>,
    tiles: Res<'w, Assets<MgeTerrainTile>>,
}

impl Terrain<'_, '_> {
    /// Height and normal of one terrain at a position in its own space.
    fn sample(&self, terrain: &MgeTerrain, position: Vec2) -> Option<(f32, Vec3)> {
        let layout = terrain.layout();
        let coord = (position / layout.tile_size).floor().as_ivec2();
        let tile = &self.tiles.get(terrain.tiles.get(&coord)?)?.tile;
        if !tile.fits(layout.cells) {
            return None;
        }
        let cells = layout.cells as i32;
        let local = position - coord.as_vec2() * layout.tile_size;
        let cell = (local / layout.cell_size())
            .floor()
            .as_ivec2()
            .clamp(IVec2::ZERO, IVec2::splat(cells - 1));
        if tile.is_hole((cell.x + cell.y * cells) as usize) {
            return None;
        }
        Some(surface(layout, tile, local))
    }

    fn hit(&self, x: f32, z: f32) -> Option<(f32, Vec3)> {
        self.terrains
            .iter()
            .filter_map(|(terrain, transform)| {
                let offset = transform.translation();
                let (height, normal) =
                    self.sample(terrain, Vec2::new(x - offset.x, z - offset.z))?;
                Some((height + offset.y, normal))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Height of the ground at a world position, `None` over holes and outside of every tile.
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        self.hit(x, z).map(|(height, _)| height)
    }

    /// Normal of the ground at a world position.
    pub fn normal_at(&self, x: f32, z: f32) -> Option<Vec3> {
        self.hit(x, z).map(|(_, normal)| normal)
    }

    /// First point where a ray hits the ground from above.
    pub fn raycast(&self, origin: Vec3, direction: Dir3, max_distance: f32) -> Option<Vec3> {
        let step = self
            .terrains
            .iter()
            .map(|(terrain, _)| terrain.layout().cell_size() * 0.5)
            .reduce(f32::min)?;
        march(
            |point| {
                self.height_at(point.x, point.z)
                    .map(|height| point.y - height)
            },
            origin,
            *direction,
            step,
            max_distance,
        )
    }
}
