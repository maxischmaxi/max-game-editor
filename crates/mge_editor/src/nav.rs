//! Baking the navigation mesh of the open map and showing it.

use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayCastVisibility};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use mge_format::{AssetRef, ComponentDef, Document, NavEffect, NavMeshDef};
use mge_runtime::nav::{NavMesh, NavPath};

use crate::camera::ViewportCamera;
use crate::jobs::Job;
use crate::nav_bake;
use crate::preview::LiveIndex;
use crate::project::{MapDoc, Project};
use crate::state::Editor;

/// How far the mesh is drawn over the ground.
const LIFT: f32 = 0.05;
/// Seconds between two looks at whether the bake still fits the map.
const CHECK_EVERY: f64 = 1.0;
/// Pixels the mouse may move between press and release of a click.
const CLICK_SLOP: f32 = 4.0;
const MESH_COLOR: Color = Color::srgba(0.31, 0.55, 1.0, 0.3);
const EDGE_COLOR: Color = Color::srgba(0.31, 0.55, 1.0, 0.8);
const BLOCK_COLOR: Color = Color::srgb(0.94, 0.38, 0.43);
const PATH_COLOR: Color = Color::srgb(0.95, 0.72, 0.29);

/// Whether the baked mesh fits the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    NotBaked,
    /// The world changed since the bake.
    Stale,
    Fresh,
    /// With the share that is done.
    Baking(f32),
}

struct Baking {
    map: String,
    hash: u64,
    job: Job<NavMeshDef>,
}

struct Loaded {
    map: String,
    stamp: u64,
    def: NavMeshDef,
    mesh: NavMesh,
}

/// What the editor knows about the navigation of the open map.
#[derive(Default)]
pub struct NavState {
    /// Draws the mesh in the viewport.
    pub show: bool,
    baking: Option<Baking>,
    /// Map and revision the input was last hashed at, and when.
    seen: Option<(String, u64)>,
    checked: f64,
    /// The hash of the map as it is now, 0 before it is known.
    current: u64,
    /// Cells a bake of the map as it is now would fill.
    pub cells: u64,
    /// Shapes the bake cannot read.
    pub skipped: usize,
    loaded: Option<Loaded>,
    /// Points clicked to try a way.
    probe: Vec<Vec3>,
    path: Option<NavPath>,
}

impl NavState {
    pub fn baking(&self) -> bool {
        self.baking.is_some()
    }

    pub fn cancel(&mut self) {
        if let Some(baking) = &self.baking {
            baking.job.cancel();
        }
    }
}

/// Where the mesh of a map is kept.
pub fn mesh_path(map: &MapDoc) -> AssetRef {
    let folder = map
        .path
        .as_str()
        .rsplit_once('/')
        .map_or("", |(folder, _)| folder);
    match folder {
        "" => AssetRef::new(format!("{}.nav", map.name)),
        folder => AssetRef::new(format!("{folder}/{}.nav", map.name)),
    }
}

pub fn status(editor: &Editor) -> Status {
    let nav = &editor.nav;
    let map = editor.map();
    if let Some(baking) = &nav.baking
        && baking.map == map.name
    {
        return Status::Baking(baking.job.progress().fraction());
    }
    let settings = &map.def.nav;
    if settings.mesh.is_none() {
        Status::NotBaked
    } else if nav.current != 0 && nav.current != settings.baked_from {
        Status::Stale
    } else {
        Status::Fresh
    }
}

/// Starts baking the open map, the result arrives some frames later.
pub fn bake(editor: &mut Editor) {
    if editor.active_prefab.is_some() || editor.nav.baking() {
        return;
    }
    let map = editor.map();
    let input = nav_bake::collect(&editor.project, map);
    let hash = nav_bake::hash(&input);
    let name = map.name.clone();
    let label = format!("Baking the navigation of {name}");
    let job = Job::pooled(label, crate::jobs::Priority::Background, move |context| {
        nav_bake::bake(&input, context.progress(), context.cancel())
    })
    .stoppable();
    editor.nav.baking = Some(Baking {
        map: name,
        hash,
        job,
    });
}

