//! Keeps the spawned preview in sync with the document. The preview is spawned
//! by the runtime, so the editor shows exactly what a game gets.

use std::{
    collections::{BTreeSet, HashSet},
    time::{Duration, Instant},
};

use bevy::{
    asset::AssetPath,
    gizmos::transform_gizmo::{TransformGizmoFocus, TransformGizmoState, TransformGizmoSystems},
    math::Affine3A,
    mesh::{Indices, VertexAttributeValues},
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
    platform::collections::HashMap,
    prelude::*,
    window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, EguiTextureHandle};
use mge_format::{
    AssetRef, BakedGeometry, BakedShape, ColliderDef, ColliderShape, ComponentDef, EntityDef,
    EntityId, LightBakeDef, LightDef, LightKind, MarkerShape, Rgba, ShapeOrigin, SkyDef,
    TerrainDef, TransformDef, flood, rectangle,
};
use mge_runtime::{
    MapReady, MapRespawned, MapRoot, MapSky, MapSkyShader, MgeColliders, MgeEntity, MgeMap,
    MgeSpawned, MgeSystems, MgeTerrainTile, MgeTilemapLayer, PrefabInstance, Respawn, TimeOfDay,
    assets::Deps, terrain::MgeTerrain,
};

use crate::{
    PROJECT_SOURCE,
    camera::ViewportCamera,
    state::{Editor, Palette, Sync, TileTool},
};

/// Cursor travel in pixels up to which a press and release counts as a click.
const CLICK_SLOP: f32 = 4.0;

/// Id of the light that only exists while a prefab is edited.
const PREVIEW_LIGHT: EntityId = EntityId(u64::MAX);

/// Segments per half circle of a 2d capsule outline.
const CAPSULE_ARC: usize = 12;

const COLLIDER_COLOR: Color = Color::srgb(0.2, 0.9, 0.4);
const SENSOR_COLOR: Color = Color::srgb(0.3, 0.7, 1.0);
const TRIGGER_COLOR: Color = Color::srgb(1.0, 0.6, 0.2);
const SELECTED_COLLIDER_COLOR: Color = Color::srgb(1.0, 0.6, 0.1);

/// The map asset and root entity the preview is spawned from.
#[derive(Resource)]
pub struct Preview {
    pub handle: Handle<MgeMap>,
    pub root: Entity,
}

/// Entities that only exist to give the gizmo something to move.
#[derive(Component)]
pub struct GizmoProxy;

/// The pictures of the project marked as pixel art are drawn with the nearest pixel.
fn follow_filters(
    editor: Res<Editor>,
    mut filters: ResMut<mge_runtime::texture_filter::TextureFilters>,
) {
    if !editor.is_changed() {
        return;
    }
    let wanted = mge_runtime::texture_filter::TextureFilters::of_world(
        &editor.project.world,
        &project_root(),
    );
    if *filters != wanted {
        *filters = wanted;
    }
}

/// Spawned entity of every map level document entity.
#[derive(Resource, Default)]
pub struct LiveIndex(pub HashMap<EntityId, Entity>);

pub fn plugin(app: &mut App) {
    app.init_resource::<LiveIndex>()
        .init_resource::<MarkerLabels>()
        .init_resource::<TerrainPreview>()
        .add_systems(Startup, setup)
        .add_systems(PreUpdate, sync_preview.before(MgeSystems::Spawn))
        .add_systems(
            Update,
            (
                pick,
                hide,
                paint,
                update_palette,
                follow_filters,
                drive_clock,
                draw_markers,
                keep_light.after(rebake_light),
                rebake_light,
                (draw_colliders, follow_bones).chain(),
                draw_characters,
                hold_offset_grip,
            ),
        )
        .add_systems(
            PostUpdate,
            (
                focus_selection,
                (carry_picked, commit_gizmo)
                    .chain()
                    .after(TransformGizmoSystems)
                    .before(bevy::transform::TransformSystems::Propagate),
                drag_offset_grip.after(TransformGizmoSystems),
            ),
        )
        .configure_sets(
            PostUpdate,
            TransformGizmoSystems.run_if(|editor: Res<Editor>, state: Res<TransformGizmoState>| {
                editor.viewport_hovered || state.active
            }),
        )
        .init_resource::<Carried>()
        .add_observer(index_map)
        .add_observer(index_respawned);
}

fn setup(mut commands: Commands, mut maps: ResMut<Assets<MgeMap>>) {
    // a camera that follows would run away from where it was put
    commands.insert_resource(mge_runtime::follow::FollowPaused(true));
    let handle = maps.add(MgeMap {
        def: default(),
        deps: default(),
        sky_shader: None,
        stream: None,
        nav: None,
    });
    let root = commands.spawn(MapRoot(handle.clone())).id();
    commands.insert_resource(Preview { handle, root });
}

pub fn project_root() -> AssetPath<'static> {
    AssetPath::from_path_buf(default()).with_source(PROJECT_SOURCE)
}

/// Tiles of the open document as assets. They live in memory only, so edits
/// show up without saving.
#[derive(Resource, Default)]
struct TerrainPreview {
    /// Prefab and map the tiles belong to.
    document: Option<(Option<usize>, usize)>,
    tiles: HashMap<IVec2, Handle<MgeTerrainTile>>,
}

/// What the terrain needs besides its tiles, which the editor provides itself.
fn terrain_deps(
    terrain: &TerrainDef,
    tiles: &HashMap<IVec2, Handle<MgeTerrainTile>>,
    deps: &mut Deps,
    server: &AssetServer,
) {
    let mut loaded = terrain.clone();
    loaded.tiles.clear();
    deps.add_terrain(&loaded, &project_root(), &mut &*server);
    deps.tiles = tiles
        .iter()
        .map(|(coord, handle)| (*coord, handle.clone()))
        .collect();
}

/// Seconds a day takes while the clock of the viewport runs.
const PLAY_SECONDS: f32 = 40.0;

/// The shader of a sky with the textures it reads, from the project folder.
fn sky_shader(sky: Option<&SkyDef>, server: &AssetServer) -> Option<MapSkyShader> {
    let custom = sky?.shader.as_ref()?;
    let path = |reference: &mge_format::AssetRef| {
        AssetPath::from_path_buf(reference.as_str().into()).with_source(PROJECT_SOURCE)
    };
    Some(MapSkyShader {
        shader: server.load(path(&custom.shader)),
        textures: custom
            .textures
            .iter()
            .map(|slot| server.load(path(&slot.texture)))
            .collect(),
    })
}

/// The viewport shows the sky at the hour of the editor, the clock of the
/// runtime stands still.
fn drive_clock(
    time: Res<Time>,
    mut editor: ResMut<Editor>,
    mut clock: ResMut<TimeOfDay>,
    mut shown: Local<Option<(Option<usize>, usize)>>,
) {
    let editor = editor.bypass_change_detection();
    let document = (editor.active_prefab, editor.active_map);
    if *shown != Some(document) {
        *shown = Some(document);
        editor.sky_playing = false;
        editor.sky_day = 0;
        if let Some(sky) = editor.sky() {
            editor.sky_hour = sky.cycle.start_hour.rem_euclid(24.0);
        }
    }
    if editor.sky_playing && editor.sky().is_some() {
        let hour = editor.sky_hour + time.delta_secs() * 24.0 / PLAY_SECONDS;
        if hour >= 24.0 {
            editor.sky_day += 1;
        }
        editor.sky_hour = hour.rem_euclid(24.0);
    }
    if clock.hour != editor.sky_hour || clock.day != editor.sky_day {
        clock.hour = editor.sky_hour;
        clock.day = editor.sky_day;
    }
}

/// Shortest time between two respawns of the map.
const REBUILD_PAUSE: Duration = Duration::from_millis(80);

#[allow(clippy::too_many_arguments)]
/// Takes the light of all probes and volumes in anew when asked, and counts
/// those that are still at it.
fn rebake_light(
    mut editor: ResMut<Editor>,
    mut probes: Query<&mut mge_runtime::ReflectionProbe>,
    mut volumes: Query<&mut mge_runtime::LightVolume>,
) {
    if std::mem::take(&mut editor.rebake_requested) {
        let count = probes.iter().len() + volumes.iter().len();
        probes.iter_mut().for_each(|mut probe| probe.rebake());
        volumes.iter_mut().for_each(|mut volume| volume.rebake());
        editor.status = match count {
            0 => "the map has no reflection probes or light volumes".to_owned(),
            _ => format!("taking the light of {count} probes and volumes in anew"),
        };
    }
    let baking = probes.iter().filter(|probe| probe.is_baking()).count()
        + volumes.iter().filter(|volume| volume.is_baking()).count();
    if editor.light_baking != baking {
        editor.light_baking = baking;
    }
}

/// Where the light a volume of a map took in is kept: next to the map.
pub fn light_path(map: &crate::project::MapDoc, id: EntityId) -> AssetRef {
    let name = format!("{}_{}.light", map.name, id.0);
    match map.path.as_str().rsplit_once('/') {
        Some((folder, _)) => AssetRef::new(format!("{folder}/{name}")),
        None => AssetRef::new(name),
    }
}

