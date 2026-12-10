//! Other maps of the project shown next to the open one, and the squares the
//! game sorts the scenery of the open map into.

use std::collections::BTreeMap;

use bevy::prelude::*;
use mge_format::{MapKind, MapSettings};
use mge_runtime::{MapRoot, MgeMap, MgeSystems, MgeTerrainTile, assets::Deps, stream::StreamPlan};

use crate::{
    camera::{OrbitCamera, ViewportCamera},
    preview::project_root,
    project::MapDoc,
    state::Editor,
};

const NEAR: Color = Color::srgb(0.35, 0.8, 1.0);
const FAR: Color = Color::srgba(0.35, 0.8, 1.0, 0.3);
const TILES: Color = Color::srgb(1.0, 0.75, 0.3);
/// Lines a circle is drawn with.
const RING: usize = 96;

/// A map that is shown and what of the documents it was made from.
struct Shown {
    root: Entity,
    handle: Handle<MgeMap>,
    state: (u64, usize, MapSettings),
}

/// On the root of a map shown beside: its place in the project.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BesideMap(pub usize);

/// The maps next to the open one, by their place in the project.
#[derive(Resource, Default)]
struct Beside(BTreeMap<usize, Shown>);

/// Lines of the cells, drawn over the ground they would lie under.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct CellGizmos;

pub fn plugin(app: &mut App) {
    app.init_resource::<Beside>()
        .init_gizmo_group::<CellGizmos>()
        .add_systems(Startup, on_top)
        .add_systems(PreUpdate, sync.before(MgeSystems::Spawn))
        .add_systems(Update, draw_cells);
}

fn on_top(mut store: ResMut<GizmoConfigStore>) {
    let config = &mut store.config_mut::<CellGizmos>().0;
    config.depth_bias = -1.0;
    config.line.width = 2.0;
}

/// The map as it is shown next to another: as it is in the editor, without
/// what there is only one of in a scene. Terrain that was changed and not
/// saved yet comes from the editor, the rest from the files.
fn shown_map(
    document: &MapDoc,
    settings: MapSettings,
    server: &AssetServer,
    tiles: &mut Assets<MgeTerrainTile>,
) -> MgeMap {
    let mut def = document.def.clone();
    // the open map decides light, gravity and sky
    def.settings = settings;
    def.sky = None;
    if let Some(terrain) = &mut def.terrain {
        terrain.load_distance = 0.0;
    }
    let root = project_root();
    let mut deps = Deps::collect(&def.entities, &root, &mut &*server);
    if let Some(terrain) = &def.terrain {
        deps.add_terrain(terrain, &root, &mut &*server);
        if !document.dirty_tiles.is_empty() && !document.field.is_empty() {
            deps.tiles = (document.field.tiles())
                .map(|(coord, tile)| (coord, tiles.add(MgeTerrainTile { tile: tile.clone() })))
                .collect();
        }
    }
    if let Some(sea) = &def.sea {
        deps.add_water(&sea.look, &root, &mut &*server);
    }
    MgeMap {
        def,
        deps,
        sky_shader: None,
        stream: None,
        nav: None,
    }
}

fn sync(
    editor: Res<Editor>,
    server: Res<AssetServer>,
    mut beside: ResMut<Beside>,
    mut maps: ResMut<Assets<MgeMap>>,
    mut tiles: ResMut<Assets<MgeTerrainTile>>,
    mut commands: Commands,
) {
    let wanted = editor.maps_beside();
    if wanted.is_empty() && beside.0.is_empty() {
        return;
    }
    beside.0.retain(|index, shown| {
        let keep = wanted.contains(index);
        if !keep {
            commands.entity(shown.root).despawn();
        }
        keep
    });
    if wanted.is_empty() {
        return;
    }
    let settings = MapSettings {
        // the editor keeps every map where its document says
        origin_distance: 0.0,
        streaming: None,
        ..editor.map().def.settings
    };
    for index in wanted {
        let document = &editor.project.maps[index];
        // only the open map is edited: what it left unsaved stays as it is
        let state = (document.revision(), document.dirty_tiles.len(), settings);
        match beside.0.get_mut(&index) {
            Some(shown) if shown.state == state => {}
            Some(shown) => {
                // replacing the asset makes the runtime respawn the map
                if let Some(mut map) = maps.get_mut(&shown.handle) {
                    *map = shown_map(document, settings, &server, &mut tiles);
                }
                shown.state = state;
            }
            None => {
                let handle = maps.add(shown_map(document, settings, &server, &mut tiles));
                let root = commands
                    .spawn((MapRoot(handle.clone()), BesideMap(index)))
                    .id();
                beside.0.insert(
                    index,
                    Shown {
                        root,
                        handle,
                        state,
                    },
                );
            }
        }
    }
}

/// The squares of scenery the game spawns and despawns, the ones it would
/// hold for a camera at the focus of the view brighter, with the distances
/// around that focus.
fn draw_cells(
    editor: Res<Editor>,
    camera: Single<&OrbitCamera, With<ViewportCamera>>,
    mut planned: Local<Option<(usize, u64, Option<StreamPlan>)>>,
    mut gizmos: Gizmos<CellGizmos>,
) {
    if !editor.show_cells || editor.staging() || editor.active_prefab.is_some() {
        return;
    }
    let map = editor.map();
    let key = (editor.active_map, map.revision());
    // the plan is made again only after an edit
    if (planned.as_ref()).is_none_or(|(index, revision, _)| (*index, *revision) != key) {
        *planned = Some((key.0, key.1, StreamPlan::of(&map.def)));
    }
    let focus = camera.focus;
    // maps in 2d lie in xy, others in xz
    let flat_xy = map.def.kind == MapKind::D2;
    let eye = match flat_xy {
        true => focus.truncate(),
        false => Vec2::new(focus.x, focus.z),
    };
    let lift = |at: Vec2| match flat_xy {
        true => at.extend(focus.z),
        false => Vec3::new(at.x, focus.y, at.y),
    };
    let ring = |gizmos: &mut Gizmos<CellGizmos>, radius: f32, color: Color| {
        let points = (0..=RING).map(|step| {
            let angle = step as f32 / RING as f32 * std::f32::consts::TAU;
            lift(eye + Vec2::from_angle(angle) * radius)
        });
        gizmos.linestrip(points, color);
    };
    if let Some((_, _, Some(plan))) = planned.as_ref() {
        let edge = plan.def.cell;
        for cell in plan.cells.keys() {
            let near = plan.distance(*cell, &[eye]) <= plan.def.radius;
            let min = cell.as_vec2() * edge;
            let corners = [
                min,
                min + Vec2::X * edge,
                min + Vec2::splat(edge),
                min + Vec2::Y * edge,
                min,
            ];
            gizmos.linestrip(corners.map(lift), if near { NEAR } else { FAR });
        }
        ring(&mut gizmos, plan.def.radius, NEAR);
        ring(&mut gizmos, plan.def.radius + plan.def.margin, FAR);
    }
    let terrain = map.def.terrain.as_ref();
    if let Some(terrain) = terrain.filter(|terrain| terrain.load_distance > 0.0) {
        ring(&mut gizmos, terrain.load_distance, TILES);
    }
}
