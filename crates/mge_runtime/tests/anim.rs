use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const MODEL: &str = "models/quad.gltf";
const SLIDE: &str = "anims/slide.anim.ron";
const TURN: &str = "anims/turn.anim.ron";
const WALK: &str = "anims/walk.anim.ron";

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A quad bound to the bone "bone", which sits one unit up.
fn write_quad(root: &Path) {
    let positions = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let mut buffer = Vec::new();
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
    buffer.extend_from_slice(&[0u8; 16]);
    for _ in 0..4 {
        for value in [1.0f32, 0.0, 0.0, 0.0] {
            buffer.extend_from_slice(&value.to_le_bytes());
        }
    }
    write(root, "models/quad.bin", &buffer);
    let gltf = r#"{
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [{"mesh": 0, "skin": 0, "name": "quad"},
                  {"name": "bone", "translation": [0, 1, 0]}],
        "skins": [{"joints": [1]}],
        "meshes": [{"primitives": [{"attributes":
            {"POSITION": 0, "NORMAL": 1, "JOINTS_0": 3, "WEIGHTS_0": 4}, "indices": 2}]}],
        "buffers": [{"uri": "quad.bin", "byteLength": 188}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 48},
            {"buffer": 0, "byteOffset": 48, "byteLength": 48},
            {"buffer": 0, "byteOffset": 96, "byteLength": 12},
            {"buffer": 0, "byteOffset": 108, "byteLength": 16},
            {"buffer": 0, "byteOffset": 124, "byteLength": 64}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3",
             "min": [0, 0, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"},
            {"bufferView": 3, "componentType": 5121, "count": 4, "type": "VEC4"},
            {"bufferView": 4, "componentType": 5126, "count": 4, "type": "VEC4"}
        ]
    }"#;
    write(root, MODEL, gltf);
}

/// Moves the bone two units along x within a second, once.
fn slide() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.looping = false;
    clip.track_mut("bone").translation =
        Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (1.0, Vec3::X * 2.0)]);
    clip
}

/// Turns the bone and leaves its place alone.
fn turn() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.track_mut("bone").rotation = RotChannel::Sampled(vec![
        (0.0, Quat::from_rotation_z(1.0)),
        (1.0, Quat::from_rotation_z(1.0)),
    ]);
    clip
}

/// Carries the model two units along x within a second, again and again, with a step on the way.
fn walk() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.track_mut("bone").translation = Vec3Channel::Sampled(vec![
        (0.0, Vec3::new(0.0, 1.0, 0.0)),
        (1.0, Vec3::new(2.0, 1.5, 0.0)),
    ]);
    clip.root_motion = RootMotionDef {
        bone: "bone".into(),
        mode: RootMotionMode::Planar,
    };
    clip.events.push(AnimEventDef {
        time: 0.25,
        name: "step".into(),
        value: EventValue::Int(7),
    });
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
    write_quad(&root);
    write(&root, SLIDE, slide().to_ron().unwrap());
    write(&root, TURN, turn().to_bytes().unwrap());
    write(&root, WALK, walk().to_ron().unwrap());
    root
}

#[derive(Resource, Default)]
struct Finished(Vec<String>);

#[derive(Resource, Default)]
struct Entered(Vec<String>);

#[derive(Resource, Default)]
struct Events(Vec<(String, EventValue, String)>);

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
    .init_resource::<Finished>()
    // every frame is a tenth of a second
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )))
    .init_resource::<Events>()
    .init_resource::<Entered>()
    .add_observer(|entered: On<AnimStateEntered>, mut seen: ResMut<Entered>| {
        seen.0.push(entered.state.clone());
    })
    .add_observer(|finished: On<AnimFinished>, mut seen: ResMut<Finished>| {
        seen.0.push(finished.state.clone());
    })
    .add_observer(|event: On<AnimEvent>, mut seen: ResMut<Events>| {
        seen.0
            .push((event.name.clone(), event.value.clone(), event.state.clone()));
    });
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

fn bone(app: &App, hero: Entity) -> Transform {
    let skeleton = app.world().get::<MgeSkeleton>(hero).unwrap();
    let bone = skeleton.bone("bone").unwrap();
    *app.world().get::<Transform>(bone).unwrap()
}