/// Writes the light the volumes of the map took in next to it, so the game
/// and the next opening of the map light with it instead of taking it in.
fn keep_light(
    mut editor: ResMut<Editor>,
    mut volumes: Query<(&MgeEntity, &mut mge_runtime::LightVolume)>,
) {
    for (entity, mut volume) in &mut volumes {
        if volume.is_baking() {
            continue;
        }
        if let Some(bake) = volume.take_fresh()
            && let Err(error) = keep(&mut editor, entity.id, &bake)
        {
            editor.status = error;
        }
    }
}

/// Writes the light of a volume next to the map and names the file in it.
/// A volume of a prefab is not kept, it is kept where the prefab is placed.
pub fn keep(editor: &mut Editor, id: EntityId, bake: &LightBakeDef) -> Result<(), String> {
    if editor.active_prefab.is_some() {
        return Ok(());
    }
    let Some(def) = editor.entity(id) else {
        return Ok(());
    };
    let Some(index) = (def.components.iter())
        .position(|component| matches!(component, ComponentDef::LightVolume(_)))
    else {
        return Ok(());
    };
    let path = light_path(editor.map(), id);
    let file = editor.project.root.join(path.as_str());
    (mge_format::Document::to_bytes(bake).map_err(|error| error.to_string()))
        .and_then(|bytes| crate::project::write(&file, bytes).map_err(|error| error.to_string()))
        .map_err(|error| format!("the light of {} could not be kept: {error}", def.name))?;
    let mut after = def.clone();
    if let ComponentDef::LightVolume(volume) = &mut after.components[index]
        && volume.baked.as_ref() != Some(&path)
    {
        volume.baked = Some(path);
        editor.set_entity(after, false);
    }
    Ok(())
}

fn sync_preview(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    preview: Res<Preview>,
    server: Res<AssetServer>,
    mut maps: ResMut<Assets<MgeMap>>,
    mut tiles: ResMut<Assets<MgeTerrainTile>>,
    mut terrain: ResMut<TerrainPreview>,
    index: Res<LiveIndex>,
    mut transforms: Query<&mut Transform>,
    mut layers: Query<&mut MgeTilemapLayer>,
    sky_shaders: Query<&MapSkyShader>,
    seas: Query<Entity, With<mge_runtime::water::Sea>>,
    spawned: Query<(), With<MgeSpawned>>,
    mut rebuilt: Local<Option<Instant>>,
) {
    let editor = editor.bypass_change_detection();
    let document = Some((editor.active_prefab, editor.active_map));
    let mut relink = std::mem::take(&mut editor.terrain_changed);
    if terrain.document != document {
        terrain.document = document;
        editor.field_mut().take_changed();
        terrain.tiles = editor
            .field()
            .tiles()
            .map(|(coord, tile)| (coord, tiles.add(MgeTerrainTile { tile: tile.clone() })))
            .collect();
        relink = true;
    } else {
        for coord in editor.field_mut().take_changed() {
            let tile = editor.field().tile(coord).cloned();
            match (tile, terrain.tiles.get(&coord)) {
                (Some(tile), Some(handle)) => {
                    let _ = tiles.insert(handle.id(), MgeTerrainTile { tile });
                }
                (Some(tile), None) => {
                    let handle = tiles.add(MgeTerrainTile { tile });
                    terrain.tiles.insert(coord, handle);
                    relink = true;
                }
                (None, _) => relink |= terrain.tiles.remove(&coord).is_some(),
            }
        }
    }
    let mut sync = std::mem::take(&mut editor.sync);
    // a map is spawned over several frames, what patches it waits for the rest
    let waiting = !spawned.contains(preview.root);
    if waiting && matches!(sync, Sync::Transforms | Sync::Entities | Sync::Respawn) {
        editor.sync = sync;
        sync = Sync::None;
    }
    if sync == Sync::Rebuild {
        // a dragged value asks for this every frame, the map only respawns so often
        if rebuilt.is_some_and(|at| at.elapsed() < REBUILD_PAUSE) {
            editor.sync = Sync::Rebuild;
            sync = Sync::None;
        } else {
            *rebuilt = Some(Instant::now());
        }
    }
    if relink && sync != Sync::Rebuild {
        // the terrain is patched in place, the rest of the map stays
        match editor.terrain() {
            Some(def) => {
                let mut deps = Deps::default();
                terrain_deps(def, &terrain.tiles, &mut deps, &server);
                commands
                    .entity(preview.root)
                    .insert(MgeTerrain::new(def, &deps));
            }
            None => {
                commands.entity(preview.root).remove::<MgeTerrain>();
            }
        }
    }
    if std::mem::take(&mut editor.sea_changed) && sync != Sync::Rebuild {
        // the sea is swapped in place, the map stays
        for sea in &seas {
            commands.entity(sea).despawn();
        }
        if let Some(sea) = &editor.map().def.sea {
            let mut deps = Deps::default();
            deps.add_water(&sea.look, &project_root(), &mut &*server);
            let map = (sea.look.normal_map.as_ref()).and_then(|map| deps.normals.get(map).cloned());
            commands.spawn((
                mge_runtime::water::Sea::new(sea, map),
                ChildOf(preview.root),
            ));
        }
    }
    if std::mem::take(&mut editor.sky_changed) && sync != Sync::Rebuild {
        // the sky is swapped in place, the map stays
        let mut root = commands.entity(preview.root);
        match editor.sky() {
            Some(sky) => {
                root.insert(MapSky(sky.clone()));
                // dragging a value of the sky leaves its shader alone
                let shader = sky_shader(Some(sky), &server);
                if shader.as_ref() != sky_shaders.get(preview.root).ok() {
                    match shader {
                        Some(shader) => root.insert(shader),
                        None => root.remove::<MapSkyShader>(),
                    };
                }
            }
            None => {
                root.remove::<(MapSky, MapSkyShader)>();
            }
        }
    }
    let cells = match waiting && sync != Sync::Rebuild {
        true => Default::default(),
        false => std::mem::take(&mut editor.tile_cells),
    };
    if sync != Sync::Rebuild {
        for (id, cell) in cells {
            let tile = editor.entity(id).and_then(|entity| {
                entity
                    .components
                    .iter()
                    .find_map(|component| match component {
                        ComponentDef::TilemapLayer(layer) => Some(layer.tile(cell)),
                        _ => None,
                    })
            });
            if let Some(tile) = tile
                && let Some(mut layer) =
                    index.0.get(&id).and_then(|live| layers.get_mut(*live).ok())
                && layer.bypass_change_detection().def.set_tile(cell, tile)
            {
                layer.set_changed();
            }
        }
    }
    if matches!(sync, Sync::Transforms | Sync::Entities | Sync::Respawn) {
        let patched: HashSet<EntityId> = std::mem::take(&mut editor.patched).into_iter().collect();
        for entity in &editor.map().def.entities {
            if patched.contains(&entity.id)
                && let Some(live) = index.0.get(&entity.id)
                && let Ok(mut live) = commands.get_entity(*live)
            {
                mge_runtime::patch_entity(&mut live, entity);
                continue;
            }
            if let Some(mut transform) = index
                .0
                .get(&entity.id)
                .and_then(|live| transforms.get_mut(*live).ok())
            {
                let target = transform_of(&entity.transform);
                if *transform != target {
                    *transform = target;
                }
            }
        }
    }
    match sync {
        Sync::None | Sync::Tiles | Sync::Transforms | Sync::Entities => {}
        Sync::Respawn | Sync::Rebuild => {
            let mut def = editor.map().def.clone();
            // the editor keeps the scene where the document says
            def.settings.origin_distance = 0.0;
            // prefabs bring no light of their own
            if editor.active_prefab.is_some() {
                def.entities.push(preview_light());
            }
            // baked colliders are drawn from the open files, which may not be saved yet
            let mut loaded = def.entities.clone();
            for entity in &mut loaded {
                entity.components.retain(|component| {
                    !matches!(
                        component,
                        ComponentDef::Collider(collider)
                            if matches!(collider.shape, ColliderShape::Baked { .. })
                    )
                });
            }
            let mut deps = Deps::collect(&loaded, &project_root(), &mut &*server);
            if let Some(def) = &def.terrain {
                terrain_deps(def, &terrain.tiles, &mut deps, &server);
            }
            if let Some(sea) = &def.sea {
                deps.add_water(&sea.look, &project_root(), &mut &*server);
            }
            let sky_shader = sky_shader(def.sky.as_ref(), &server);
            let shown = MgeMap {
                def,
                deps,
                sky_shader,
                // the editor shows all of the map
                stream: None,
                // the editor draws the mesh itself
                nav: None,
            };
            let respawned = std::mem::take(&mut editor.respawned);
            if sync == Sync::Rebuild {
                editor.patched.clear();
                // replacing the asset makes the runtime respawn the map
                if let Some(mut map) = maps.get_mut(&preview.handle) {
                    *map = shown;
                }
            } else if let Some(map) = maps.get_mut_untracked(&preview.handle) {
                // the map stays, the runtime only spawns what changed from it
                *map = shown;
                Respawn::request(&mut commands.entity(preview.root), respawned);
            }
        }
    }
}

/// Maps document entities to their spawned entity once the runtime is done.
fn index_map(
    ready: On<MapReady>,
    preview: Res<Preview>,
    index: ResMut<LiveIndex>,
    children: Query<&Children>,
    entities: Query<(&MgeEntity, Has<PrefabInstance>)>,
) {
    if ready.entity == preview.root {
        index_live(preview.root, index, children, entities);
    }
}

