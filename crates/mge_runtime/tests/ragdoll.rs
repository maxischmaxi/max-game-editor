//! Ragdolls: the bones of a model fall as bodies and are given back.
#![cfg(feature = "avian3d")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const TICK: f32 = 1.0 / 64.0;
const MODEL: &str = "models/doll.gltf";
/// How far above the floor the doll is put.
const LIFT: f32 = 0.2;

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// The bones of a body, 1.75 m to the top bone, standing with its arms out.
const DOLL: &str = r#"{
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "Hips", "translation": [0, 1, 0], "children": [1, 10, 13]},
        {"name": "Spine", "translation": [0, 0.15, 0], "children": [2, 4, 7]},
        {"name": "Neck", "translation": [0, 0.4, 0], "children": [3]},
        {"name": "Head", "translation": [0, 0.1, 0]},
        {"name": "LeftArm", "translation": [0.2, 0.35, 0], "children": [5]},
        {"name": "LeftForeArm", "translation": [0.28, 0, 0], "children": [6]},
        {"name": "LeftHand", "translation": [0.26, 0, 0]},
        {"name": "RightArm", "translation": [-0.2, 0.35, 0], "children": [8]},
        {"name": "RightForeArm", "translation": [-0.28, 0, 0], "children": [9]},
        {"name": "RightHand", "translation": [-0.26, 0, 0]},
        {"name": "LeftUpLeg", "translation": [0.1, -0.05, 0], "children": [11]},
        {"name": "LeftLeg", "translation": [0, -0.45, 0], "children": [12]},
        {"name": "LeftFoot", "translation": [0, -0.42, 0]},
        {"name": "RightUpLeg", "translation": [-0.1, -0.05, 0], "children": [14]},
        {"name": "RightLeg", "translation": [0, -0.45, 0], "children": [15]},
        {"name": "RightFoot", "translation": [0, -0.42, 0]}
    ]
}"#;

fn write_world(name: &str, active: bool) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let world = WorldDef {
        name: "test".into(),
        maps: vec![NamedRef {
            name: "level".into(),
            path: AssetRef::new("maps/level.map.ron"),
        }],
        default_map: Some("level".into()),
        ..Default::default()
    };
    write(&root, "test.world.ron", world.to_ron().unwrap());
    let mut doll = EntityDef::new(EntityId(1), "doll");
    doll.transform.translation = Vec3::new(0.0, LIFT, 0.0);
    doll.components = vec![
        ComponentDef::Model(ModelDef {
            source: MODEL.into(),
            scene: 0,
        }),
        ComponentDef::Ragdoll(RagdollDef {
            active,
            ..Default::default()
        }),
    ];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![doll],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());
    write(&root, MODEL, DOLL);
    root
}

fn run_until(app: &mut App, done: impl Fn(&mut App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

fn doll(app: &mut App) -> Option<Entity> {
    let mut query = app.world_mut().query::<(Entity, &MgeEntity)>();
    (query.iter(app.world()))
        .find(|(_, doll)| doll.id == EntityId(1))
        .map(|(entity, _)| entity)
}

fn bone(app: &mut App, name: &str) -> Option<Entity> {
    let mut query = app.world_mut().query::<(Entity, &Name)>();
    (query.iter(app.world()))
        .find(|(_, bone)| bone.as_str() == name)
        .map(|(entity, _)| entity)
}

/// Where a bone is in the world.
fn at(app: &mut App, name: &str) -> Vec3 {
    let bone = bone(app, name).unwrap();
    app.world()
        .get::<GlobalTransform>(bone)
        .unwrap()
        .translation()
}

/// The doll above a floor, its bones there.
fn staged(name: &str, active: bool) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: write_world(name, active).to_string_lossy().into_owned(),
            ..default()
        },
        TransformPlugin,
        bevy::world_serialization::WorldSerializationPlugin,
        bevy::gltf::GltfPlugin::default(),
        MgePlugin::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        TICK,
    )))
    .add_plugins(PhysicsPlugins::default());
    app.finish();
    app.cleanup();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(20.0, 1.0, 20.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));
    run_until(&mut app, |app| bone(app, "Head").is_some());
    let doll = doll(&mut app).unwrap();
    (app, doll)
}