/// The map with an animator on the hero whose bones are found, paused at the start.
fn staged(name: &str) -> (App, Entity) {
    let mut app = app(write_world(name));
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    let server = app.world().resource::<AssetServer>().clone();
    let mut animator = MgeAnimator::from_clips([
        ("slide", server.load(SLIDE)),
        ("turn", server.load(TURN)),
        ("walk", server.load(WALK)),
    ]);
    animator.paused = true;
    app.world_mut().entity_mut(hero).insert(animator);
    run_until(&mut app, |app| {
        let loaded = app.world().resource::<Assets<MgeClip>>().len() == 3;
        loaded && app.world().get::<MgeSkeleton>(hero).is_some()
    });
    app.update();
    (app, hero)
}

const ANIMATOR: &str = "assets/anims/hero.animator.ron";

/// Two clips for the states of an animator to play.
fn clips() -> Vec<NamedRef> {
    [("slide", SLIDE), ("turn", TURN)]
        .into_iter()
        .map(|(name, path)| NamedRef {
            name: name.into(),
            path: AssetRef::new(path),
        })
        .collect()
}

/// The map with a hero that names an animator, as the editor writes it.
fn animated(name: &str, def: &AnimatorDef) -> (App, Entity) {
    let root = write_world(name);
    let mut hero_def = EntityDef::new(EntityId(1), "hero");
    hero_def.components = vec![
        ComponentDef::Model(ModelDef {
            source: MODEL.into(),
            scene: 0,
        }),
        ComponentDef::Animator(AnimatorRefDef {
            asset: ANIMATOR.into(),
        }),
    ];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![hero_def],
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    };
    write(&root, "maps/level.map.ron", map.to_ron().unwrap());
    write(&root, ANIMATOR, def.to_ron().unwrap());

    let mut app = app(root);
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    (app, hero)
}

/// Waits until the animator of the hero has loaded and found its bones.
fn settle(app: &mut App, hero: Entity) {
    run_until(app, |app| {
        let ready = app
            .world()
            .get::<MgeAnimator>(hero)
            .is_some_and(|animator| !animator.state().is_empty());
        let loaded = app.world().resource::<Assets<MgeClip>>().len() == 2;
        ready && loaded && app.world().get::<MgeSkeleton>(hero).is_some()
    });
}

fn animator(app: &mut App, hero: Entity) -> Mut<'_, MgeAnimator> {
    app.world_mut().get_mut::<MgeAnimator>(hero).unwrap()
}

#[test]
fn a_clip_moves_the_bone_it_names() {
    let (mut app, hero) = staged("a_clip_moves_the_bone_it_names");
    assert_eq!(bone(&app, hero).translation, Vec3::ZERO);
    assert_eq!(animator(&mut app, hero).state(), "slide");

    animator(&mut app, hero).seek(0.5);
    app.update();
    assert!((bone(&app, hero).translation - Vec3::X).length() < 1e-5);
    assert!((animator(&mut app, hero).progress() - 0.5).abs() < 1e-5);
}

#[test]
fn a_clip_that_does_not_loop_stops_at_its_end() {
    let (mut app, hero) = staged("a_clip_that_does_not_loop_stops_at_its_end");
    animator(&mut app, hero).paused = false;
    for _ in 0..3 {
        app.update();
    }
    let x = bone(&app, hero).translation.x;
    assert!(x > 0.1 && x < 1.9, "{x}");
    assert!(app.world().resource::<Finished>().0.is_empty());

    for _ in 0..15 {
        app.update();
    }
    assert!((bone(&app, hero).translation - Vec3::X * 2.0).length() < 1e-5);
    assert!(animator(&mut app, hero).finished());
    assert_eq!(app.world().resource::<Finished>().0, ["slide"]);

    animator(&mut app, hero).replay("slide").paused = true;
    app.update();
    assert!(!animator(&mut app, hero).finished());
}

#[test]
fn switching_clips_puts_untouched_bones_back_to_rest() {
    let (mut app, hero) = staged("switching_clips_puts_untouched_bones_back_to_rest");
    animator(&mut app, hero).seek(1.0);
    app.update();
    assert!(bone(&app, hero).translation.x > 1.9);

    animator(&mut app, hero).play_with("turn", 0.0);
    app.update();
    let bone = bone(&app, hero);
    // the turn has no track for the place, the bone is back where the model has it
    assert!((bone.translation - Vec3::Y).length() < 1e-5, "{bone:?}");
    assert!(bone.rotation.angle_between(Quat::from_rotation_z(1.0)) < 1e-4);
}