/// Follows the entities the runtime spawned again.
fn index_respawned(
    respawned: On<MapRespawned>,
    preview: Res<Preview>,
    index: ResMut<LiveIndex>,
    children: Query<&Children>,
    entities: Query<(&MgeEntity, Has<PrefabInstance>)>,
) {
    if respawned.entity == preview.root {
        index_live(preview.root, index, children, entities);
    }
}

fn index_live(
    root: Entity,
    mut index: ResMut<LiveIndex>,
    children: Query<&Children>,
    entities: Query<(&MgeEntity, Has<PrefabInstance>)>,
) {
    index.0.clear();
    let mut stack = vec![root];
    while let Some(entity) = stack.pop() {
        if let Ok((mge, is_instance)) = entities.get(entity) {
            index.0.insert(mge.id, entity);
            // below an instance everything belongs to the prefab
            if is_instance {
                continue;
            }
        }
        if let Ok(children) = children.get(entity) {
            stack.extend(children.iter());
        }
    }
}

/// Moves the gizmo to the selected entity.
fn focus_selection(
    mut commands: Commands,
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    focused: Query<Entity, (With<TransformGizmoFocus>, Without<GizmoProxy>)>,
) {
    // the gizmo would be in the way of the brush
    let target = editor
        .selection
        .filter(|_| !editor.painting() && !editor.terraforming() && !editor.staging())
        .filter(|_| editor.sub_selection.is_none() && !editor.editing_path())
        .and_then(|id| index.0.get(&id))
        .copied();
    for entity in &focused {
        if Some(entity) != target {
            commands.entity(entity).remove::<TransformGizmoFocus>();
        }
    }
    if let Some(target) = target
        && !focused.contains(target)
        && let Ok(mut entity) = commands.get_entity(target)
    {
        entity.insert(TransformGizmoFocus);
    }
}

/// The other picked entities a gizmo drag takes along, with where they were when it began.
#[derive(Resource, Default)]
struct Carried {
    /// The dragged entity where it was.
    start: Option<Affine3A>,
    others: Vec<(EntityId, Entity, Affine3A)>,
}

impl Carried {
    /// Where the others are when the dragged entity is at `now`.
    fn places<'a>(
        &'a self,
        now: Affine3A,
        parent_of: impl Fn(Entity) -> Affine3A + 'a,
    ) -> impl Iterator<Item = (EntityId, Entity, Transform)> + 'a {
        let delta = self
            .start
            .map_or(Affine3A::IDENTITY, |start| now * start.inverse());
        self.others.iter().map(move |(id, entity, start)| {
            let local = parent_of(*entity).inverse() * delta * *start;
            (*id, *entity, Transform::from_matrix(local.into()))
        })
    }
}

/// The world place of a live entity from its own transform, before it is propagated.
fn world_of(
    entity: Entity,
    transform: &Transform,
    parents: &Query<&ChildOf>,
    globals: &Query<&GlobalTransform>,
) -> Affine3A {
    parent_world(entity, parents, globals) * transform.compute_affine()
}

fn parent_world(
    entity: Entity,
    parents: &Query<&ChildOf>,
    globals: &Query<&GlobalTransform>,
) -> Affine3A {
    (parents.get(entity).ok())
        .and_then(|parent| globals.get(parent.parent()).ok())
        .map_or(Affine3A::IDENTITY, GlobalTransform::affine)
}

/// Moves the other picked entities along with the one the gizmo drags.
fn carry_picked(
    editor: Res<Editor>,
    state: Res<TransformGizmoState>,
    index: Res<LiveIndex>,
    mut carried: ResMut<Carried>,
    mut transforms: Query<&mut Transform>,
    parents: Query<&ChildOf>,
    globals: Query<&GlobalTransform>,
) {
    let Some(dragged) = state.entity.filter(|_| state.active) else {
        return;
    };
    if carried.start.is_none() {
        // the gizmo of a collider or a bone moves that alone
        let main = editor.selection.and_then(|id| index.0.get(&id).copied());
        if main != Some(dragged) {
            return;
        }
        // not propagated yet, the place from before the drag
        carried.start = globals.get(dragged).ok().map(GlobalTransform::affine);
        let tops = editor.tops(&editor.chosen());
        carried.others = (tops.into_iter())
            .filter(|id| Some(*id) != editor.selection)
            .filter_map(|id| {
                let entity = *index.0.get(&id)?;
                Some((id, entity, globals.get(entity).ok()?.affine()))
            })
            .collect();
    }
    let Ok(transform) = transforms.get(dragged) else {
        return;
    };
    let now = world_of(dragged, transform, &parents, &globals);
    let places: Vec<_> = carried
        .places(now, |entity| parent_world(entity, &parents, &globals))
        .collect();
    for (_, entity, place) in places {
        if let Ok(mut transform) = transforms.get_mut(entity) {
            *transform = place;
        }
    }
}

/// Writes the transform back into the document when a gizmo drag ends.
fn commit_gizmo(
    mut editor: ResMut<Editor>,
    state: Res<TransformGizmoState>,
    mut carried: ResMut<Carried>,
    transforms: Query<(&Transform, &MgeEntity)>,
    parents: Query<&ChildOf>,
    globals: Query<&GlobalTransform>,
    mut dragged: Local<Option<Entity>>,
) {
    if state.active {
        *dragged = state.entity;
        return;
    }
    let carried = std::mem::take(&mut *carried);
    let Some(entity) = dragged.take() else {
        return;
    };
    let Ok((transform, mge)) = transforms.get(entity) else {
        return;
    };
    let def = |transform: &Transform| TransformDef {
        translation: transform.translation,
        rotation: transform.rotation,
        scale: transform.scale,
    };
    let mut afters = Vec::new();
    if let Some(mut after) = editor.entity(mge.id).cloned() {
        after.transform = def(transform);
        afters.push(after);
    }
    // from where the dragged one ended, a drag that was called off took it back
    let now = world_of(entity, transform, &parents, &globals);
    for (id, _, place) in carried.places(now, |entity| parent_world(entity, &parents, &globals)) {
        if let Some(mut after) = editor.entity(id).cloned() {
            after.transform = def(&place);
            afters.push(after);
        }
    }
    let sync = editor.sync;
    editor.set_entities(afters, false);
    // the spawned entities already have the new transform
    editor.sync = sync;
}

/// Selects the entity under the cursor on a click into the viewport.
/// Places the brush tiles with the chosen tool: the pen while the left
/// button is held, a rectangle from press to release, a fill on a click.
fn paint(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    index: Res<LiveIndex>,
    transforms: Query<&GlobalTransform>,
    mut gizmos: Gizmos,
    mut stroke: Local<bool>,
) {
    let (Some(ink), true) = (editor.tile_brush, editor.painting()) else {
        *stroke = false;
        editor.tile_drag = None;
        return;
    };
    if mouse.just_pressed(MouseButton::Left) {
        *stroke = editor.viewport_hovered;
    }
    let Some(world_tile_size) = editor.selected_layer().map(|layer| layer.world_tile_size) else {
        return;
    };
    let Some(layer) = editor
        .selection
        .and_then(|id| index.0.get(&id))
        .and_then(|live| transforms.get(*live).ok())
    else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let cell = window
        .cursor_position()
        .and_then(|cursor| camera.viewport_to_world(camera_transform, cursor).ok())
        .and_then(|ray| {
            let plane = InfinitePlane3d::new(layer.back());
            let distance = ray.intersect_plane(layer.translation(), plane)?;
            let local = layer
                .affine()
                .inverse()
                .transform_point3(ray.get_point(distance));
            Some((local.truncate() / world_tile_size).floor().as_ivec2())
        });
    let released = mouse.just_released(MouseButton::Left);
    match editor.tile_tool {
        TileTool::Pen => {
            if let (true, true, Some(cell)) = (*stroke, mouse.pressed(MouseButton::Left), cell) {
                editor.ink_tiles(&[cell], ink, true);
            }
        }
        TileTool::Fill => {
            if let (true, true, Some(cell)) = (*stroke, mouse.just_pressed(MouseButton::Left), cell)
            {
                let cells = editor
                    .selected_layer()
                    .map(|layer| flood(layer, cell))
                    .unwrap_or_default();
                editor.ink_tiles(&cells, ink, false);
            }
        }
        TileTool::Rectangle => {
            if let (true, Some(cell)) = (*stroke, cell) {
                let corner = editor.tile_drag.map_or(cell, |(corner, _)| corner);
                editor.tile_drag = Some((corner, cell));
            }
            if let Some((a, b)) = editor.tile_drag {
                // the outline of the rectangle on the layer
                let (low, high) = (a.min(b).as_vec2(), (a.max(b) + IVec2::ONE).as_vec2());
                let size = (high - low) * world_tile_size;
                let centre = (low + high) * 0.5 * world_tile_size;
                let place = layer.affine() * Affine3A::from_translation(centre.extend(0.0));
                let (scale, rotation, translation) = place.to_scale_rotation_translation();
                let isometry = Isometry3d::new(translation, rotation);
                gizmos.rect(
                    isometry,
                    size * scale.truncate(),
                    Color::srgb(1.0, 0.8, 0.2),
                );
                if released || !mouse.pressed(MouseButton::Left) {
                    editor.tile_drag = None;
                    if *stroke {
                        editor.ink_tiles(&rectangle(a, b), ink, false);
                    }
                }
            }
        }
    }
    if !mouse.pressed(MouseButton::Left) {
        *stroke = false;
    }
}

