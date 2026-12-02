//! Keeps the spawned preview in sync with the document. The preview is spawned
//! by the runtime, so the editor shows exactly what a game gets.

use bevy::{
    asset::AssetPath,
    gizmos::transform_gizmo::{TransformGizmoFocus, TransformGizmoState, TransformGizmoSystems},
    picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings},
    platform::collections::HashMap,
    prelude::*,
    window::PrimaryWindow,
};
use bevy_egui::{EguiContexts, EguiTextureHandle};
use mge_format::{
    ColliderDef, ColliderShape, ComponentDef, EntityDef, EntityId, LightDef, LightKind, Rgba,
    TerrainDef, TransformDef,
};
use mge_runtime::{
    MapReady, MapRoot, MgeColliders, MgeEntity, MgeMap, MgeSystems, MgeTerrainTile,
    MgeTilemapLayer, PrefabInstance, assets::Deps, terrain::MgeTerrain,
};

use crate::{
    PROJECT_SOURCE,
    camera::ViewportCamera,
    state::{Editor, Palette, Sync},
};

/// Cursor travel in pixels up to which a press and release counts as a click.
const CLICK_SLOP: f32 = 4.0;

/// Id of the light that only exists while a prefab is edited.
const PREVIEW_LIGHT: EntityId = EntityId(u64::MAX);

/// Segments per half circle of a 2d capsule outline.
const CAPSULE_ARC: usize = 12;

const COLLIDER_COLOR: Color = Color::srgb(0.2, 0.9, 0.4);
const SENSOR_COLOR: Color = Color::srgb(0.3, 0.7, 1.0);
const SELECTED_COLLIDER_COLOR: Color = Color::srgb(1.0, 0.6, 0.1);

/// The map asset and root entity the preview is spawned from.
#[derive(Resource)]
pub struct Preview {
    pub handle: Handle<MgeMap>,
    pub root: Entity,
}

/// Spawned entity of every map level document entity.
#[derive(Resource, Default)]
pub struct LiveIndex(pub HashMap<EntityId, Entity>);

pub fn plugin(app: &mut App) {
    app.init_resource::<LiveIndex>()
        .init_resource::<TerrainPreview>()
        .add_systems(Startup, setup)
        .add_systems(PreUpdate, sync_preview.before(MgeSystems::Spawn))
        .add_systems(
            Update,
            (pick, paint, update_palette, draw_markers, draw_colliders),
        )
        .add_systems(
            PostUpdate,
            (focus_selection, commit_gizmo.after(TransformGizmoSystems)),
        )
        .configure_sets(
            PostUpdate,
            TransformGizmoSystems.run_if(|editor: Res<Editor>, state: Res<TransformGizmoState>| {
                editor.viewport_hovered || state.active
            }),
        )
        .add_observer(index_map);
}

fn setup(mut commands: Commands, mut maps: ResMut<Assets<MgeMap>>) {
    let handle = maps.add(MgeMap {
        def: default(),
        deps: default(),
    });
    let root = commands.spawn(MapRoot(handle.clone())).id();
    commands.insert_resource(Preview { handle, root });
}

fn project_root() -> AssetPath<'static> {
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