#[test]
fn a_switch_blends_from_the_pose_it_left() {
    let (mut app, hero) = staged("a_switch_blends_from_the_pose_it_left");
    animator(&mut app, hero).seek(1.0);
    app.update();

    let animator = &mut animator(&mut app, hero);
    animator.play_with("turn", 0.4);
    animator.paused = false;
    app.update();
    app.update();
    let x = bone(&app, hero).translation.x;
    assert!(x > 0.05 && x < 1.95, "{x}");
    for _ in 0..5 {
        app.update();
    }
    assert!(bone(&app, hero).translation.x.abs() < 1e-5);
    // asking for what plays already changes nothing
    let before = self::animator(&mut app, hero).time();
    self::animator(&mut app, hero).play("turn").paused = true;
    assert_eq!(self::animator(&mut app, hero).time(), before);
    self::animator(&mut app, hero).play("missing");
    assert!(self::animator(&mut app, hero).is_in("turn"));
}

#[test]
fn root_motion_moves_the_animator_and_not_the_bone() {
    let (mut app, hero) = staged("root_motion_moves_the_animator_and_not_the_bone");
    animator(&mut app, hero).play_with("walk", 0.0).paused = false;
    for _ in 0..15 {
        app.update();
    }
    // a second and a half at two units a second, over the end of the clip
    let place = app.world().get::<Transform>(hero).unwrap().translation;
    assert!((place - Vec3::X * 3.0).length() < 1e-3, "{place}");
    let moved = app.world().get::<RootMotion>(hero).unwrap().translation;
    assert!((moved - Vec3::X * 0.2).length() < 1e-3, "{moved}");
    // the bone keeps its place on the ground and still bobs
    let bone = bone(&app, hero).translation;
    assert!(
        bone.x.abs() < 1e-4 && (bone.y - 1.25).abs() < 1e-3,
        "{bone}"
    );
}

#[test]
fn root_motion_can_be_left_to_the_game() {
    let (mut app, hero) = staged("root_motion_can_be_left_to_the_game");
    let mut animator = animator(&mut app, hero);
    animator.apply_root_motion = false;
    animator.play_with("walk", 0.0).paused = false;
    for _ in 0..5 {
        app.update();
    }
    let place = app.world().get::<Transform>(hero).unwrap().translation;
    assert!(place.length() < 1e-5, "{place}");
    let moved = app.world().get::<RootMotion>(hero).unwrap().translation;
    assert!((moved - Vec3::X * 0.2).length() < 1e-3, "{moved}");
}

#[test]
fn an_event_is_triggered_each_time_the_clip_passes_it() {
    let (mut app, hero) = staged("an_event_is_triggered_each_time_the_clip_passes_it");
    animator(&mut app, hero).play_with("walk", 0.0).paused = false;
    for _ in 0..5 {
        app.update();
    }
    let step = ("step".to_owned(), EventValue::Int(7), "walk".to_owned());
    assert_eq!(
        app.world().resource::<Events>().0,
        std::slice::from_ref(&step)
    );
    for _ in 0..10 {
        app.update();
    }
    assert_eq!(app.world().resource::<Events>().0, [step.clone(), step]);
}

#[test]
fn an_animator_named_in_the_map_runs_its_transitions() {
    let mut def = AnimatorDef {
        clips: clips(),
        params: vec![ParamDef {
            name: "go".into(),
            kind: ParamKind::Trigger,
        }],
        layers: vec![LayerDef::new("base")],
    };
    let layer = &mut def.layers[0];
    layer.states = vec![
        StateDef::new("still", MotionDef::Clip(1)),
        StateDef::new("moving", MotionDef::Clip(0)),
    ];
    let mut go = TransitionDef::new(TransitionFrom::State(0), 1);
    go.duration = 0.0;
    go.conditions = vec![ConditionDef {
        param: "go".into(),
        test: ConditionTest::Trigger,
    }];
    layer.transitions = vec![go];

    let (mut app, hero) = animated("an_animator_named_in_the_map_runs_its_transitions", &def);
    run_until(&mut app, |app| {
        app.world().get::<MgeAnimator>(hero).is_some()
    });
    // asked for before anything has loaded
    animator(&mut app, hero).trigger("go");
    settle(&mut app, hero);
    app.update();

    assert!(animator(&mut app, hero).is_in("moving"));
    assert!(
        app.world()
            .resource::<Entered>()
            .0
            .contains(&"moving".to_owned())
    );
    // the trigger is used up, the state is not entered again
    let entered = app.world().resource::<Entered>().0.len();
    app.update();
    assert_eq!(app.world().resource::<Entered>().0.len(), entered);
}