/// Hands the tileset of the selected layer to egui for the tile palette.
fn update_palette(
    mut editor: ResMut<Editor>,
    mut contexts: EguiContexts,
    index: Res<LiveIndex>,
    layers: Query<&MgeTilemapLayer>,
    images: Res<Assets<Image>>,
) {
    let palette = editor
        .selection
        .and_then(|id| index.0.get(&id))
        .and_then(|live| layers.get(*live).ok())
        .and_then(|layer| {
            let image_size = images.get(&layer.tileset)?.size();
            let texture = contexts.add_image(EguiTextureHandle::Weak(layer.tileset.id()));
            Some(Palette {
                texture,
                image_size,
            })
        });
    if editor.palette != palette {
        editor.palette = palette;
    }
}

pub(crate) fn pick(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    // decals are picked at their mark, not where they show, grass not at all
    overlay: Query<
        (),
        Or<(
            With<crate::nav::NavOverlay>,
            With<mge_runtime::decal::DecalQuad>,
            With<mge_runtime::terrain::CoverMesh>,
        )>,
    >,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    gizmo: Res<TransformGizmoState>,
    index: Res<LiveIndex>,
    parents: Query<&ChildOf>,
    entities: Query<&MgeEntity>,
    sprites: Query<(Entity, &GlobalTransform, &Sprite)>,
    images: Res<Assets<Image>>,
    globals: Query<&GlobalTransform>,
    // one parameter, a system takes sixteen
    (paths, boxes, beside): (
        Query<(&MgeEntity, &mge_runtime::spline::Path, &GlobalTransform)>,
        Query<(Entity, &GlobalTransform, &bevy::camera::primitives::Aabb)>,
        Query<(&crate::beside::BesideMap, &mge_runtime::game::MgeIndex)>,
    ),
    mut ray_cast: MeshRayCast,
    mut pressed_at: Local<Option<Vec2>>,
) {
    if editor.painting() || editor.terraforming() || editor.staging() || editor.editing_path() {
        *pressed_at = None;
        editor.box_select = None;
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    // a drag from a free spot spans a rectangle
    let dragged = pressed_at.filter(|start| start.distance(cursor) > CLICK_SLOP);
    let spans = dragged.filter(|_| mouse.pressed(MouseButton::Left));
    let scale = window.scale_factor();
    let shown = spans.map(|start| (start * scale, cursor * scale));
    if editor.box_select != shown {
        editor.box_select = shown;
    }
    if mouse.just_pressed(MouseButton::Left) {
        // with alt the click tries a way over the navigation mesh
        let probing = editor.nav.show && keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        let free = editor.viewport_hovered && gizmo.hovered_axis.is_none() && !gizmo.active;
        *pressed_at = (free && !probing).then_some(cursor);
    }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(start) = pressed_at.take() else {
        return;
    };
    let (camera, camera_transform) = *camera;
    let adding = keys.any_pressed([
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]);
    let untouchable = editor.untouchable();
    // the document entity something in the viewport belongs to
    let owner = |entity: Entity| {
        std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .find_map(|entity| {
                let id = entities.get(entity).ok()?.id;
                (index.0.get(&id) == Some(&entity)).then_some(id)
            })
    };
    if start.distance(cursor) > CLICK_SLOP {
        let rect = Rect::from_corners(start, cursor);
        let inside = |place: Vec3| {
            (camera.world_to_viewport(camera_transform, place)).is_ok_and(|at| rect.contains(at))
        };
        // an entity is in the rectangle with its place or with the middle of
        // one of its meshes
        let places = (index.0.iter())
            .filter(|(_, live)| globals.get(**live).is_ok_and(|at| inside(at.translation())))
            .map(|(id, _)| *id);
        let meshes = boxes
            .iter()
            .filter(|(entity, at, aabb)| {
                !overlay.contains(*entity) && inside(at.transform_point(aabb.center.into()))
            })
            .filter_map(|(entity, ..)| owner(entity));
        let mut ids: BTreeSet<EntityId> = places
            .chain(meshes)
            .filter(|id| !untouchable.contains(id))
            .collect();
        let main = ids.iter().next_back().copied();
        if adding {
            ids.extend(editor.chosen());
        }
        let main = main.or(editor.selection).filter(|main| ids.contains(main));
        match main {
            Some(main) => editor.select_all(ids, Some(main)),
            None => editor.select(None),
        }
        return;
    }
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };

    // a click on a collider of the selection grabs it, the next one lets go again
    if editor.show_colliders
        && let Some(id) = editor.selection
        && let Some(transform) = index.0.get(&id).and_then(|live| globals.get(*live).ok())
        && let Some(entity) = editor.entity(id)
    {
        let inverse = transform.affine().inverse();
        let origin = inverse.transform_point3(ray.origin);
        let dir = inverse.transform_vector3(*ray.direction);
        let hit = entity
            .components
            .iter()
            .enumerate()
            .filter_map(|(component, def)| match def {
                ComponentDef::Collider(collider) => {
                    Some((component, collider_hit(&editor, collider, origin, dir)?))
                }
                _ => None,
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(component, _)| component);
        if let Some(component) = hit
            && editor.sub_selection != Some(component)
        {
            editor.sub_selection = Some(component);
            return;
        }
    }
    // sprites are no meshes, the one closest to the camera wins
    let sprite = sprites
        .iter()
        .filter_map(|(entity, transform, sprite)| {
            let size = sprite
                .custom_size
                .or_else(|| images.get(&sprite.image).map(|image| image.size_f32()))?;
            let plane = InfinitePlane3d::new(transform.back());
            let distance = ray.intersect_plane(transform.translation(), plane)?;
            let local = transform
                .affine()
                .inverse()
                .transform_point3(ray.get_point(distance));
            let inside = local.x.abs() <= size.x / 2.0 && local.y.abs() <= size.y / 2.0;
            inside.then_some((entity, distance))
        })
        .filter(|(entity, _)| owner(*entity).is_none_or(|id| !untouchable.contains(&id)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    // the ray goes through what is hidden or locked
    let free = |entity: Entity| {
        untouchable.is_empty() || owner(entity).is_none_or(|id| !untouchable.contains(&id))
    };
    let solid = |entity: Entity| !overlay.contains(entity) && free(entity);
    let hit = sprite.or_else(|| {
        ray_cast
            .cast_ray(ray, &MeshRayCastSettings::default().with_filter(&solid))
            .first()
            .map(|(entity, hit)| (*entity, hit.distance))
    });
    // walk up to the document entity the hit mesh belongs to
    let picked = hit.and_then(|(hit, distance)| Some((owner(hit)?, distance)));
    // a map shown beside: the click opens it with what was hit selected
    let elsewhere = hit
        .filter(|_| picked.is_none())
        .and_then(|(hit, distance)| {
            let mut up = std::iter::once(hit).chain(parents.iter_ancestors(hit));
            up.find_map(|entity| {
                let id = entities.get(entity).ok()?.id;
                let root = parents
                    .iter_ancestors(entity)
                    .find(|root| beside.contains(*root))?;
                let (map, known) = beside.get(root).ok()?;
                (known.0.get(&id) == Some(&entity)).then_some((map.0, id, distance))
            })
        });
    // lights, cameras and markers have no mesh, their marks are clicked
    let marks = editor.map().def.entities.iter().filter_map(|entity| {
        let (mark, _) = mark_of(entity)?;
        if untouchable.contains(&entity.id) {
            return None;
        }
        let transform = globals.get(*index.0.get(&entity.id)?).ok()?;
        Some((entity.id, mark_hit(ray, mark, transform)?))
    });
    // a path is only its line
    let lines = paths.iter().filter_map(|(entity, path, place)| {
        let hit = crate::path_edit::line_hit(ray, camera, camera_transform, path, place)?;
        (!untouchable.contains(&entity.id)).then_some((entity.id, hit.0))
    });
    let mark = marks.chain(lines).min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((map, id, distance)) = elsewhere
        && !adding
        && mark.is_none_or(|mark| mark.1 > distance)
    {
        editor.open_beside(map, id);
        return;
    }
    let nearest = match (picked, mark) {
        (Some(picked), Some(mark)) if mark.1 < picked.1 => Some(mark),
        (None, mark) => mark,
        (picked, _) => picked,
    };
    match nearest {
        // with shift or control the click adds to the selection or takes from it
        Some((id, _)) if adding => editor.toggle_selected(id),
        Some((id, _)) => editor.select(Some(id)),
        None if adding => {}
        None => editor.select(None),
    }
}

/// Takes what the hierarchy hides out of the viewport. The entities stay in
/// the map and in the game.
fn hide(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    mut applied: Local<HashSet<EntityId>>,
    mut commands: Commands,
) {
    let hidden = &editor.outline.hidden;
    // what was spawned again is shown again
    if *applied == *hidden && !index.is_changed() {
        return;
    }
    let live = |id: &EntityId| index.0.get(id).copied();
    for entity in applied.difference(hidden).filter_map(live) {
        commands.entity(entity).try_insert(Visibility::Inherited);
    }
    for entity in hidden.iter().filter_map(live) {
        commands.entity(entity).try_insert(Visibility::Hidden);
    }
    *applied = hidden.clone();
}

/// What stands in the viewport for an entity without anything to see.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Light,
    Camera,
    Marker(MarkerShape),
    /// A sound, with the distances it is fully heard and silent at when it has a place.
    Sound(Option<(f32, f32)>),
    Effect,
    /// A decal, it is picked at its middle.
    Decal,
    /// A reflection probe, with the sides of its box.
    Probe(Vec3),
    /// A light volume, with the sides of its box and its points per axis.
    Volume(Vec3, UVec3),
    /// A reverb zone, with the sides of its box and how far around it fades.
    Zone(Vec3, f32),
}

/// Radius within which a click takes the mark of a point.
const MARK_GRIP: f32 = 0.25;
/// Marker labels are drawn up to this distance from the camera.
const LABEL_RANGE: f32 = 40.0;
const LABEL_LIMIT: usize = 64;

/// The mark an entity gets, with its colour.
fn mark_of(entity: &EntityDef) -> Option<(Mark, Color)> {
    entity
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::Light(_) => Some((Mark::Light, Color::srgb(1.0, 0.85, 0.3))),
            ComponentDef::Camera(_) => Some((Mark::Camera, Color::srgb(0.4, 0.7, 1.0))),
            ComponentDef::Marker(marker) => {
                let [r, g, b, _] = marker.color.0;
                Some((Mark::Marker(marker.shape), Color::srgb(r, g, b)))
            }
            ComponentDef::ParticleEmitter(_) => Some((Mark::Effect, Color::srgb(1.0, 0.6, 0.9))),
            ComponentDef::Decal(_) => Some((Mark::Decal, Color::srgb(0.95, 0.6, 0.35))),
            ComponentDef::ReflectionProbe(probe) => {
                Some((Mark::Probe(probe.size), Color::srgb(0.6, 0.85, 0.95)))
            }
            ComponentDef::LightVolume(volume) => Some((
                Mark::Volume(volume.size, UVec3::from(volume.cells())),
                Color::srgb(1.0, 0.8, 0.45),
            )),
            ComponentDef::FogVolume(fog) => {
                Some((Mark::Probe(fog.size), Color::srgb(0.75, 0.8, 0.9)))
            }
            ComponentDef::ReverbZone(zone) => Some((
                Mark::Zone(zone.size, zone.fade),
                Color::srgb(0.45, 0.9, 0.6),
            )),
            ComponentDef::AudioSource(source) => {
                let reach =
                    (source.spatial).then_some((source.reference_distance, source.max_distance));
                Some((Mark::Sound(reach), Color::srgb(0.45, 0.9, 0.6)))
            }
            _ => None,
        })
}