#[test]
fn an_active_ragdoll_falls_and_stays_in_one_piece() {
    let (mut app, doll) = staged("ragdoll_falls", true);
    run(&mut app, 4.0);
    assert!(app.world().get::<Limp>(doll).is_some());
    assert_eq!(
        app.world().get::<Ragdoll>(doll).unwrap().parts().count(),
        11
    );
    let (head, hips) = (at(&mut app, "Head"), at(&mut app, "Hips"));
    assert!(
        head.y < 0.7 && hips.y < 0.6,
        "it still stands: head {head}, hips {hips}"
    );
    // on the floor, not in it
    for name in ["Head", "Hips", "LeftLeg", "RightForeArm"] {
        let place = at(&mut app, name);
        assert!(place.y > 0.0, "{name} sank to {place}");
    }
    // the joints held: every bone is as far from the one above as it was
    let lengths = [
        ("Hips", "Spine", 0.15),
        ("Neck", "Head", 0.1),
        ("LeftArm", "LeftForeArm", 0.28),
        ("RightForeArm", "RightHand", 0.26),
        ("LeftUpLeg", "LeftLeg", 0.45),
        ("RightLeg", "RightFoot", 0.42),
        ("Hips", "RightUpLeg", 0.112),
    ];
    for (above, below, length) in lengths {
        let apart = at(&mut app, above).distance(at(&mut app, below));
        assert!(
            (apart - length).abs() < 0.05,
            "{above} to {below} is {apart}"
        );
    }
    // the entity itself did not go anywhere
    let place = app.world().get::<Transform>(doll).unwrap().translation;
    assert_eq!(place, Vec3::new(0.0, LIFT, 0.0));
}

#[test]
fn a_ragdoll_falls_when_the_game_says_so_and_gets_up_again() {
    let (mut app, doll) = staged("ragdoll_switched", false);
    run(&mut app, 1.0);
    let stands = Vec3::new(0.0, 1.65 + LIFT, 0.0);
    assert!(at(&mut app, "Head").distance(stands) < 0.001);
    let hips = bone(&mut app, "Hips").unwrap();
    assert!(app.world().get::<RigidBody>(hips).is_none());
    assert!(app.world().get::<Limp>(doll).is_none());

    app.world_mut().get_mut::<Ragdoll>(doll).unwrap().active = true;
    run(&mut app, 3.0);
    assert!(app.world().get::<RigidBody>(hips).is_some());
    assert!(app.world().get::<Limp>(doll).is_some());
    assert!(at(&mut app, "Head").y < 0.7);

    app.world_mut().get_mut::<Ragdoll>(doll).unwrap().active = false;
    run(&mut app, 0.2);
    assert!(app.world().get::<RigidBody>(hips).is_none());
    assert!(app.world().get::<Limp>(doll).is_none());
    assert_eq!(app.world().get::<Ragdoll>(doll).unwrap().parts().count(), 0);
    let head = at(&mut app, "Head");
    assert!(head.distance(stands) < 0.001, "the head is at {head}");
    // and it stays up
    run(&mut app, 1.0);
    assert!(at(&mut app, "Head").distance(stands) < 0.001);
}

#[test]
fn a_fallen_body_keeps_the_speed_it_had() {
    let (mut app, doll) = staged("ragdoll_speed", false);
    (app.world_mut().entity_mut(doll)).insert(LinearVelocity(Vec3::new(4.0, 0.0, 0.0)));
    app.world_mut().get_mut::<Ragdoll>(doll).unwrap().active = true;
    run(&mut app, 0.5);
    let hips = at(&mut app, "Hips");
    assert!(hips.x > 1.0, "the hips are at {hips}");
}
