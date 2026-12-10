use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const TALL: &str = "models/tall.gltf";
const SMALL: &str = "models/small.gltf";
const BEND: &str = "assets/anims/bend.anim.ron";
const STRIDE: &str = "assets/anims/stride.anim.ron";
/// How far the clip bends the spine.
const BENT: f32 = 1.0;

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Hips a unit above the ground, the clips are made for this one.
const TALL_MODEL: &str = r#"{
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "Hips", "translation": [0, 1, 0], "children": [1]},
        {"name": "Spine", "translation": [0, 0.5, 0]}
    ]
}"#;

/// Half as tall and its bones go by other names.
const SMALL_MODEL: &str = r#"{
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "pelvis", "translation": [0, 0.5, 0], "children": [1]},
        {"name": "back", "translation": [0, 0.25, 0]}
    ]
}"#;

fn tall_rig() -> RigDef {
    let mut rig = RigDef::new(AssetRef::new(TALL), 0);
    rig.set_human(HumanBone::Hips, "Hips");
    rig.set_human(HumanBone::Spine, "Spine");
    rig.skeleton = vec![
        RigBone {
            name: "Hips".into(),
            parent: None,
            translation: Vec3::Y,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        },
        RigBone {
            name: "Spine".into(),
            parent: Some(0),
            translation: Vec3::Y * 0.5,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        },
    ];
    rig
}

fn small_rig() -> MgeRig {
    let mut rig = RigDef::new(AssetRef::new(SMALL), 0);
    rig.set_human(HumanBone::Hips, "pelvis");
    rig.set_human(HumanBone::Spine, "back");
    MgeRig(Arc::new(rig))
}

/// Holds the hips to the side and the spine bent.
fn bend() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.model = Some(AssetRef::new(TALL));
    let hips = Vec3::new(0.4, 1.0, 0.0);
    clip.track_mut("Hips").translation = Vec3Channel::Sampled(vec![(0.0, hips), (1.0, hips)]);
    let bent = Quat::from_rotation_x(BENT);
    clip.track_mut("Spine").rotation = RotChannel::Sampled(vec![(0.0, bent), (1.0, bent)]);
    clip
}

/// Walks two units a second.
fn stride() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.model = Some(AssetRef::new(TALL));
    clip.track_mut("Hips").translation = Vec3Channel::Sampled(vec![
        (0.0, Vec3::new(0.0, 1.0, 0.0)),
        (1.0, Vec3::new(2.0, 1.0, 0.0)),
    ]);
    clip.root_motion = RootMotionDef {
        bone: "Hips".into(),
        mode: RootMotionMode::Planar,
    };
    clip
}

fn write_world(name: &str, model: &str, rig: bool) -> PathBuf {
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
        source: model.into(),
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
    write(&root, TALL, TALL_MODEL);
    write(&root, SMALL, SMALL_MODEL);
    write(&root, BEND, bend().to_ron().unwrap());
    write(&root, STRIDE, stride().to_ron().unwrap());
    if rig {
        let path = RigDef::path_for(&AssetRef::new(TALL));
        write(&root, path.as_str(), tall_rig().to_ron().unwrap());
    }
    root
}

fn app(root: PathBuf) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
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
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    app.finish();
    app.cleanup();
    let world = app.world().resource::<AssetServer>().load("test.world.ron");
    app.insert_resource(ActiveWorld(world));
    app.world_mut().commands().spawn_map("level");
    app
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

fn local(app: &App, hero: Entity, name: &str) -> Transform {
    let skeleton = app.world().get::<MgeSkeleton>(hero);
    let bone = skeleton.and_then(|skeleton| skeleton.bone(name));
    bone.and_then(|bone| app.world().get::<Transform>(bone))
        .copied()
        .unwrap_or_default()
}