/// Distance at which the ray meets a mark.
fn mark_hit(ray: Ray3d, mark: Mark, transform: &GlobalTransform) -> Option<f32> {
    match mark {
        Mark::Marker(MarkerShape::Box { size }) => crate::hit::ray_box(ray, transform, size / 2.0),
        Mark::Marker(MarkerShape::Sphere { radius }) => {
            let scale = transform.scale().abs().max_element();
            crate::hit::ray_sphere(ray, transform.translation(), radius.abs() * scale)
        }
        _ => crate::hit::ray_sphere(ray, transform.translation(), MARK_GRIP),
    }
}

/// Names of the markers in view, where the viewport writes them. The places
/// are physical pixels of the window.
#[derive(Resource, Default)]
pub struct MarkerLabels(pub Vec<(Vec2, String)>);

/// Draws markers for entities that have nothing visible on their own.
fn draw_markers(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    transforms: Query<&GlobalTransform>,
    volumes: Query<&mge_runtime::LightVolume>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut labels: ResMut<MarkerLabels>,
    mut marked: Local<(u64, Vec<(usize, Mark, Color)>)>,
    mut zones: Local<Vec<(usize, String)>>,
    mut gizmos: Gizmos,
) {
    labels.0.clear();
    if editor.staging() {
        return;
    }
    let map = editor.map();
    // the marks are looked up again only after an edit
    if marked.0 != map.revision() {
        let entities = map.def.entities.iter().enumerate();
        let found = entities.filter_map(|(at, entity)| {
            let (mark, color) = mark_of(entity)?;
            Some((at, mark, color))
        });
        *marked = (map.revision(), found.collect());
        let entities = map.def.entities.iter().enumerate();
        *zones = (entities)
            .filter_map(|(at, entity)| {
                let name = entity
                    .components
                    .iter()
                    .find_map(|component| match component {
                        ComponentDef::Trigger(trigger) if !trigger.name.is_empty() => {
                            Some(&trigger.name)
                        }
                        _ => None,
                    })?;
                Some((at, name.clone()))
            })
            .collect();
    }
    let [r, g, b, _] = crate::theme::ACCENT.to_array();
    let accent = Color::srgb_u8(r, g, b);
    let (camera, camera_transform) = *camera;
    let eye = camera_transform.translation();
    let unseen = editor.unseen();
    for (at, mark, color) in &marked.1 {
        let (entity, mark, mut color) = (&map.def.entities[*at], *mark, *color);
        if unseen.contains(&entity.id) {
            continue;
        }
        let Some(transform) = index
            .0
            .get(&entity.id)
            .and_then(|e| transforms.get(*e).ok())
        else {
            continue;
        };
        let position = transform.translation();
        if let Mark::Marker(shape) = mark {
            if editor.selection == Some(entity.id) {
                color = accent;
            }
            let (scale, rotation, _) = transform.to_scale_rotation_translation();
            let pose = Isometry3d::new(position, rotation);
            match shape {
                MarkerShape::Point => {}
                MarkerShape::Box { size } => {
                    gizmos.primitive_3d(&Cuboid::from_size((size * scale).abs()), pose, color);
                }
                MarkerShape::Sphere { radius } => {
                    let radius = radius.abs() * scale.abs().max_element();
                    gizmos.primitive_3d(&Sphere::new(radius), pose, color);
                }
            }
            let kind = entity
                .components
                .iter()
                .find_map(|component| match component {
                    ComponentDef::Marker(marker) if !marker.kind.is_empty() => Some(&marker.kind),
                    _ => None,
                });
            // the name stands above the spot, not behind the camera
            let near = position.distance(eye) < LABEL_RANGE;
            let ahead = camera_transform.forward().dot(position - eye) > 0.0;
            if let Some(kind) = kind
                && editor.settings.marker_labels
                && labels.0.len() < LABEL_LIMIT
                && near
                && ahead
                && let Ok(place) =
                    camera.world_to_viewport(camera_transform, position + Vec3::Y * 0.25)
            {
                labels.0.push((place * window.scale_factor(), kind.clone()));
            }
        }
        if let Mark::Sound(reach) = mark {
            let pose = Isometry3d::from_translation(position);
            gizmos.sphere(pose, 0.15, color);
            if let Some((reference, max)) = reach
                && editor.selection == Some(entity.id)
            {
                gizmos.primitive_3d(&Sphere::new(reference.max(0.0)), pose, accent);
                gizmos.primitive_3d(&Sphere::new(max.max(0.0)), pose, accent.with_alpha(0.3));
            }
        } else if mark == Mark::Decal {
            let flat = transform.rotation() * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
            gizmos.rect(Isometry3d::new(position, flat), Vec2::splat(0.3), color);
        } else if let Mark::Probe(size) = mark {
            gizmos.sphere(Isometry3d::from_translation(position), 0.15, color);
            // the box it lights is drawn when it is the one worked on
            if editor.selection == Some(entity.id) {
                let pose = Isometry3d::new(position, transform.rotation());
                gizmos.primitive_3d(
                    &Cuboid::from_size(size.max(Vec3::splat(0.01))),
                    pose,
                    accent,
                );
            }
        } else if let Mark::Volume(size, cells) = mark {
            gizmos.sphere(Isometry3d::from_translation(position), 0.15, color);
            // the box and its points are drawn when it is the one worked on
            if editor.selection == Some(entity.id) {
                let rotation = transform.rotation();
                let size = size.max(Vec3::splat(0.01));
                let pose = Isometry3d::new(position, rotation);
                gizmos.primitive_3d(&Cuboid::from_size(size), pose, accent);
                let live = index.0.get(&entity.id).and_then(|e| volumes.get(*e).ok());
                let grid = live.and_then(|volume| volume.grid());
                let cells = cells.to_array();
                let count = cells.iter().product::<u32>() as usize;
                for point in 0..count {
                    let local =
                        mge_runtime::cell_point(cells, point) * mge_runtime::light_box(size);
                    let at = position + rotation * local;
                    // inside something it takes the light of its neighbours
                    let color = match grid {
                        Some((seen, blocked, _)) if seen.to_array() == cells && blocked[point] => {
                            Color::srgb(1.0, 0.25, 0.2)
                        }
                        _ => color.with_alpha(0.6),
                    };
                    gizmos.sphere(Isometry3d::from_translation(at), 0.05, color);
                }
            }
        } else if let Mark::Zone(size, fade) = mark {
            gizmos.sphere(Isometry3d::from_translation(position), 0.15, color);
            // where it is fully heard, and where it is gone, when it is the one worked on
            if editor.selection == Some(entity.id) {
                let pose = Isometry3d::new(position, transform.rotation());
                let size = (size * transform.scale().abs()).max(Vec3::splat(0.01));
                gizmos.primitive_3d(&Cuboid::from_size(size), pose, accent);
                let around = Cuboid::from_size(size + Vec3::splat(fade.max(0.0) * 2.0));
                gizmos.primitive_3d(&around, pose, accent.with_alpha(0.35));
            }
        } else if mark == Mark::Effect {
            gizmos.sphere(Isometry3d::from_translation(position), 0.15, color);
            gizmos.arrow(position, position + transform.up() * 0.6, color);
        } else if !matches!(
            mark,
            Mark::Marker(MarkerShape::Box { .. } | MarkerShape::Sphere { .. })
        ) {
            gizmos.sphere(Isometry3d::from_translation(position), 0.15, color);
            gizmos.arrow(position, position + transform.forward() * 0.6, color);
        }
        // where the lens of the selected camera is sharp
        if editor.selection == Some(entity.id)
            && let Some((fov, dof)) = editor.selected_lens()
        {
            let distance = dof.focal_distance.max(0.01);
            let height = 2.0 * distance * (fov * 0.5).tan();
            let centre = position + transform.forward() * distance;
            gizmos.rect(
                Isometry3d::new(centre, transform.rotation()),
                Vec2::new(height * 16.0 / 9.0, height),
                color,
            );
            gizmos.line(position, centre, color);
        }
    }
    // trigger zones are named where their colliders are drawn
    if editor.show_colliders && editor.settings.marker_labels {
        for (at, name) in zones.iter() {
            let entity = &map.def.entities[*at];
            let Some(position) = (index.0.get(&entity.id))
                .and_then(|e| transforms.get(*e).ok())
                .map(GlobalTransform::translation)
            else {
                continue;
            };
            if labels.0.len() < LABEL_LIMIT
                && position.distance(eye) < LABEL_RANGE
                && camera_transform.forward().dot(position - eye) > 0.0
                && let Ok(place) = camera.world_to_viewport(camera_transform, position)
            {
                labels.0.push((place * window.scale_factor(), name.clone()));
            }
        }
    }
    // what the selected entity points at
    let selected = editor.selection.and_then(|id| editor.entity(id));
    let place = |id: EntityId| Some(transforms.get(*index.0.get(&id)?).ok()?.translation());
    if let Some(entity) = selected
        && let Some(from) = place(entity.id)
    {
        let color = accent;
        for target in references(entity) {
            if let Some(to) = place(target).filter(|to| to.distance_squared(from) > 1e-4) {
                gizmos.arrow(from, to, color);
            }
        }
    }
}

