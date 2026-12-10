#![cfg(feature = "avian3d")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const MODEL: &str = "models/legs.gltf";

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Hips a unit above the ground on two legs with knees slightly bent, the feet on the ground.
const LEGS: &str = r#"{
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "hips", "translation": [0, 1, 0], "children": [1, 4]},
        {"name": "l_upper", "translation": [0.2, 0, 0], "children": [2]},
        {"name": "l_lower", "translation": [0, -0.5, 0.05], "children": [3]},
        {"name": "l_foot", "translation": [0, -0.5, -0.05]},
        {"name": "r_upper", "translation": [-0.2, 0, 0], "children": [5]},
        {"name": "r_lower", "translation": [0, -0.5, 0.05], "children": [6]},
        {"name": "r_foot", "translation": [0, -0.5, -0.05]}
    ]
}"#;

fn write_world(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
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
    write(&root, "test.world.ron", world.to_ron().unwrap());
    let mut hero = EntityDef::new(EntityId(1), "hero");
    hero.components = vec![ComponentDef::Model(ModelDef {
        source: MODEL.into(),
        scene: 0,
    })];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![hero],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());
    write(&root, MODEL, LEGS);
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

fn hero(app: &mut App) -> Option<Entity> {
    let mut query = app.world_mut().query::<(Entity, &MgeEntity)>();
    query
        .iter(app.world())
        .find(|(_, hero)| hero.id == EntityId(1))
        .map(|(entity, _)| entity)
}

/// Where a bone is in the world, as of the frame that ran last.
fn place(app: &App, hero: Entity, name: &str) -> Vec3 {
    let skeleton = app.world().get::<MgeSkeleton>(hero).unwrap();
    let bone = skeleton.bone(name).unwrap();
    app.world()
        .get::<GlobalTransform>(bone)
        .unwrap()
        .translation()
}

/// The legs with planted feet over ground whose top is at `left` and `right` under each foot.
fn staged(name: &str, left: Option<f32>, right: Option<f32>) -> (App, Entity) {
    staged_with(name, left, right, FootIk::new("left", "right", "hips"))
}

fn step(app: &mut App, x: f32, top: f32) {
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(0.3, 1.0, 2.0),
        Transform::from_xyz(x, top - 0.5, 0.0),
    ));
}

fn staged_with(name: &str, left: Option<f32>, right: Option<f32>, feet: FootIk) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: write_world(name).to_string_lossy().into_owned(),
            ..default()
        },
        TransformPlugin,
        bevy::world_serialization::WorldSerializationPlugin,
        bevy::gltf::GltfPlugin::default(),
        MgePlugin::default(),
        PhysicsPlugins::default(),
    ))
    .init_asset::<Mesh>()
    .init_asset::<Image>()
    .init_asset::<StandardMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.finish();
    app.cleanup();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    for (x, top) in [(0.2, left), (-0.2, right)] {
        if let Some(top) = top {
            step(&mut app, x, top);
        }
    }
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    let animator = MgeAnimator::from_clips(Vec::<(String, Handle<MgeClip>)>::new())
        .with_ik_chain(IkChainDef::new("left", "l_foot", 2))
        .with_ik_chain(IkChainDef::new("right", "r_foot", 2));
    app.world_mut().entity_mut(hero).insert((animator, feet));
    run_until(&mut app, |app| {
        app.world().get::<MgeSkeleton>(hero).is_some()
    });
    for _ in 0..10 {
        app.update();
    }
    (app, hero)
}

fn near(found: Vec3, wanted: Vec3) {
    assert!(found.distance(wanted) < 1e-2, "{found} is not {wanted}");
}

#[test]
fn feet_on_even_ground_stay_where_the_clip_has_them() {
    let name = "feet_on_even_ground_stay_where_the_clip_has_them";
    let (app, hero) = staged(name, Some(0.0), Some(0.0));
    near(place(&app, hero, "hips"), Vec3::Y);
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.0, 0.0));
    near(place(&app, hero, "r_foot"), Vec3::new(-0.2, 0.0, 0.0));
}

#[test]
fn a_foot_steps_up_on_what_is_under_it() {
    let (app, hero) = staged("a_foot_steps_up_on_what_is_under_it", Some(0.2), Some(0.0));
    near(place(&app, hero, "hips"), Vec3::Y);
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.2, 0.0));
    near(place(&app, hero, "r_foot"), Vec3::new(-0.2, 0.0, 0.0));
}

#[test]
fn the_hips_sink_for_the_foot_that_stands_lower() {
    let name = "the_hips_sink_for_the_foot_that_stands_lower";
    let (mut app, hero) = staged(name, Some(0.0), Some(-0.2));
    near(place(&app, hero, "hips"), Vec3::Y * 0.8);
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.0, 0.0));
    near(place(&app, hero, "r_foot"), Vec3::new(-0.2, -0.2, 0.0));

    // without the component the legs are back where the clips have them
    app.world_mut().entity_mut(hero).remove::<FootIk>();
    for _ in 0..10 {
        app.update();
    }
    near(place(&app, hero, "hips"), Vec3::Y);
    near(place(&app, hero, "r_foot"), Vec3::new(-0.2, 0.0, 0.0));
}

#[test]
fn ground_out_of_reach_leaves_the_legs_alone() {
    let name = "ground_out_of_reach_leaves_the_legs_alone";
    let (app, hero) = staged(name, Some(-3.0), None);
    near(place(&app, hero, "hips"), Vec3::Y);
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.0, 0.0));
    near(place(&app, hero, "r_foot"), Vec3::new(-0.2, 0.0, 0.0));
}

#[test]
fn the_ground_of_the_clips_can_be_off_the_origin() {
    let name = "the_ground_of_the_clips_can_be_off_the_origin";
    let feet = FootIk::new("left", "right", "hips").with_ground(0.1);
    // the clips walk a bit above the origin, and that is where the ground is
    let (app, hero) = staged_with(name, Some(0.1), Some(0.1), feet);
    near(place(&app, hero, "hips"), Vec3::Y);
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.0, 0.0));
}

#[test]
fn a_foot_takes_its_time_to_follow_the_ground() {
    let name = "a_foot_takes_its_time_to_follow_the_ground";
    let slow = FootIk::new("left", "right", "hips").with_smooth(0.5);
    let (mut app, hero) = staged_with(name, Some(0.0), Some(0.0), slow);
    step(&mut app, 0.2, 0.2);
    for _ in 0..3 {
        app.update();
    }
    let height = place(&app, hero, "l_foot").y;
    assert!(height > 0.01 && height < 0.15, "{height}");
    for _ in 0..60 {
        app.update();
    }
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.2, 0.0));

    let at_once = FootIk::new("left", "right", "hips").with_smooth(0.0);
    let (mut app, hero) = staged_with(&format!("{name}_not"), Some(0.0), Some(0.0), at_once);
    step(&mut app, 0.2, 0.2);
    for _ in 0..3 {
        app.update();
    }
    near(place(&app, hero, "l_foot"), Vec3::new(0.2, 0.2, 0.0));
}