/// Maps whose navigation is switched on but missing or older than the world.
pub fn stale_maps(project: &Project) -> Vec<(String, bool)> {
    let mut stale = Vec::new();
    for map in &project.maps {
        let settings = &map.def.nav;
        if !settings.enabled {
            continue;
        }
        if settings.mesh.is_none() {
            stale.push((map.name.clone(), false));
        } else if nav_bake::hash(&nav_bake::collect(project, map)) != settings.baked_from {
            stale.push((map.name.clone(), true));
        }
    }
    stale
}

/// Marks the mesh drawn over the map.
#[derive(Component)]
pub struct NavOverlay;

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            finish,
            watch,
            load,
            overlay,
            probe.before(crate::preview::pick),
            draw,
        )
            .chain(),
    );
}

fn finish(mut editor: ResMut<Editor>) {
    if editor.nav.baking() {
        finish_bake(&mut editor);
    }
}

/// Takes the baked mesh once it is there: writes its file and notes it in the map.
pub fn finish_bake(editor: &mut Editor) {
    let Some(result) = editor
        .nav
        .baking
        .as_ref()
        .and_then(|baking| baking.job.poll())
    else {
        return;
    };
    let Some(Baking { map, hash, .. }) = editor.nav.baking.take() else {
        return;
    };
    let def = match result {
        Ok(def) => def,
        Err(error) => {
            editor.status = format!("the navigation was not baked: {error}");
            return;
        }
    };
    if editor.active_prefab.is_some() || editor.map().name != map {
        editor.status =
            format!("the navigation of {map} was baked but the map is not open any more");
        return;
    }
    let path = mesh_path(editor.map());
    let file = editor.project.root.join(path.as_str());
    let written = (def.to_bytes().map_err(|error| error.to_string()))
        .and_then(|bytes| crate::project::write(&file, bytes).map_err(|error| error.to_string()));
    if let Err(error) = written {
        editor.status = format!("the navigation mesh could not be written: {error}");
        return;
    }
    let mut after = editor.map().def.nav.clone();
    after.mesh = Some(path);
    after.baked_from = hash;
    editor.set_nav(after);
    editor.status = format!("navigation baked: {} polygons", def.polygons.len());
    editor.nav.current = hash;
    editor.nav.probe.clear();
    editor.nav.path = None;
    let mesh = NavMesh::new(def.clone());
    editor.nav.loaded = Some(Loaded {
        map,
        stamp: hash,
        def,
        mesh,
    });
}

/// Looks whether the map still is what was baked. Only when it changed,
/// and not more often than once a second.
fn watch(mut editor: ResMut<Editor>, time: Res<Time<Real>>) {
    if editor.active_prefab.is_some() || !editor.map().def.nav.enabled {
        return;
    }
    let map = editor.map();
    let key = (map.name.clone(), map.revision());
    let now = time.elapsed_secs_f64();
    if editor.nav.seen.as_ref() == Some(&key) || now - editor.nav.checked < CHECK_EVERY {
        return;
    }
    let input = nav_bake::collect(&editor.project, map);
    let (hash, cells, skipped) = (nav_bake::hash(&input), input.cells(), input.skipped);
    let nav = &mut editor.nav;
    nav.seen = Some(key);
    nav.checked = now;
    nav.current = hash;
    nav.cells = cells;
    nav.skipped = skipped;
}

/// Reads the mesh of the open map when it is to be shown.
fn load(mut editor: ResMut<Editor>) {
    if !editor.nav.show || editor.active_prefab.is_some() {
        return;
    }
    let map = editor.map();
    let wanted = map
        .def
        .nav
        .mesh
        .as_ref()
        .map(|path| (map.name.clone(), map.def.nav.baked_from, path.clone()));
    let Some((name, stamp, path)) = wanted else {
        if editor.nav.loaded.is_some() {
            editor.nav.loaded = None;
            editor.nav.probe.clear();
            editor.nav.path = None;
        }
        return;
    };
    if (editor.nav.loaded.as_ref())
        .is_some_and(|loaded| loaded.map == name && loaded.stamp == stamp)
    {
        return;
    }
    let read = std::fs::read(editor.project.root.join(path.as_str()))
        .ok()
        .and_then(|bytes| NavMeshDef::decode(&bytes).ok())
        .filter(|def| def.problem().is_none());
    // a file that cannot be read is not asked for every frame
    let def = read.unwrap_or_default();
    let mesh = NavMesh::new(def.clone());
    let nav = &mut editor.nav;
    nav.loaded = Some(Loaded {
        map: name,
        stamp,
        def,
        mesh,
    });
    nav.probe.clear();
    nav.path = None;
}

