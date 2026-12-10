use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::mesh::morph::MorphWeights;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const MODEL: &str = "models/face.gltf";
const SMILE: &str = "assets/anims/smile.anim.ron";
const STILL: &str = "assets/anims/still.anim.ron";

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A quad whose mesh has two targets, the second without a name of its own.
fn write_face(root: &Path) {
    let mut buffer = Vec::new();
    let positions = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    for value in positions.iter().flatten() {
        buffer.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..4 {
        for value in [0.0f32, 0.0, 1.0] {
            buffer.extend_from_slice(&value.to_le_bytes());
        }
    }
    for index in [0u16, 1, 2, 0, 2, 3] {
        buffer.extend_from_slice(&index.to_le_bytes());
    }
    // both targets lift the corners
    for _ in 0..4 {
        for value in [0.0f32, 0.5, 0.0] {
            buffer.extend_from_slice(&value.to_le_bytes());
        }
    }
    assert_eq!(buffer.len(), 156);
    write(root, "models/face.bin", &buffer);
    let gltf = r#"{
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": "face"}],
        "meshes": [{
            "primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1}, "indices": 2,
                "targets": [{"POSITION": 3}, {"POSITION": 3}]}],
            "weights": [0, 0],
            "extras": {"targetNames": ["smile", "frown"]}
        }],
        "buffers": [{"uri": "face.bin", "byteLength": 156}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 48},
            {"buffer": 0, "byteOffset": 48, "byteLength": 48},
            {"buffer": 0, "byteOffset": 96, "byteLength": 12},
            {"buffer": 0, "byteOffset": 108, "byteLength": 48}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3",
             "min": [0, 0, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"},
            {"bufferView": 3, "componentType": 5126, "count": 4, "type": "VEC3",
             "min": [0, 0.5, 0], "max": [0, 0.5, 0]}
        ]
    }"#;
    write(root, MODEL, gltf);
}

/// Smiles more and more within a second, once.
fn smile() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.looping = false;
    clip.morph_mut("face", "smile").weight = ScalarCurve {
        keys: vec![ScalarKey::new(0.0, 0.0), ScalarKey::new(1.0, 1.0)],
    };
    clip
}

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
    write_face(&root);
    write(&root, SMILE, smile().to_ron().unwrap());
    write(&root, STILL, AnimClipDef::new(1.0).to_ron().unwrap());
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

/// The two weights of the face.
fn weights(app: &mut App) -> [f32; 2] {
    let mut query = app.world_mut().query::<&MorphWeights>();
    let weights = query.single(app.world()).unwrap().weights();
    [weights[0], weights[1]]
}

fn animator(app: &mut App, hero: Entity) -> Mut<'_, MgeAnimator> {
    app.world_mut().get_mut::<MgeAnimator>(hero).unwrap()
}

fn frames(app: &mut App, count: usize) {
    for _ in 0..count {
        app.update();
    }
}

/// The face with a paused animator of both clips, once they loaded and the model is there.
fn staged(name: &str) -> (App, Entity) {
    let mut app = app(write_world(name));
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    let server = app.world().resource::<AssetServer>();
    let clips: [(&str, Handle<MgeClip>); 2] =
        [("smile", server.load(SMILE)), ("still", server.load(STILL))];
    let handles = [clips[0].1.clone(), clips[1].1.clone()];
    let mut animator = MgeAnimator::from_clips(clips);
    animator.paused = true;
    app.world_mut().entity_mut(hero).insert(animator);
    run_until(&mut app, |app| {
        let loaded = handles
            .iter()
            .all(|handle| app.world().resource::<Assets<MgeClip>>().contains(handle));
        loaded && app.world().get::<MgeSkeleton>(hero).is_some()
    });
    frames(&mut app, 3);
    (app, hero)
}

#[test]
fn the_targets_of_a_model_go_by_their_names() {
    let (app, hero) = staged("the_targets_of_a_model_go_by_their_names");
    let skeleton = app.world().get::<MgeSkeleton>(hero).unwrap();
    let found: Vec<(&str, &str)> = skeleton.morphs().collect();
    assert_eq!(found, [("face", "smile"), ("face", "frown")]);
}

#[test]
fn a_clip_shapes_the_mesh() {
    let (mut app, hero) = staged("a_clip_shapes_the_mesh");
    assert_eq!(weights(&mut app), [0.0, 0.0]);
    animator(&mut app, hero).play_with("smile", 0.0).paused = false;
    frames(&mut app, 5);
    let [smile, frown] = weights(&mut app);
    assert!((smile - 0.5).abs() < 1e-2, "{smile}");
    assert_eq!(frown, 0.0);
    frames(&mut app, 10);
    assert_eq!(weights(&mut app), [1.0, 0.0]);
}

#[test]
fn the_game_holds_a_shape_over_the_clip() {
    let (mut app, hero) = staged("the_game_holds_a_shape_over_the_clip");
    let mut hold = animator(&mut app, hero);
    hold.set_morph("smile", 0.8).set_morph("frown", 0.25);
    hold.set_morph("nose", 1.0).set_morph("frown", f32::NAN);
    assert_eq!(hold.morph("smile"), Some(0.8));
    assert_eq!(hold.morph("frown"), Some(0.25));
    frames(&mut app, 2);
    assert_eq!(weights(&mut app), [0.8, 0.25]);

    // let go of, the smile is the clip's again and the frown nobody's
    let mut hold = animator(&mut app, hero);
    hold.clear_morph("smile").clear_morph("frown");
    assert_eq!(hold.morph("smile"), None);
    frames(&mut app, 2);
    assert_eq!(weights(&mut app), [0.0, 0.0]);
}

#[test]
fn a_shape_no_clip_names_is_left_to_the_game() {
    let (mut app, hero) = staged("a_shape_no_clip_names_is_left_to_the_game");
    let set = |app: &mut App, to: [f32; 2]| {
        let mut query = app.world_mut().query::<&mut MorphWeights>();
        let mut weights = query.single_mut(app.world_mut()).unwrap();
        weights.weights_mut().copy_from_slice(&to);
    };
    // the frown is in no clip
    set(&mut app, [0.0, 0.6]);
    animator(&mut app, hero).play_with("smile", 0.0).paused = false;
    frames(&mut app, 5);
    let [smile, frown] = weights(&mut app);
    assert!(smile > 0.3 && frown == 0.6, "{smile} {frown}");

    // a clip without the smile lets go of it, at nothing
    animator(&mut app, hero).play_with("still", 0.0);
    frames(&mut app, 2);
    assert_eq!(weights(&mut app), [0.0, 0.6]);
    set(&mut app, [0.4, 0.6]);
    frames(&mut app, 3);
    assert_eq!(weights(&mut app), [0.4, 0.6]);
}
