//! A terrain with a load distance keeps the tiles around its anchors only.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::ecs::system::RunSystemOnce;
use bevy::math::IVec2;
use bevy::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const CELLS: u32 = 8;
const TILE_SIZE: f32 = 16.0;
/// Tiles in a row along x.
const TILES: i32 = 6;

fn write_world(name: &str, load_distance: f32) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let write = |file: &str, bytes: Vec<u8>| {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    let coords: Vec<IVec2> = (0..TILES).map(|x| IVec2::new(x, 0)).collect();
    for coord in &coords {
        let tile = TerrainTile::flat(CELLS, coord.x as f32);
        let path = TerrainDef::tile_path("level", *coord);
        write(path.as_str(), tile.to_bytes().unwrap());
    }
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: Vec::new(),
        terrain: Some(TerrainDef {
            tile_size: TILE_SIZE,
            cells: CELLS,
            tiles: coords
                .iter()
                .map(|coord| TerrainTileRef {
                    coord: *coord,
                    path: TerrainDef::tile_path("level", *coord),
                })
                .collect(),
            load_distance,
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

/// The tiles that stood when the map said it has ground, none before.
#[derive(Resource, Default)]
struct Grounded(Option<Vec<i32>>);

struct Game {
    app: App,
    map: Entity,
    anchor: Entity,
}

impl Game {
    /// Spawns the map with an anchor at `x` and waits for the map.
    fn new(name: &str, load_distance: f32, x: f32) -> Self {
        let root = write_world(name, load_distance);
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin {
                file_path: root.to_string_lossy().into_owned(),
                ..default()
            },
            MgePlugin::default(),
        ))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_resource::<Ready>()
        .init_resource::<Grounded>()
        .add_observer(|_: On<MapReady>, mut ready: ResMut<Ready>| ready.0 += 1)
        .add_observer(
            |grounded: On<MapGrounded>, tiles: Query<&TerrainTiles>, mut seen: ResMut<Grounded>| {
                let tiles = tiles.get(grounded.entity).unwrap();
                let mut columns: Vec<i32> = tiles.iter().map(|(coord, _)| coord.x).collect();
                columns.sort();
                seen.0 = Some(columns);
            },
        );
        let world = app.world().resource::<AssetServer>().load("test.world.ron");
        app.insert_resource(ActiveWorld(world));
        let anchor = app
            .world_mut()
            .spawn((StreamAnchor, Transform::from_xyz(x, 2.0, 8.0)))
            .id();
        let map = app.world_mut().commands().spawn_map("level").id();
        let mut game = Self { app, map, anchor };
        game.wait("the map", |game| game.app.world().resource::<Ready>().0 > 0);
        game
    }

    fn wait(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
            self.app.update();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The columns of the tiles that are there, in order.
    fn tiles(&self) -> Vec<i32> {
        let tiles = self.app.world().get::<TerrainTiles>(self.map).unwrap();
        let mut columns: Vec<i32> = tiles.iter().map(|(coord, _)| coord.x).collect();
        columns.sort();
        columns
    }

    /// Lets everything that is under way arrive.
    fn settle(&mut self) {
        for _ in 0..40 {
            self.app.update();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn walk_to(&mut self, x: f32) {
        let mut place = self
            .app
            .world_mut()
            .get_mut::<Transform>(self.anchor)
            .unwrap();
        place.translation.x = x;
    }

    fn loaded(&self) -> usize {
        self.app
            .world()
            .resource::<Assets<mge_runtime::MgeTerrainTile>>()
            .len()
    }
}

#[test]
fn a_terrain_without_a_load_distance_loads_all_of_it() {
    let mut game = Game::new("terrain_stream_all", 0.0, 8.0);
    game.settle();
    assert_eq!(game.tiles(), vec![0, 1, 2, 3, 4, 5]);
}

#[test]
fn tiles_come_and_go_with_the_anchor() {
    // tile 2 begins 24 away from the anchor
    let mut game = Game::new("terrain_stream_walk", 20.0, 8.0);
    game.wait("tiles", |game| game.tiles() == [0, 1]);
    game.settle();
    assert_eq!(game.tiles(), vec![0, 1]);
    assert_eq!(game.loaded(), 2);

    // a step closer loads the next one, the step back does not drop it
    game.walk_to(13.0);
    game.wait("the third tile", |game| game.tiles() == [0, 1, 2]);
    game.walk_to(8.0);
    game.settle();
    assert_eq!(game.tiles(), vec![0, 1, 2]);

    // the other end of the terrain
    game.walk_to(88.0);
    game.wait("the far tiles", |game| game.tiles() == [4, 5]);
    game.settle();
    assert_eq!(game.tiles(), vec![4, 5]);
    // what is not shown is not kept either
    assert_eq!(game.loaded(), 2);
    let entities =
        (game.app.world().get::<Children>(game.map)).map_or(0, |children| children.len());
    assert_eq!(entities, 2);

    // the ground under the anchor is the one of its tile
    let height = game
        .app
        .world_mut()
        .run_system_once(|terrain: Terrain| terrain.height_at(88.0, 8.0))
        .unwrap();
    assert_eq!(height, Some(5.0));
}

#[test]
fn nobody_to_load_for_loads_nothing() {
    let mut game = Game::new("terrain_stream_nobody", 20.0, 8.0);
    game.wait("tiles", |game| game.tiles() == [0, 1]);
    let anchor = game.anchor;
    game.app.world_mut().entity_mut(anchor).despawn();
    game.settle();
    // what is there stays
    assert_eq!(game.tiles(), vec![0, 1]);
}

#[test]
fn the_map_has_ground_once_the_tiles_around_the_anchor_stand() {
    let mut game = Game::new("grounded", 20.0, 8.0);
    game.wait("ground", |game| {
        game.app.world().resource::<Grounded>().0.is_some()
    });
    let seen = game.app.world_mut().resource_mut::<Grounded>().0.take();
    assert_eq!(seen, Some(vec![0, 1]));
    // the ground stands where the tiles are, colliders follow with physics
    assert_eq!(game.tiles(), vec![0, 1]);
    // once a map: walking on brings no second one
    game.walk_to(88.0);
    game.settle();
    assert_eq!(game.app.world().resource::<Grounded>().0, None);
}

#[test]
fn a_map_without_a_load_distance_has_ground_with_all_its_tiles() {
    let mut game = Game::new("grounded_whole", 0.0, 8.0);
    game.wait("ground", |game| {
        game.app.world().resource::<Grounded>().0.is_some()
    });
    let seen = game.app.world().resource::<Grounded>().0.clone().unwrap();
    assert_eq!(seen, (0..TILES).collect::<Vec<_>>());
}