/// The entities the properties and game components of `entity` name.
fn references(entity: &EntityDef) -> Vec<EntityId> {
    let mut found = Vec::new();
    // the visit may write, so it gets a copy of the few values that can hold one
    let mut copy = EntityDef::new(entity.id, "");
    copy.properties = entity.properties.clone();
    let games = entity.components.iter();
    copy.components = games
        .filter(|component| matches!(component, ComponentDef::Game(_)))
        .cloned()
        .collect();
    copy.visit_entities(&mut |id| found.extend(*id));
    found
}

fn preview_light() -> EntityDef {
    let mut light = EntityDef::new(PREVIEW_LIGHT, "preview light");
    light.transform.rotation = Quat::from_euler(EulerRot::YXZ, -0.6, -0.9, 0.0);
    light.components = vec![ComponentDef::Light(LightDef {
        kind: LightKind::Directional {
            illuminance: 10_000.0,
        },
        color: Rgba::WHITE,
        shadows: false,
    })];
    light
}

/// Lines of the mesh colliders of an entity, in its own space.
type MeshWires = HashMap<(Entity, usize), Vec<[Vec3; 2]>>;

/// Lines of the collider a mesh gets, as a hull or not, in the space of the mesh.
/// They outlive the entities, a map that is spawned again does not compute them anew.
type MeshEdges = HashMap<(AssetId<Mesh>, bool), Vec<[Vec3; 2]>>;

/// Triangles up to which a trimesh collider is drawn edge by edge.
const TRIMESH_WIRE_LIMIT: usize = 30_000;

/// Draws the colliders of everything spawned, prefab instances included.
/// The capsule of every character, the selected one with the ledge it
/// steps onto and the steepest ground it walks.
fn draw_characters(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    characters: Query<(
        Entity,
        &GlobalTransform,
        &mge_runtime::controller::CharacterController,
    )>,
    mut gizmos: Gizmos,
) {
    if !editor.show_colliders || editor.staging() {
        return;
    }
    let selected = editor.selection.and_then(|id| index.0.get(&id)).copied();
    for (entity, transform, character) in &characters {
        let def = &character.def;
        let marked = Some(entity) == selected;
        let color = if marked {
            SELECTED_COLLIDER_COLOR
        } else {
            COLLIDER_COLOR
        };
        let feet = transform.translation();
        let height = def.capsule_height();
        let radius = def.radius.clamp(0.01, height * 0.5);
        let capsule = Capsule3d::new(radius, (height - radius * 2.0).max(0.0));
        gizmos.primitive_3d(&capsule, feet + Vec3::Y * height * 0.5, color);
        if !marked {
            continue;
        }
        let flat = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let ring = Isometry3d::new(feet + Vec3::Y * def.step_height, flat);
        gizmos.circle(ring, radius * 1.5, color);
        // the steepest ground, as a ramp ahead of the feet
        let ahead = transform.rotation() * Vec3::NEG_Z;
        let ahead = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or(Vec3::NEG_Z);
        let slope = def.max_slope.clamp(0.0, 89.0).to_radians();
        let foot = feet + ahead * radius;
        gizmos.line(foot, foot + ahead, color);
        gizmos.line(
            foot,
            foot + ahead * slope.cos() + Vec3::Y * slope.sin(),
            color,
        );
    }
}

/// How the lines of a collider look.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Look {
    /// Selected, drawn with every edge.
    Marked,
    Trigger,
    Sensor,
    Solid,
}

impl Look {
    fn color(self) -> Color {
        match self {
            Look::Marked => SELECTED_COLLIDER_COLOR,
            Look::Trigger => TRIGGER_COLOR,
            Look::Sensor => SENSOR_COLOR,
            Look::Solid => COLLIDER_COLOR,
        }
    }
}

/// Lines of a collider, a child of the entity the collider belongs to.
/// They are built once and stay on the graphics card.
#[derive(Component)]
struct ColliderWire;

/// A wire that moves with a bone the way the game moves the shape.
#[derive(Component)]
struct FollowsBone {
    bone: Entity,
    /// Brings the shape back from where the bone rests.
    rest: Affine3A,
    offset: Affine3A,
}

/// What stands for one collider of an entity.
struct Drawn {
    /// Outlines it was built from, zero for the ones taken from meshes.
    stamp: u64,
    look: Look,
    offset: Transform,
    parts: Vec<Entity>,
    /// Bones found, fewer than the shapes ask for while the model loads.
    bones: usize,
    waiting: bool,
    frame: u32,
}

#[derive(Default)]
struct Wires {
    drawn: HashMap<(Entity, usize), Drawn>,
    /// Lines of baked shapes, shared by everything that shows them the same way.
    /// `None` stands for all shapes of a file at once.
    shared: HashMap<(u64, Option<usize>, Look), Handle<GizmoAsset>>,
    meshes: MeshWires,
    edges_of: MeshEdges,
    frame: u32,
}

