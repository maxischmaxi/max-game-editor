use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::ecs::system::RunSystemOnce;
use bevy::math::IVec2;
use bevy::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const CELLS: u32 = 8;
const TILE_SIZE: f32 = 16.0;

/// Not planar, so the diagonal every cell is split along matters.
fn height(x: i32, z: i32) -> f32 {
    0.05 * (x * z) as f32 + 0.3 * x as f32
}

fn tile(coord: IVec2) -> TerrainTile {
    let mut tile = TerrainTile::flat(CELLS, 0.0);
    let samples = CELLS as i32 + 1;
    for z in 0..samples {
        for x in 0..samples {
            tile.heights[(x + z * samples) as usize] =
                height(x + coord.x * CELLS as i32, z + coord.y * CELLS as i32);
        }
    }
    tile
}

fn rock(x: f32, z: f32) -> ScatterInstance {
    ScatterInstance {
        kind: 0,
        x,
        z,
        yaw: 0.0,
        scale: 2.0,
    }
}

fn write_world(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let write = |file: &str, bytes: Vec<u8>| {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    let coords = [IVec2::ZERO, IVec2::X];
    let mut hole = tile(IVec2::X);
    // cell (7, 7) of the second tile
    hole.set_hole(CELLS, 7 + 7 * CELLS as usize, true);
    let mut first = tile(IVec2::ZERO);
    first.instances = vec![rock(3.3, 2.4), rock(12.0, 12.0)];
    write("terrain/level.0_0.tile.bin", first.to_bytes().unwrap());
    write(
        "prefabs/rock.prefab.ron",
        PrefabDef::default().to_ron().unwrap().into_bytes(),
    );
    write("terrain/level.1_0.tile.bin", hole.to_bytes().unwrap());
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: Vec::new(),
        terrain: Some(TerrainDef {
            tile_size: TILE_SIZE,
            cells: CELLS,
            tiles: coords
                .map(|coord| TerrainTileRef {
                    coord,
                    path: TerrainDef::tile_path("level", coord),
                })
                .to_vec(),
            scatter: vec![ScatterKindDef {
                name: "rock".into(),
                source: Some(AssetRef::new("prefabs/rock.prefab.ron")),
                ..Default::default()
            }],
            ..Default::default()
        }),
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write("maps/level.map.ron", map.to_ron().unwrap().into_bytes());
    let world = WorldDef {
        name: "test".into(),
        maps: vec![NamedRef {
            name: "level".into(),
            path: AssetRef::new("maps/level.map.ron"),
        }],
        prefabs: Vec::new(),
        materials: Vec::new(),
        documents: Vec::new(),
        default_map: Some("level".into()),
        collision_layers: vec!["default".into()],
        languages: vec!["en".into()],
        fallback_fonts: Vec::new(),
        compress_textures: true,
        audio: Default::default(),
        imports: Default::default(),
    };
    write("test.world.ron", world.to_ron().unwrap().into_bytes());
    root
}

#[derive(Resource, Default)]
struct Ready(u32);

/// Spawns the map and waits until its terrain is there.
fn spawn(name: &str) -> (App, Entity) {
    let root = write_world(name);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        MgePlugin::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_resource::<Ready>()
    .add_observer(|_: On<MapReady>, mut ready: ResMut<Ready>| ready.0 += 1);
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    let map = app.world_mut().commands().spawn_map("level").id();
    let start = Instant::now();
    while app.world().resource::<Ready>().0 == 0 {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..3 {
        app.update();
    }
    (app, map)
}

fn height_at(app: &mut App, x: f32, z: f32) -> Option<f32> {
    app.world_mut()
        .run_system_once(move |terrain: Terrain| terrain.height_at(x, z))
        .unwrap()
}

#[test]
fn scattered_objects_stand_on_the_ground() {
    use mge_runtime::MgeTerrainTile;
    use mge_runtime::terrain::TerrainScatter;
    let (mut app, map) = spawn("scattered_objects_stand_on_the_ground");

    let tile_entity = app
        .world()
        .get::<TerrainTiles>(map)
        .unwrap()
        .entity(IVec2::ZERO)
        .unwrap();
    let mut holders = app
        .world_mut()
        .query::<(Entity, &TerrainScatter, &ChildOf)>();
    let found: Vec<_> = holders
        .iter(app.world())
        .map(|(entity, scatter, parent)| (entity, scatter.kind, parent.parent()))
        .collect();
    assert_eq!(found.len(), 1);
    let (holder, kind, parent) = found[0];
    assert_eq!((kind, parent), (0, tile_entity));

    let rocks = |app: &mut App| -> Vec<(Entity, Transform)> {
        let mut query = app
            .world_mut()
            .query_filtered::<(Entity, &Transform, &ChildOf), With<PrefabRoot>>();
        let mut rocks: Vec<_> = query
            .iter(app.world())
            .filter(|(_, _, parent)| parent.parent() == holder)
            .map(|(entity, transform, _)| (entity, *transform))
            .collect();
        rocks.sort_by(|a, b| a.1.translation.x.total_cmp(&b.1.translation.x));
        rocks
    };
    let before = rocks(&mut app);
    assert_eq!(before.len(), 2);
    // local to the tile center at (8, 8)
    let ground = height_at(&mut app, 3.3, 2.4).unwrap();
    assert!((before[0].1.translation - Vec3::new(3.3 - 8.0, ground, 2.4 - 8.0)).length() < 1e-4);
    assert_eq!(before[0].1.scale, Vec3::splat(2.0));

    // one more object keeps the two that are there
    let handle = app.world().get::<MgeTerrain>(map).unwrap().tiles[&IVec2::ZERO].clone();
    app.world_mut()
        .resource_mut::<Assets<MgeTerrainTile>>()
        .get_mut(&handle)
        .unwrap()
        .tile
        .instances
        .push(rock(14.0, 4.0));
    for _ in 0..3 {
        app.update();
    }
    let after = rocks(&mut app);
    assert_eq!(after.len(), 3);
    assert!(
        before
            .iter()
            .all(|old| after.iter().any(|new| new.0 == old.0))
    );

    // taking the first one away rebuilds the rest
    app.world_mut()
        .resource_mut::<Assets<MgeTerrainTile>>()
        .get_mut(&handle)
        .unwrap()
        .tile
        .instances
        .remove(0);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(rocks(&mut app).len(), 2);
}

#[test]
fn a_map_spawns_its_terrain() {
    let (mut app, map) = spawn("a_map_spawns_its_terrain");

    let tiles = app.world().get::<TerrainTiles>(map).unwrap();
    assert_eq!(tiles.iter().count(), 2);
    let second = tiles.entity(IVec2::X).unwrap();
    assert_eq!(app.world().get::<ChildOf>(second).unwrap().parent(), map);
    assert_eq!(
        app.world().get::<Transform>(second).unwrap().translation,
        Vec3::new(24.0, 0.0, 8.0)
    );
    assert!(app.world().get::<MgeTerrainCollider>(second).is_some());

    // 8 cells allow one coarser level next to the full one
    let mut surfaces = app
        .world_mut()
        .query_filtered::<&Mesh3d, With<mge_runtime::terrain::TerrainSurface>>();
    let handles: Vec<_> = surfaces.iter(app.world()).map(|mesh| mesh.0.id()).collect();
    assert_eq!(handles.len(), 4);
    let meshes = app.world().resource::<Assets<Mesh>>();
    assert!(handles.iter().all(|id| meshes.get(*id).is_some()));

    // cell (1, 1) of the first tile, lower triangle
    let expected = 0.35 + 0.65 * 0.35 + 0.2 * 0.05;
    assert!((height_at(&mut app, 3.3, 2.4).unwrap() - expected).abs() < 1e-5);
    assert!(height_at(&mut app, 17.0, 5.0).is_some());
    assert_eq!(height_at(&mut app, -1.0, 5.0), None);
    assert_eq!(height_at(&mut app, 31.0, 15.0), None, "hole");

    let hit = app
        .world_mut()
        .run_system_once(|terrain: Terrain| {
            terrain.raycast(Vec3::new(3.3, 50.0, 2.4), Dir3::NEG_Y, 100.0)
        })
        .unwrap()
        .unwrap();
    assert!((hit.y - expected).abs() < 1e-3, "{hit}");

    // the terrain leaves with the map
    app.world_mut().entity_mut(map).despawn();
    assert!(app.world().get_entity(second).is_err());
}

#[cfg(feature = "avian3d")]
#[test]
fn the_collider_follows_the_ground() {
    use avian3d::prelude::*;

    let (mut app, map) = spawn("the_collider_follows_the_ground");
    let tiles: Vec<(IVec2, Entity)> = app
        .world()
        .get::<TerrainTiles>(map)
        .unwrap()
        .iter()
        .collect();
    let points = [
        Vec2::new(3.3, 2.4),
        Vec2::new(3.7, 2.9),
        Vec2::new(9.1, 13.2),
        Vec2::new(15.5, 0.5),
        Vec2::new(20.2, 7.7),
        Vec2::new(27.9, 11.4),
    ];
    for point in points {
        let coord = (point / TILE_SIZE).floor().as_ivec2();
        let entity = tiles.iter().find(|(own, _)| *own == coord).unwrap().1;
        let center = app.world().get::<Transform>(entity).unwrap().translation;
        let collider = app.world().get::<Collider>(entity).unwrap();
        assert_eq!(
            app.world().get::<RigidBody>(entity),
            Some(&RigidBody::Static)
        );
        let (distance, _) = collider
            .cast_ray(
                center,
                Quat::IDENTITY,
                Vec3::new(point.x, 100.0, point.y),
                Vec3::NEG_Y,
                200.0,
                true,
            )
            .unwrap();
        let ground = height_at(&mut app, point.x, point.y).unwrap();
        assert!(
            (100.0 - distance - ground).abs() < 1e-3,
            "{point}: collider {} != {ground}",
            100.0 - distance
        );
    }

    // nothing to stand on over the hole
    let entity = tiles.iter().find(|(own, _)| *own == IVec2::X).unwrap().1;
    let center = app.world().get::<Transform>(entity).unwrap().translation;
    let collider = app.world().get::<Collider>(entity).unwrap();
    let hit = collider.cast_ray(
        center,
        Quat::IDENTITY,
        Vec3::new(31.0, 100.0, 15.0),
        Vec3::NEG_Y,
        200.0,
        true,
    );
    assert!(hit.is_none());
}