#[allow(clippy::too_many_arguments)]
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
    let sync = std::mem::take(&mut editor.sync);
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
    match sync {
        Sync::None => {}
        Sync::Tiles => {
            for entity in &editor.map().def.entities {
                let def = entity
                    .components
                    .iter()
                    .find_map(|component| match component {
                        ComponentDef::TilemapLayer(layer) => Some(layer),
                        _ => None,
                    });
                if let Some(def) = def
                    && let Some(mut layer) = index
                        .0
                        .get(&entity.id)
                        .and_then(|live| layers.get_mut(*live).ok())
                    && layer.def != *def
                {
                    layer.def = def.clone();
                }
            }
        }
        Sync::Transforms => {
            for entity in &editor.map().def.entities {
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
        Sync::Rebuild => {
            let mut def = editor.map().def.clone();
            // prefabs bring no light of their own
            if editor.active_prefab.is_some() {
                def.entities.push(preview_light());
            }
            let mut deps = Deps::collect(&def.entities, &project_root(), &mut &*server);
            if let Some(def) = &def.terrain {
                terrain_deps(def, &terrain.tiles, &mut deps, &server);
            }
            // replacing the asset makes the runtime respawn the map
            if let Some(mut map) = maps.get_mut(&preview.handle) {
                *map = MgeMap { def, deps };
            }
        }
    }
}

/// Maps document entities to their spawned entity once the runtime is done.
fn index_map(
    ready: On<MapReady>,
    preview: Res<Preview>,
    mut index: ResMut<LiveIndex>,
    children: Query<&Children>,
    entities: Query<(&MgeEntity, Has<PrefabInstance>)>,
) {
    if ready.entity != preview.root {
        return;
    }
    index.0.clear();
    let mut stack = vec![preview.root];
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
    focused: Query<Entity, With<TransformGizmoFocus>>,
) {
    // the gizmo would be in the way of the brush
    let target = editor
        .selection
        .filter(|_| !editor.painting() && !editor.terraforming())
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

/// Writes the transform back into the document when a gizmo drag ends.
fn commit_gizmo(
    mut editor: ResMut<Editor>,
    state: Res<TransformGizmoState>,
    transforms: Query<(&Transform, &MgeEntity)>,
    mut dragged: Local<Option<Entity>>,
) {
    if state.active {
        *dragged = state.entity;
        return;
    }
    let Some(entity) = dragged.take() else {
        return;
    };
    let Ok((transform, mge)) = transforms.get(entity) else {
        return;
    };
    let Some(mut after) = editor.entity(mge.id).cloned() else {
        return;
    };
    after.transform = TransformDef {
        translation: transform.translation,
        rotation: transform.rotation,
        scale: transform.scale,
    };
    let sync = editor.sync;
    editor.set_entity(after, false);
    // the spawned entity already has the new transform
    editor.sync = sync;
}

/// Selects the entity under the cursor on a click into the viewport.
/// Places the brush tile under the cursor while the left button is held.
fn paint(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    index: Res<LiveIndex>,
    transforms: Query<&GlobalTransform>,
    mut stroke: Local<bool>,
) {
    let (Some(tile), true) = (editor.tile_brush, editor.painting()) else {
        *stroke = false;
        return;
    };
    if mouse.just_pressed(MouseButton::Left) {
        *stroke = editor.viewport_hovered;
    }
    if !mouse.pressed(MouseButton::Left) {
        *stroke = false;
    }
    if !*stroke {
        return;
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
    let Some(ray) = window
        .cursor_position()
        .and_then(|cursor| camera.viewport_to_world(camera_transform, cursor).ok())
    else {
        return;
    };
    let plane = InfinitePlane3d::new(layer.back());
    let Some(distance) = ray.intersect_plane(layer.translation(), plane) else {
        return;
    };
    let local = layer
        .affine()
        .inverse()
        .transform_point3(ray.get_point(distance));
    let cell = (local.truncate() / world_tile_size).floor().as_ivec2();
    editor.paint_tile(cell, tile);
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

fn pick(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    gizmo: Res<TransformGizmoState>,
    index: Res<LiveIndex>,
    parents: Query<&ChildOf>,
    entities: Query<&MgeEntity>,
    sprites: Query<(Entity, &GlobalTransform, &Sprite)>,
    images: Res<Assets<Image>>,
    mut ray_cast: MeshRayCast,
    mut pressed_at: Local<Option<Vec2>>,
) {
    if editor.painting() || editor.terraforming() {
        *pressed_at = None;
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    if mouse.just_pressed(MouseButton::Left) {
        let free = editor.viewport_hovered && gizmo.hovered_axis.is_none() && !gizmo.active;
        *pressed_at = free.then_some(cursor);
    }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(start) = pressed_at.take() else {
        return;
    };
    if start.distance(cursor) > CLICK_SLOP {
        return;
    }
    let (camera, camera_transform) = *camera;
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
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
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(entity, _)| entity);
    let hit = sprite.or_else(|| {
        ray_cast
            .cast_ray(ray, &MeshRayCastSettings::default())
            .first()
            .map(|(entity, _)| *entity)
    });
    // walk up to the document entity the hit mesh belongs to
    let picked = hit.and_then(|hit| {
        std::iter::once(hit)
            .chain(parents.iter_ancestors(hit))
            .find_map(|entity| {
                let id = entities.get(entity).ok()?.id;
                (index.0.get(&id) == Some(&entity)).then_some(id)
            })
    });
    editor.select(picked);
}

/// Draws markers for entities that have nothing visible on their own.
fn draw_markers(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    transforms: Query<&GlobalTransform>,
    mut gizmos: Gizmos,
) {
    for entity in &editor.map().def.entities {
        let color = match entity
            .components
            .iter()
            .find_map(|component| match component {
                ComponentDef::Light(_) => Some(Color::srgb(1.0, 0.85, 0.3)),
                ComponentDef::Camera(_) => Some(Color::srgb(0.4, 0.7, 1.0)),
                _ => None,
            }) {
            Some(color) => color,
            None => continue,
        };
        let Some(transform) = index
            .0
            .get(&entity.id)
            .and_then(|e| transforms.get(*e).ok())
        else {
            continue;
        };
        let position = transform.translation();
        gizmos.sphere(Isometry3d::from_translation(position), 0.15, color);
        gizmos.arrow(position, position + transform.forward() * 0.6, color);
    }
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

/// Draws the colliders of everything spawned, prefab instances included.
fn draw_colliders(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    colliders: Query<(Entity, &GlobalTransform, &MgeColliders)>,
    parents: Query<&ChildOf>,
    mut gizmos: Gizmos,
) {
    if !editor.show_colliders {
        return;
    }
    let selected = editor.selection.and_then(|id| index.0.get(&id)).copied();
    for (entity, transform, colliders) in &colliders {
        let is_selected = selected.is_some_and(|selected| {
            entity == selected
                || parents
                    .iter_ancestors(entity)
                    .any(|parent| parent == selected)
        });
        for collider in &colliders.0 {
            let color = if is_selected {
                SELECTED_COLLIDER_COLOR
            } else if collider.sensor {
                SENSOR_COLOR
            } else {
                COLLIDER_COLOR
            };
            draw_collider(&mut gizmos, transform, collider, color);
        }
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
        // mesh colliders match the mesh that is drawn anyway
        ColliderShape::ConvexHull { .. } | ColliderShape::Trimesh { .. } => {}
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