#[test]
fn states_inside_a_machine_go_by_their_path() {
    let mut def = AnimatorDef {
        clips: clips(),
        params: Vec::new(),
        layers: vec![LayerDef::new("base")],
    };
    let combat = SubMachineDef {
        states: vec![
            StateDef::new("attack", MotionDef::Clip(1)),
            StateDef::new("guard", MotionDef::Clip(0)),
        ],
        ..default()
    };
    def.layers[0].states = vec![
        StateDef::new("idle", MotionDef::Clip(0)),
        StateDef::new("combat", MotionDef::Machine(Box::new(combat))),
        StateDef::new("guard", MotionDef::Clip(0)),
    ];

    let (mut app, hero) = animated("states_inside_a_machine_go_by_their_path", &def);
    settle(&mut app, hero);
    animator(&mut app, hero).paused = true;
    app.update();
    assert_eq!(animator(&mut app, hero).state(), "idle");

    // a name no other state has is enough
    animator(&mut app, hero).play_with("attack", 0.0);
    assert_eq!(animator(&mut app, hero).state(), "combat/attack");
    app.update();
    // the clip of the state inside the machine is what moves the bone
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!((angle - 1.0).abs() < 1e-3, "{angle}");
    let animator = |app: &mut App| animator(app, hero).clone();
    for name in ["combat", "attack", "combat/attack"] {
        assert!(animator(&mut app).is_in(name), "{name}");
    }
    for name in ["idle", "com", "tack", "guard", ""] {
        assert!(!animator(&mut app).is_in(name), "{name}");
    }
    assert_eq!(
        app.world().resource::<Entered>().0.last().unwrap(),
        "combat/attack"
    );

    // the machine plays already, so asking for it changes nothing
    let entered = app.world().resource::<Entered>().0.len();
    self::animator(&mut app, hero).play("combat");
    app.update();
    assert_eq!(animator(&mut app).state(), "combat/attack");
    assert_eq!(app.world().resource::<Entered>().0.len(), entered);

    self::animator(&mut app, hero).play_with("combat/guard", 0.0);
    assert_eq!(animator(&mut app).state(), "combat/guard");
    // the state that is called just that wins over the one inside the machine
    self::animator(&mut app, hero).play_with("guard", 0.0);
    app.update();
    assert_eq!(animator(&mut app).state(), "guard");
    assert!(!animator(&mut app).is_in("combat"));
    assert_eq!(
        app.world().resource::<Entered>().0[entered..],
        ["combat/guard", "guard"]
    );
}

#[test]
fn a_blend_follows_its_parameter() {
    let mut def = AnimatorDef {
        clips: clips(),
        params: vec![ParamDef {
            name: "speed".into(),
            kind: ParamKind::Float(0.0),
        }],
        layers: vec![LayerDef::new("base")],
    };
    def.layers[0].states = vec![StateDef::new(
        "move",
        MotionDef::Blend1d {
            param: "speed".into(),
            children: vec![(0.0, MotionDef::Clip(0)), (1.0, MotionDef::Clip(1))],
        },
    )];

    let (mut app, hero) = animated("a_blend_follows_its_parameter", &def);
    settle(&mut app, hero);
    animator(&mut app, hero).paused = true;
    app.update();
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!(angle.abs() < 1e-4, "{angle}");

    animator(&mut app, hero).set_float("speed", 0.5);
    app.update();
    assert_eq!(animator(&mut app, hero).float("speed"), 0.5);
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!((angle - 0.5).abs() < 1e-3, "{angle}");

    animator(&mut app, hero).set_float("speed", 1.0);
    app.update();
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!((angle - 1.0).abs() < 1e-3, "{angle}");
}

