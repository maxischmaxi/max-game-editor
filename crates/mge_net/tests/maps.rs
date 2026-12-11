//! A server and two clients on a map that is read from its files.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::math::Vec3;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_net::exchange;
use mge_net::prelude::*;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const LAMP: u64 = 2;
const BOX: u64 = 3;
const CRATE: u64 = 4;

fn write(root: &Path, file: &str, text: String) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn write_world(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let named = |name: &str, path: &str| NamedRef {
        name: name.into(),
        path: AssetRef::new(path),
    };
    let world = WorldDef {
        name: "test".into(),
        maps: vec![named("level", "maps/level.map.ron")],
        prefabs: vec![named("crate", "prefabs/crate.prefab.ron")],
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
    let ground = EntityDef::new(EntityId(1), "ground");
    let mut lamp = EntityDef::new(EntityId(LAMP), "lamp");
    lamp.transform = TransformDef::from_translation(Vec3::new(0.0, 3.0, 0.0));
    let mut placed = EntityDef::new(EntityId(BOX), "box");
    placed.components = vec![ComponentDef::Mesh(MeshDef {
        shape: MeshShape::Cuboid { size: Vec3::ONE },
        material: None,
        cast_shadows: true,
    })];
    let mut instance = EntityDef::new(EntityId(CRATE), "placed crate");
    instance.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
        prefab: AssetRef::new("prefabs/crate.prefab.ron"),
        overrides: Vec::new(),
    })];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![ground, lamp, placed, instance],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    let mut body = EntityDef::new(EntityId(1), "body");
    body.components = vec![ComponentDef::Mesh(MeshDef {
        shape: MeshShape::Cuboid { size: Vec3::ONE },
        material: None,
        cast_shadows: true,
    })];
    let mut lid = EntityDef::new(EntityId(2), "lid");
    lid.parent = Some(EntityId(1));
    let prefab = PrefabDef {
        entities: vec![body, lid],
        ..Default::default()
    };
    write(&root, "test.world.ron", world.to_ron().unwrap());
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());
    write(&root, "prefabs/crate.prefab.ron", prefab.to_ron().unwrap());
    root
}

#[derive(Resource, Default)]
struct Ready(u32);

fn app(root: &Path) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
        MgePlugin::default(),
        NetPlugin {
            config: NetConfig {
                game: "maps".into(),
                ..default()
            },
        },
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_resource::<Ready>()
    .add_observer(|_: On<MapReady>, mut ready: ResMut<Ready>| ready.0 += 1)
    .replicate::<Transform>();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app
}

fn frame(server: &mut App, clients: &mut [&mut App]) {
    server.update();
    for client in clients.iter_mut() {
        exchange(server, client);
        client.update();
        exchange(server, client);
    }
}