fn area_color(area: u8) -> Color {
    match area {
        0 => MESH_COLOR,
        area => Color::hsla((area as f32 * 67.0) % 360.0, 0.7, 0.6, 0.3),
    }
}

/// The polygons as triangles with the colour of their area.
fn preview_mesh(def: &NavMeshDef) -> Mesh {
    let mut positions = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();
    for (polygon, corners) in def.polygons.iter().enumerate() {
        let first = positions.len() as u32;
        let color = area_color(def.areas.get(polygon).copied().unwrap_or(0))
            .to_linear()
            .to_f32_array();
        for corner in corners {
            positions.push((def.vertices[*corner as usize] + Vec3::Y * LIFT).to_array());
            colors.push(color);
        }
        for i in 1..corners.len().saturating_sub(1) as u32 {
            indices.extend([first, first + i, first + i + 1]);
        }
    }
    let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Keeps the drawn mesh in step with the loaded one.
fn overlay(
    editor: Res<Editor>,
    mut shown: Local<Option<(String, u64)>>,
    mut drawn: Query<(Entity, &mut Visibility), With<NavOverlay>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut commands: Commands,
) {
    let loaded = (editor.nav.loaded.as_ref())
        .filter(|_| editor.nav.show && !editor.staging() && editor.active_prefab.is_none())
        .filter(|loaded| loaded.map == editor.map().name);
    let Some(loaded) = loaded else {
        for (_, mut visibility) in &mut drawn {
            visibility.set_if_neq(Visibility::Hidden);
        }
        return;
    };
    let key = (loaded.map.clone(), loaded.stamp);
    if shown.as_ref() == Some(&key) && !drawn.is_empty() {
        for (_, mut visibility) in &mut drawn {
            visibility.set_if_neq(Visibility::Visible);
        }
        return;
    }
    for (entity, _) in &drawn {
        commands.entity(entity).despawn();
    }
    let material = StandardMaterial {
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        ..default()
    };
    commands.spawn((
        NavOverlay,
        Name::new("navigation"),
        Mesh3d(meshes.add(preview_mesh(&loaded.def))),
        MeshMaterial3d(materials.add(material)),
        NotShadowCaster,
        Visibility::Visible,
    ));
    *shown = Some(key);
}

/// Alt and a click set the two ends of a way to try.
fn probe(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    drawn: Query<(), With<NavOverlay>>,
    mut ray_cast: MeshRayCast,
    mut pressed_at: Local<Option<Vec2>>,
) {
    if !editor.nav.show || editor.staging() || editor.nav.loaded.is_none() {
        *pressed_at = None;
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let alt = keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    if mouse.just_pressed(MouseButton::Left) {
        *pressed_at = (alt && editor.viewport_hovered).then_some(cursor);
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
    let only = |entity: Entity| drawn.contains(entity);
    let settings = MeshRayCastSettings::default()
        .with_filter(&only)
        .with_visibility(RayCastVisibility::Any);
    let Some(point) = ray_cast
        .cast_ray(ray, &settings)
        .first()
        .map(|(_, hit)| hit.point)
    else {
        return;
    };
    let nav = &mut editor.nav;
    if nav.probe.len() >= 2 {
        nav.probe.clear();
    }
    nav.probe.push(point - Vec3::Y * LIFT);
    nav.path = None;
    let status = match (nav.probe.as_slice(), &nav.loaded) {
        ([from, to], Some(loaded)) => {
            nav.path = loaded.mesh.path(*from, *to);
            match &nav.path {
                Some(path) => format!("path: {:.1} m, {} corners", path.length, path.points.len()),
                None => "no path".to_owned(),
            }
        }
        _ => "navigation: Alt and a click on the mesh sets the other end".to_owned(),
    };
    editor.status = status;
}

/// Edges of the mesh, the way that is tried and the volumes that shape the bake.
fn draw(
    editor: Res<Editor>,
    index: Res<LiveIndex>,
    globals: Query<&GlobalTransform>,
    mut gizmos: Gizmos,
) {
    if editor.staging() {
        return;
    }
    if editor.nav.show || editor.show_colliders {
        for entity in &editor.map().def.entities {
            let Some(global) = index
                .0
                .get(&entity.id)
                .and_then(|live| globals.get(*live).ok())
            else {
                continue;
            };
            for component in &entity.components {
                if let ComponentDef::NavObstacle(obstacle) = component {
                    // the box and what its margin adds on the ground
                    let place = global.compute_transform();
                    gizmos.cube(place * Transform::from_scale(obstacle.size), BLOCK_COLOR);
                    let around = Vec3::new(obstacle.margin, 0.0, obstacle.margin) * 2.0
                        / place.scale.abs().max(Vec3::splat(1e-3));
                    let grown = Transform::from_scale(obstacle.size + around);
                    gizmos.cube(place * grown, BLOCK_COLOR.with_alpha(0.35));
                }
                let ComponentDef::NavModifier(modifier) = component else {
                    continue;
                };
                let color = match modifier.effect {
                    NavEffect::Block => BLOCK_COLOR,
                    NavEffect::Area(area) => area_color(area).with_alpha(1.0),
                };
                let size = Transform::from_scale(modifier.size);
                gizmos.cube(global.compute_transform() * size, color);
            }
        }
    }
    let nav = &editor.nav;
    let Some(loaded) = nav
        .loaded
        .as_ref()
        .filter(|_| nav.show && editor.active_prefab.is_none())
    else {
        return;
    };
    if loaded.map != editor.map().name {
        return;
    }
    let lift = Vec3::Y * (LIFT + 0.01);
    for corners in loaded.mesh.polygons() {
        gizmos.linestrip(
            corners
                .iter()
                .chain(corners.first())
                .map(|corner| *corner + lift),
            EDGE_COLOR,
        );
    }
    let lift = Vec3::Y * 0.12;
    for point in &nav.probe {
        gizmos.sphere(
            Isometry3d::from_translation(*point + lift),
            0.12,
            PATH_COLOR,
        );
    }
    if let Some(path) = &nav.path {
        gizmos.linestrip(path.points.iter().map(|point| *point + lift), PATH_COLOR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_knows_when_its_mesh_is_stale() {
        use mge_format::{ColliderDef, ColliderShape, ComponentDef, EntityDef, EntityId};

        let root =
            std::env::temp_dir().join(format!("mge_editor_nav_stale_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut project = Project::open(&root).unwrap();
        assert!(stale_maps(&project).is_empty());
        let name = project.maps[0].name.clone();

        project.maps[0].def.nav.enabled = true;
        assert_eq!(stale_maps(&project), vec![(name.clone(), false)]);

        let hash = nav_bake::hash(&nav_bake::collect(&project, &project.maps[0]));
        let mesh = mesh_path(&project.maps[0]);
        assert_eq!(mesh.as_str(), format!("maps/{name}.nav"));
        project.maps[0].def.nav.mesh = Some(mesh);
        project.maps[0].def.nav.baked_from = hash;
        assert!(stale_maps(&project).is_empty());

        let mut wall = EntityDef::new(EntityId(900), "wall");
        wall.components.push(ComponentDef::Collider(ColliderDef {
            shape: ColliderShape::Box { size: Vec3::ONE },
            offset: default(),
            sensor: false,
            friction: 0.5,
            restitution: 0.0,
            density: 1.0,
            layers: default(),
        }));
        project.maps[0].def.entities.push(wall);
        assert_eq!(stale_maps(&project), vec![(name, true)]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_preview_has_a_fan_for_every_polygon() {
        let def = NavMeshDef {
            vertices: vec![
                Vec3::ZERO,
                Vec3::Z,
                Vec3::new(1.0, 0.0, 1.0),
                Vec3::X,
                Vec3::new(2.0, 0.0, 0.5),
            ],
            polygons: vec![vec![0, 1, 2, 3], vec![3, 2, 4]],
            areas: vec![0, 1],
            neighbours: vec![vec![u32::MAX; 4], vec![u32::MAX; 3]],
            costs: vec![1.0, 2.0],
        };
        let mesh = preview_mesh(&def);
        assert_eq!(mesh.count_vertices(), 7);
        assert_eq!(mesh.indices().unwrap().len(), 9);
        assert_ne!(area_color(0), area_color(1));
    }
}