/// The model with a paused animator of both clips, once they loaded and the bones are found.
fn staged(name: &str, model: &str, rig: bool, retarget: bool) -> (App, Entity) {
    let mut app = app(write_world(name, model, rig));
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    let server = app.world().resource::<AssetServer>();
    let clips: [(&str, Handle<MgeClip>); 2] =
        [("bend", server.load(BEND)), ("stride", server.load(STRIDE))];
    let handles = [clips[0].1.clone(), clips[1].1.clone()];
    let mut animator = MgeAnimator::from_clips(clips);
    animator.paused = true;
    animator.retarget = retarget;
    let mut entity = app.world_mut().entity_mut(hero);
    entity.insert(animator);
    if model == SMALL {
        entity.insert(small_rig());
    }
    run_until(&mut app, |app| {
        let loaded = handles
            .iter()
            .all(|handle| app.world().resource::<Assets<MgeClip>>().contains(handle));
        loaded && app.world().get::<MgeSkeleton>(hero).is_some()
    });
    for _ in 0..3 {
        app.update();
    }
    (app, hero)
}

#[test]
fn a_clip_of_another_body_plays_by_the_parts_both_have() {
    let name = "a_clip_of_another_body_plays_by_the_parts_both_have";
    let (app, hero) = staged(name, SMALL, true, true);
    let back = local(&app, hero, "back");
    assert!(back.rotation.angle_between(Quat::from_rotation_x(BENT)) < 1e-3);
    assert_eq!(back.translation, Vec3::Y * 0.25);
    // the hips went half as far to the side, the body is half as tall
    let pelvis = local(&app, hero, "pelvis").translation;
    assert!(pelvis.distance(Vec3::new(0.2, 0.5, 0.0)) < 1e-3, "{pelvis}");
}

#[test]
fn a_clip_stays_as_it_is_on_the_body_it_was_made_for() {
    let name = "a_clip_stays_as_it_is_on_the_body_it_was_made_for";
    let (app, hero) = staged(name, TALL, true, true);
    assert_eq!(
        local(&app, hero, "Hips").translation,
        Vec3::new(0.4, 1.0, 0.0)
    );
    let spine = local(&app, hero, "Spine").rotation;
    assert!(spine.angle_between(Quat::from_rotation_x(BENT)) < 1e-5);
}

#[test]
fn an_animator_can_keep_clips_as_they_are() {
    let (app, hero) = staged("an_animator_can_keep_clips_as_they_are", SMALL, true, false);
    // no bone of this body goes by a name the clip knows
    assert_eq!(local(&app, hero, "back").rotation, Quat::IDENTITY);
    assert_eq!(local(&app, hero, "pelvis").translation, Vec3::Y * 0.5);
}

#[test]
fn a_clip_whose_model_has_no_rig_plays_by_names() {
    let name = "a_clip_whose_model_has_no_rig_plays_by_names";
    let (app, hero) = staged(name, SMALL, false, true);
    assert_eq!(local(&app, hero, "back").rotation, Quat::IDENTITY);
    let (app, hero) = staged(&format!("{name}_tall"), TALL, false, true);
    let spine = local(&app, hero, "Spine").rotation;
    assert!(spine.angle_between(Quat::from_rotation_x(BENT)) < 1e-5);
}

#[test]
fn a_smaller_body_walks_a_shorter_way() {
    let (mut app, hero) = staged("a_smaller_body_walks_a_shorter_way", SMALL, true, true);
    let mut animator = app.world_mut().get_mut::<MgeAnimator>(hero).unwrap();
    animator.play_with("stride", 0.0).paused = false;
    for _ in 0..5 {
        app.update();
    }
    // half a second at one unit a second, half of what the tall one walks
    let place = app.world().get::<Transform>(hero).unwrap().translation;
    assert!((place - Vec3::X * 0.5).length() < 1e-2, "{place}");
    let pelvis = local(&app, hero, "pelvis").translation;
    assert!(
        pelvis.x.abs() < 1e-3 && (pelvis.y - 0.5).abs() < 1e-3,
        "{pelvis}"
    );

    // the animator can change its mind while it runs
    app.world_mut()
        .get_mut::<MgeAnimator>(hero)
        .unwrap()
        .retarget = false;
    for _ in 0..3 {
        app.update();
    }
    let still = app.world().get::<Transform>(hero).unwrap().translation;
    assert!((still - place).length() < 1e-3, "{still}");
}