fn run_until(server: &mut App, clients: &mut [&mut App], done: impl Fn(&App, &[&mut App]) -> bool) {
    let start = Instant::now();
    while !done(server, clients) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        frame(server, clients);
        // the files are read on other threads
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn placed(app: &App, id: u64) -> Option<Entity> {
    (app.world().resource::<NetEntities>()).get(NetId::placed("level", id))
}

fn at(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

#[test]
fn two_clients_see_the_map_of_the_server_move() {
    let root = write_world("two_clients_see_the_map_of_the_server_move");
    let mut server = app(&root);
    server.insert_resource(NetServer::local());
    server.world_mut().spawn(MapByName("level".into()));
    run_until(&mut server, &mut [], |server, _| {
        server.world().resource::<Ready>().0 == 1
    });
    // it moved before anybody joined
    let lamp = placed(&server, LAMP).expect("the map named what it placed");
    server
        .world_mut()
        .get_mut::<Transform>(lamp)
        .unwrap()
        .translation
        .x = 5.0;
    // and the server made something of its own
    let made = server
        .world_mut()
        .spawn((
            NetSpawn::new("crate"),
            Transform::from_xyz(1.0, 2.0, 3.0),
            NetOwner(2),
        ))
        .id();

    let mut one = app(&root);
    let mut two = app(&root);
    for (id, client) in [(1, &mut one), (2, &mut two)] {
        let link = server
            .world_mut()
            .resource_mut::<NetServer>()
            .local_client(id);
        client.insert_resource(link);
    }
    // nobody tells the clients which map: they open what the server has open
    run_until(&mut server, &mut [&mut one, &mut two], |_, clients| {
        clients.iter().all(|client| {
            client.world().resource::<Ready>().0 == 1
                && placed(client, LAMP).is_some_and(|lamp| at(client, lamp).x == 5.0)
        })
    });

    for client in [&mut one, &mut two] {
        let lamp = placed(client, LAMP).unwrap();
        assert_eq!(at(client, lamp), Vec3::new(5.0, 3.0, 0.0));
        let name = client.world().get::<Name>(lamp).unwrap();
        assert_eq!(name.as_str(), "lamp");
        // what was not touched is where the map put it
        assert_eq!(at(client, placed(client, BOX).unwrap()), Vec3::ZERO);
    }

    // entities move on the server, the clients follow
    for step in 1..=20 {
        let x = 5.0 + step as f32 * 0.25;
        server
            .world_mut()
            .get_mut::<Transform>(lamp)
            .unwrap()
            .translation
            .x = x;
        let mut body = server.world_mut().get_mut::<Transform>(made).unwrap();
        body.translation.y = x;
        for _ in 0..2 {
            frame(&mut server, &mut [&mut one, &mut two]);
        }
        for client in [&one, &two] {
            assert_eq!(
                at(client, placed(client, LAMP).unwrap()).x,
                x,
                "step {step}"
            );
        }
    }

    // the prefab of the server is the same prefab on the clients
    run_until(&mut server, &mut [&mut one, &mut two], |_, clients| {
        clients.iter().all(|client| {
            let made = client
                .world()
                .resource::<NetEntities>()
                .get(NetId::Spawned(1));
            made.is_some_and(|made| client.world().get::<Children>(made).is_some())
        })
    });
    for client in [&mut one, &mut two] {
        let made = (client.world().resource::<NetEntities>())
            .get(NetId::Spawned(1))
            .unwrap();
        assert_eq!(at(client, made), Vec3::new(1.0, 10.0, 3.0));
        assert_eq!(client.world().get::<NetOwner>(made), Some(&NetOwner(2)));
        let mut names = client.world_mut().query::<&Name>();
        let names: Vec<&str> = names.iter(client.world()).map(Name::as_str).collect();
        assert!(names.contains(&"lid"), "{names:?}");
    }

    // what the server takes away is gone everywhere
    let gone = placed(&server, BOX).unwrap();
    server.world_mut().despawn(gone);
    server.world_mut().despawn(made);
    for _ in 0..4 {
        frame(&mut server, &mut [&mut one, &mut two]);
    }
    for client in [&one, &two] {
        assert!(placed(client, BOX).is_none());
        assert!(
            client
                .world()
                .resource::<NetEntities>()
                .get(NetId::Spawned(1))
                .is_none()
        );
        assert!(placed(client, LAMP).is_some());
    }
}

/// The lid of the crate placed in the map.
fn lid(app: &App) -> Option<Entity> {
    let instance = placed(app, CRATE)?;
    let body = app.world().get::<Children>(instance)?.first().copied()?;
    let lid = app.world().get::<Children>(body)?.first().copied()?;
    Some(lid)
}

#[test]
fn what_a_placed_prefab_spawned_moves_on_the_clients() {
    let root = write_world("nested");
    let mut server = app(&root);
    server.insert_resource(NetServer::local());
    server.world_mut().spawn(MapByName("level".into()));
    let mut one = app(&root);
    let link = (server.world_mut().resource_mut::<NetServer>()).local_client(1);
    one.insert_resource(link);
    run_until(&mut server, &mut [&mut one], |server, clients| {
        lid(server).is_some() && lid(clients[0]).is_some()
    });
    let (theirs, ours) = (lid(&server).unwrap(), lid(&one).unwrap());
    let id = server.world().get::<NetId>(theirs).copied();
    assert!(id.is_some(), "the lid has no id");
    assert_eq!(one.world().get::<NetId>(ours).copied(), id);
    // and the body has another one
    let body = server.world().get::<ChildOf>(theirs).unwrap().parent();
    let other = server.world().get::<NetId>(body).copied();
    assert!(other.is_some() && other != id, "{other:?} {id:?}");

    server
        .world_mut()
        .get_mut::<Transform>(theirs)
        .unwrap()
        .translation
        .y = 7.0;
    run_until(&mut server, &mut [&mut one], |_, clients| {
        at(clients[0], ours).y == 7.0
    });
}