#[test]
fn a_layer_shows_by_its_weight_on_the_bones_of_its_mask() {
    let mut def = AnimatorDef {
        clips: clips(),
        params: Vec::new(),
        layers: vec![
            LayerDef::new("base"),
            LayerDef::new("top"),
            LayerDef::new("other"),
        ],
    };
    def.layers[0].states = vec![StateDef::new("slide", MotionDef::Clip(0))];
    for layer in &mut def.layers[1..] {
        layer.states = vec![StateDef::new("turn", MotionDef::Clip(1))];
        layer.weight = 0.0;
    }
    def.layers[1].mask = vec!["bone".into()];
    // a bone that is not above the one the clip turns
    def.layers[2].mask = vec!["quad".into()];

    let (mut app, hero) = animated("a_layer_shows_by_its_weight_on_the_bones_of_its_mask", &def);
    settle(&mut app, hero);
    animator(&mut app, hero).paused = true;
    app.update();
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!(angle.abs() < 1e-4, "{angle}");

    animator(&mut app, hero).set_layer_weight("other", 1.0);
    app.update();
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!(angle.abs() < 1e-4, "{angle}");

    animator(&mut app, hero).set_layer_weight("top", 0.5);
    app.update();
    let (_, angle) = bone(&app, hero).rotation.to_axis_angle();
    assert!((angle - 0.5).abs() < 1e-3, "{angle}");
    assert_eq!(animator(&mut app, hero).state_on(1), "turn");
}

/// Not a test of what is right: prints what a crowd costs per frame.
///
/// `cargo test -p mge_runtime --test anim crowd -- --ignored --nocapture`
#[test]
#[ignore]
fn a_crowd_of_animators_is_cheap() {
    const ANIMATORS: usize = 100;
    const BONES: usize = 60;
    const FRAMES: u32 = 300;

    let mut app = app(write_world("a_crowd_of_animators_is_cheap"));
    let clip = |phase: f32| {
        let mut clip = AnimClipDef::new(1.0);
        for bone in 0..BONES {
            let keys = (0..=30).map(|frame| {
                let time = frame as f32 / 30.0;
                let angle = (time * std::f32::consts::TAU + phase + bone as f32).sin();
                (time, Quat::from_rotation_z(angle * 0.3))
            });
            clip.track_mut(&format!("bone{bone}")).rotation = RotChannel::Sampled(keys.collect());
        }
        clip
    };
    let (walk, run) = {
        let mut clips = app.world_mut().resource_mut::<Assets<MgeClip>>();
        (clips.add(clip(0.0)), clips.add(clip(1.0)))
    };
    let mut crowd = Vec::new();
    for _ in 0..ANIMATORS {
        let animator = MgeAnimator::from_clips([("walk", walk.clone()), ("run", run.clone())]);
        let root = app.world_mut().spawn((Transform::default(), animator)).id();
        let mut parent = root;
        for bone in 0..BONES {
            let name = Name::new(format!("bone{bone}"));
            let at = Transform::from_xyz(0.0, 0.1, 0.0);
            parent = app.world_mut().spawn((name, at, ChildOf(parent))).id();
        }
        crowd.push(root);
    }
    run_until(&mut app, |app| {
        let world = app.world();
        crowd
            .iter()
            .all(|root| world.get::<MgeSkeleton>(*root).is_some())
    });

    let measure = |label: &str, app: &mut App| {
        for _ in 0..20 {
            app.update();
        }
        let start = Instant::now();
        for _ in 0..FRAMES {
            app.update();
        }
        let frame = start.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64;
        println!("{ANIMATORS} animators with {BONES} bones, {label}: {frame:.3} ms a frame");
    };
    measure("one clip", &mut app);
    // every frame starts a new blend, so two clips are sampled all the time
    for frame in 0..FRAMES + 20 {
        let state = if frame % 2 == 0 { "run" } else { "walk" };
        for root in &crowd {
            animator(&mut app, *root).play_with(state, 1000.0);
        }
        app.update();
    }
    measure("in a blend", &mut app);
    for root in &crowd {
        animator(&mut app, *root).paused = true;
    }
    measure("paused", &mut app);
    for root in &crowd {
        app.world_mut().entity_mut(*root).remove::<MgeAnimator>();
    }
    measure("without an animator", &mut app);
}