fn draw_colliders(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    store: Res<GizmoConfigStore>,
    colliders: Query<(
        Entity,
        &GlobalTransform,
        &MgeColliders,
        Has<mge_runtime::trigger::Trigger>,
    )>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    nodes: Query<(&Transform, Option<&Mesh3d>)>,
    names: Query<&Name>,
    meshes: Res<Assets<Mesh>>,
    mut lines: ResMut<Assets<GizmoAsset>>,
    mut wires: Local<Wires>,
    mut gizmos: Gizmos,
    mut commands: Commands,
) {
    let wires = &mut *wires;
    let shown = store.config::<DefaultGizmoConfigGroup>().0.enabled;
    if !editor.show_colliders || editor.staging() || !shown {
        for (_, drawn) in wires.drawn.drain() {
            for part in drawn.parts {
                commands.entity(part).try_despawn();
            }
        }
        return;
    }
    wires.frame = wires.frame.wrapping_add(1);
    let now = wires.frame;
    wires
        .meshes
        .retain(|(entity, _), _| colliders.contains(*entity));
    wires.edges_of.retain(|(mesh, _), _| meshes.contains(*mesh));
    let docs: HashMap<&AssetRef, &crate::project::ColliderDoc> = (editor.project.colliders)
        .iter()
        .map(|doc| (&doc.path, doc))
        .collect();
    wires
        .shared
        .retain(|(stamp, _, _), _| docs.values().any(|doc| doc.stamp == *stamp));
    let selected = editor.selection.and_then(|id| index.0.get(&id)).copied();
    let grabbed = editor.selected_slot();
    for (entity, transform, colliders, zone) in &colliders {
        let is_selected = selected.is_some_and(|selected| {
            entity == selected
                || parents
                    .iter_ancestors(entity)
                    .any(|parent| parent == selected)
        });
        for (slot, collider) in colliders.0.iter().enumerate() {
            // with one collider grabbed only that one is marked
            let marked = match grabbed {
                Some(grabbed) => Some(entity) == selected && grabbed == slot,
                None => is_selected,
            };
            let look = if marked {
                Look::Marked
            } else if collider.sensor && zone {
                Look::Trigger
            } else if collider.sensor {
                Look::Sensor
            } else {
                Look::Solid
            };
            let key = (entity, slot);
            match &collider.shape {
                ColliderShape::Baked { asset } => {
                    let Some(doc) = docs.get(asset).copied() else {
                        continue;
                    };
                    let offset = transform_of(&collider.offset);
                    // the entity of every bone a shape follows, with where it rests
                    let follow = |shape: &mge_format::BakedShape| {
                        let name = shape.bone.as_ref()?;
                        let rest = doc.def.bone_rest(name)?;
                        let rest = transform_of(rest).compute_affine().inverse();
                        let bone = children.iter_descendants(entity).find(|entity| {
                            names.get(*entity).is_ok_and(|found| found.as_str() == name)
                        });
                        Some((bone, rest))
                    };
                    if let Some(drawn) = wires.drawn.get_mut(&key)
                        && drawn.stamp == doc.stamp
                        && drawn.look == look
                        && drawn.offset == offset
                    {
                        let found = |shape| follow(shape).is_some_and(|(bone, _)| bone.is_some());
                        if !drawn.waiting
                            || doc.def.baked.iter().filter(|shape| found(shape)).count()
                                == drawn.bones
                        {
                            drawn.frame = now;
                            continue;
                        }
                    }
                    let count: usize = doc.wires.iter().map(Vec::len).sum();
                    let stride = stride(count, marked);
                    let follows: Vec<_> = doc.def.baked.iter().map(follow).collect();
                    let mut drawn = Drawn {
                        stamp: doc.stamp,
                        look,
                        offset,
                        parts: Vec::new(),
                        bones: follows
                            .iter()
                            .flatten()
                            .filter(|(bone, _)| bone.is_some())
                            .count(),
                        waiting: follows.iter().flatten().any(|(bone, _)| bone.is_none()),
                        frame: now,
                    };
                    if follows.iter().all(Option::is_none) {
                        if count > 0 {
                            let handle = wires
                                .shared
                                .entry((doc.stamp, None, look))
                                .or_insert_with(|| {
                                    let edges = doc.wires.iter().flatten();
                                    lines.add(lines_of(edges, stride, look.color()))
                                })
                                .clone();
                            let part = (ColliderWire, wire(handle), offset, ChildOf(entity));
                            drawn.parts.push(commands.spawn(part).id());
                        }
                    } else {
                        for (at, (edges, follow)) in doc.wires.iter().zip(follows).enumerate() {
                            if edges.is_empty() {
                                continue;
                            }
                            let handle = wires
                                .shared
                                .entry((doc.stamp, Some(at), look))
                                .or_insert_with(|| lines.add(lines_of(edges, stride, look.color())))
                                .clone();
                            let part = (ColliderWire, wire(handle), offset, ChildOf(entity));
                            let mut part = commands.spawn(part);
                            if let Some((Some(bone), rest)) = follow {
                                part.insert(FollowsBone {
                                    bone,
                                    rest,
                                    offset: offset.compute_affine(),
                                });
                            }
                            drawn.parts.push(part.id());
                        }
                    }
                    if let Some(old) = wires.drawn.insert(key, drawn) {
                        for part in old.parts {
                            commands.entity(part).try_despawn();
                        }
                    }
                }
                ColliderShape::ConvexHull { mesh: None }
                | ColliderShape::Trimesh { mesh: None } => {
                    if let Some(drawn) = wires.drawn.get_mut(&key)
                        && drawn.stamp == 0
                        && drawn.look == look
                    {
                        drawn.frame = now;
                        continue;
                    }
                    if !wires.meshes.contains_key(&key) {
                        let hull = matches!(collider.shape, ColliderShape::ConvexHull { .. });
                        let Some(edges) = mesh_wires(
                            entity,
                            hull,
                            &children,
                            &parents,
                            &nodes,
                            &meshes,
                            &mut wires.edges_of,
                        ) else {
                            continue;
                        };
                        wires.meshes.insert(key, edges);
                    }
                    let edges = &wires.meshes[&key];
                    let mut drawn = Drawn {
                        stamp: 0,
                        look,
                        offset: Transform::IDENTITY,
                        parts: Vec::new(),
                        bones: 0,
                        waiting: false,
                        frame: now,
                    };
                    if !edges.is_empty() {
                        let stride = stride(edges.len(), marked);
                        let handle = lines.add(lines_of(edges, stride, look.color()));
                        // these follow the meshes, the offset does not move them
                        let part = (
                            ColliderWire,
                            wire(handle),
                            Transform::IDENTITY,
                            ChildOf(entity),
                        );
                        drawn.parts.push(commands.spawn(part).id());
                    }
                    if let Some(old) = wires.drawn.insert(key, drawn) {
                        for part in old.parts {
                            commands.entity(part).try_despawn();
                        }
                    }
                }
                _ => draw_collider(&mut gizmos, transform, collider, look.color()),
            }
        }
    }
    // colliders that are gone or drawn another way now
    wires.drawn.retain(|_, drawn| {
        if drawn.frame == now {
            return true;
        }
        for part in &drawn.parts {
            commands.entity(*part).try_despawn();
        }
        false
    });
}

/// Moves the wires of shapes that hang on a bone to where the bone is.
fn follow_bones(
    mut wires: Query<(&mut Transform, &FollowsBone, &ChildOf)>,
    places: Query<&GlobalTransform>,
) {
    for (mut transform, follows, owner) in &mut wires {
        let (Ok(owner), Ok(bone)) = (places.get(owner.parent()), places.get(follows.bone)) else {
            continue;
        };
        let local = follows.offset * owner.affine().inverse() * bone.affine() * follows.rest;
        let moved = Transform::from_matrix(Mat4::from(local));
        if *transform != moved {
            *transform = moved;
        }
    }
}

/// Lines a collider that is not selected is drawn with at most.
const WIRE_BUDGET: usize = 4000;

/// Every how many edges one is drawn, so many of them stay cheap.
fn stride(count: usize, full: bool) -> usize {
    if full {
        1
    } else {
        count.div_ceil(WIRE_BUDGET).max(1)
    }
}

fn lines_of<'a>(
    edges: impl IntoIterator<Item = &'a [Vec3; 2]>,
    stride: usize,
    color: Color,
) -> GizmoAsset {
    let mut asset = GizmoAsset::new();
    for [from, to] in edges.into_iter().step_by(stride) {
        asset.line(*from, *to, color);
    }
    asset
}

fn wire(handle: Handle<GizmoAsset>) -> Gizmo {
    Gizmo {
        handle,
        ..default()
    }
}

/// Edges of the collider every mesh below `root` gets, `None` until the meshes are there.
fn mesh_wires(
    root: Entity,
    hull: bool,
    children: &Query<&Children>,
    parents: &Query<&ChildOf>,
    nodes: &Query<(&Transform, Option<&Mesh3d>)>,
    meshes: &Assets<Mesh>,
    edges_of: &mut MeshEdges,
) -> Option<Vec<[Vec3; 2]>> {
    let mut edges = Vec::new();
    let mut found = false;
    for entity in std::iter::once(root).chain(children.iter_descendants(root)) {
        let Ok((transform, Some(mesh3d))) = nodes.get(entity) else {
            continue;
        };
        let mesh = meshes.get(&mesh3d.0)?;
        let key = (mesh3d.0.id(), hull);
        if !edges_of.contains_key(&key) {
            let Some(own) = mesh_edges(mesh, hull) else {
                continue;
            };
            edges_of.insert(key, own);
        }
        let mut matrix = if entity == root {
            Mat4::IDENTITY
        } else {
            transform.to_matrix()
        };
        for parent in parents.iter_ancestors(entity) {
            if parent == root || entity == root {
                break;
            }
            if let Ok((transform, _)) = nodes.get(parent) {
                matrix = transform.to_matrix() * matrix;
            }
        }
        found = true;
        let moved =
            |[from, to]: &[Vec3; 2]| [matrix.transform_point3(*from), matrix.transform_point3(*to)];
        edges.extend(edges_of[&key].iter().map(moved));
    }
    found.then_some(edges)
}

/// Edges of the collider one mesh gets, in its own space.
fn mesh_edges(mesh: &Mesh, hull: bool) -> Option<Vec<[Vec3; 2]>> {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return None;
    };
    let vertices: Vec<Vec3> = positions.iter().map(|at| Vec3::from_array(*at)).collect();
    let flat: Vec<u32> = match mesh.indices() {
        Some(Indices::U32(indices)) => indices.clone(),
        Some(Indices::U16(indices)) => indices.iter().map(|index| u32::from(*index)).collect(),
        None => (0..vertices.len() as u32).collect(),
    };
    let indices: Vec<[u32; 3]> = flat
        .chunks_exact(3)
        .map(|triangle| [triangle[0], triangle[1], triangle[2]])
        .collect();
    let geometry = if hull || indices.len() > TRIMESH_WIRE_LIMIT {
        // a mesh without a hull still counts as found, it only has no lines
        match mge_collider::hull(&vertices) {
            Ok((points, indices)) => BakedGeometry::Hull { points, indices },
            Err(_) => return Some(Vec::new()),
        }
    } else {
        BakedGeometry::Trimesh { vertices, indices }
    };
    Some(mge_collider::wire_edges(&geometry))
}

/// Stands in for the grabbed collider so the gizmo moves its offset.
#[derive(Component)]
struct OffsetGrip;

/// Keeps a grip at the offset of the collider that is grabbed inside the selection.
fn hold_offset_grip(
    mut commands: Commands,
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    state: Res<TransformGizmoState>,
    mut grips: Query<(Entity, &ChildOf, &mut Transform), With<OffsetGrip>>,
) {
    let busy =
        editor.painting() || editor.terraforming() || editor.staging() || editor.editing_path();
    let wanted = editor
        .selected_collider()
        .filter(|_| !busy)
        .map(|collider| transform_of(&collider.offset))
        .zip(editor.selection.and_then(|id| index.0.get(&id)).copied());
    let mut kept = false;
    for (entity, parent, mut transform) in &mut grips {
        match wanted {
            Some((offset, live)) if parent.parent() == live && !kept => {
                kept = true;
                if !state.active && *transform != offset {
                    *transform = offset;
                }
            }
            _ => commands.entity(entity).despawn(),
        }
    }
    if let (Some((offset, live)), false) = (wanted, kept)
        && let Ok(mut live) = commands.get_entity(live)
    {
        live.with_child((OffsetGrip, GizmoProxy, TransformGizmoFocus, offset));
    }
}

/// Moves the grabbed collider with its grip and records the drag as one step.
fn drag_offset_grip(
    mut editor: ResMut<Editor>,
    state: Res<TransformGizmoState>,
    grips: Query<(&Transform, &ChildOf), With<OffsetGrip>>,
    mut live: Query<&mut MgeColliders>,
    mut dragged: Local<Option<TransformDef>>,
) {
    let grip = state
        .entity
        .filter(|_| state.active)
        .and_then(|entity| grips.get(entity).ok());
    if let Some((transform, parent)) = grip {
        let offset = TransformDef {
            translation: transform.translation,
            rotation: transform.rotation,
            scale: transform.scale,
        };
        // the spawned entity shows the drag, the document follows at its end
        if let Some(slot) = editor.selected_slot()
            && let Ok(mut colliders) = live.get_mut(parent.parent())
            && let Some(collider) = colliders.0.get_mut(slot)
        {
            collider.offset = offset;
        }
        *dragged = Some(offset);
        return;
    }
    let Some(offset) = dragged.take() else {
        return;
    };
    let (Some(id), Some(component)) = (editor.selection, editor.sub_selection) else {
        return;
    };
    let Some(mut after) = editor.entity(id).cloned() else {
        return;
    };
    let Some(ComponentDef::Collider(collider)) = after.components.get_mut(component) else {
        return;
    };
    collider.offset = offset;
    let sync = editor.sync;
    editor.set_entity(after, false);
    editor.sync = sync;
}

/// Distance along a ray in the space of an entity to one of its colliders.
fn collider_hit(editor: &Editor, collider: &ColliderDef, origin: Vec3, dir: Vec3) -> Option<f32> {
    let inverse = transform_of(&collider.offset).compute_affine().inverse();
    let origin = inverse.transform_point3(origin);
    let dir = inverse.transform_vector3(dir);
    let plain = |geometry| {
        let shape = BakedShape {
            origin: ShapeOrigin::Manual(0),
            pose: TransformDef::IDENTITY,
            geometry,
            bone: None,
        };
        mge_collider::ray_shape(origin, dir, &shape)
    };
    match &collider.shape {
        ColliderShape::Box { size } => plain(BakedGeometry::Box { size: *size }),
        ColliderShape::Sphere { radius } => plain(BakedGeometry::Sphere { radius: *radius }),
        ColliderShape::Capsule { radius, height } => plain(BakedGeometry::Capsule {
            radius: *radius,
            height: *height,
        }),
        ColliderShape::Cylinder { radius, height } => plain(BakedGeometry::Cylinder {
            radius: *radius,
            height: *height,
        }),
        ColliderShape::Baked { asset } => editor
            .project
            .colliders
            .iter()
            .find(|doc| doc.path == *asset)?
            .def
            .baked
            .iter()
            .filter_map(|shape| mge_collider::ray_shape(origin, dir, shape))
            .min_by(f32::total_cmp),
        _ => None,
    }
}

fn draw_collider(
    gizmos: &mut Gizmos,
    transform: &GlobalTransform,
    collider: &ColliderDef,
    color: Color,
) {
    let (scale, rotation, _) = transform.to_scale_rotation_translation();
    let scale = scale * collider.offset.scale;
    let pose = Isometry3d::new(
        transform.transform_point(collider.offset.translation),
        rotation * collider.offset.rotation,
    );
    // round shapes cannot be squashed, they follow the largest axis
    let radial = scale.x.abs().max(scale.z.abs());
    match &collider.shape {
        ColliderShape::Box { size } => {
            gizmos.primitive_3d(&Cuboid::from_size(*size * scale), pose, color);
        }
        ColliderShape::Sphere { radius } => {
            gizmos.primitive_3d(
                &Sphere::new(radius * scale.abs().max_element()),
                pose,
                color,
            );
        }
        ColliderShape::Capsule { radius, height } => {
            let capsule = Capsule3d::new(radius * radial, height * scale.y.abs());
            gizmos.primitive_3d(&capsule, pose, color);
        }
        ColliderShape::Cylinder { radius, height } => {
            let cylinder = Cylinder::new(radius * radial, height * scale.y.abs());
            gizmos.primitive_3d(&cylinder, pose, color);
        }
        // drawn from their meshes or their file by the caller
        ColliderShape::ConvexHull { .. }
        | ColliderShape::Trimesh { .. }
        | ColliderShape::Baked { .. } => {}
        ColliderShape::Rect { size } => gizmos.rect(pose, *size * scale.xy(), color),
        ColliderShape::Circle { radius } => {
            gizmos.circle(pose, radius * scale.xy().abs().max_element(), color);
        }
        ColliderShape::Capsule2d { radius, height } => {
            let capsule = Capsule2d::new(radius * scale.x.abs(), height * scale.y.abs());
            let points = capsule_outline(&capsule);
            gizmos.linestrip(points.map(|point| pose * point.extend(0.0)), color);
        }
        ColliderShape::Polygon { points } => {
            let corners = points
                .iter()
                .chain(points.first())
                .map(|point| pose * (*point * scale.xy()).extend(0.0));
            gizmos.linestrip(corners, color);
        }
    }
}

/// Closed outline of a 2d capsule.
fn capsule_outline(capsule: &Capsule2d) -> [Vec2; 2 * CAPSULE_ARC + 3] {
    let mut points = [Vec2::ZERO; 2 * CAPSULE_ARC + 3];
    for (index, point) in points.iter_mut().enumerate() {
        // upper half circle first, then the lower one
        let (step, center) = if index <= CAPSULE_ARC {
            (index, capsule.half_length)
        } else {
            (index - 1, -capsule.half_length)
        };
        let angle = step as f32 / CAPSULE_ARC as f32 * std::f32::consts::PI;
        *point = Vec2::new(angle.cos(), angle.sin()) * capsule.radius + Vec2::Y * center;
    }
    points[2 * CAPSULE_ARC + 2] = points[0];
    points
}

pub fn transform_of(def: &TransformDef) -> Transform {
    Transform {
        translation: def.translation,
        rotation: def.rotation,
        scale: def.scale,
    }
}

#[cfg(test)]
mod light_tests {
    use mge_format::{Document, LightVolumeDef};

    use super::*;

    #[test]
    fn the_light_of_a_volume_is_kept_next_to_its_map() {
        let (mut editor, root) = crate::ops::tests::editor("keep_light");
        let volume = ComponentDef::LightVolume(LightVolumeDef::default());
        let id = editor.add_entity("room", None, vec![volume]);
        let bake = LightBakeDef {
            cells: [1, 1, 1],
            blocked: vec![false],
            cubes: vec![[Vec3::ONE; 6]],
            ..Default::default()
        };
        keep(&mut editor, id, &bake).unwrap();

        let path = light_path(editor.map(), id);
        assert!(
            path.as_str().ends_with(&format!("_{}.light", id.0)),
            "{path:?}"
        );
        let written = std::fs::read(root.join(path.as_str())).unwrap();
        assert_eq!(LightBakeDef::from_bytes(&written).unwrap(), bake);
        let kept = |editor: &Editor| match &editor.entity(id).unwrap().components[0] {
            ComponentDef::LightVolume(volume) => volume.baked.clone(),
            _ => None,
        };
        assert_eq!(kept(&editor), Some(path));
        // taken in again, the file is written over and nothing is to undo
        editor.undo();
        assert_eq!(kept(&editor), None);
        editor.redo();
        keep(&mut editor, id, &bake).unwrap();
        assert_eq!(kept(&editor), Some(light_path(editor.map(), id)));
        let _ = std::fs::remove_dir_all(root);
    }
}
