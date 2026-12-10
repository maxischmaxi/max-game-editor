use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

const MODEL: &str = "models/arm.gltf";
const WAVE: &str = "anims/wave.anim.ron";
const ANIMATOR: &str = "assets/anims/hero.animator.ron";
/// How far the clip turns the upper bone.
const WAVED: f32 = 0.5;

fn write(root: &Path, file: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Three bones in a row, each a unit above the one before, the first a unit above the model.
const ARM: &str = r#"{
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [
        {"name": "upper", "translation": [0, 1, 0], "children": [1]},
        {"name": "lower", "translation": [0, 1, 0], "children": [2]},
        {"name": "hand", "translation": [0, 1, 0]}
    ]
}"#;

/// Holds the upper bone turned for good.
fn wave() -> AnimClipDef {
    let mut clip = AnimClipDef::new(1.0);
    clip.track_mut("upper").rotation = RotChannel::Sampled(vec![
        (0.0, Quat::from_rotation_z(WAVED)),
        (1.0, Quat::from_rotation_z(WAVED)),
    ]);
    clip
}

fn write_world(name: &str, animator: bool) -> PathBuf {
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
    if animator {
        hero.components.push(ComponentDef::Animator(AnimatorRefDef {
            asset: ANIMATOR.into(),
        }));
        let def = AnimatorDef::of_clips(vec![NamedRef {
            name: "wave".into(),
            path: AssetRef::new(WAVE),
        }]);
        write(&root, ANIMATOR, def.to_ron().unwrap());
    }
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
    write(&root, MODEL, ARM);
    write(&root, WAVE, wave().to_ron().unwrap());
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
    // every frame is a tenth of a second, the time a target takes to come in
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

fn chain() -> IkChainDef {
    IkChainDef::new("arm", "hand", 2)
}

/// Waits until the clip plays on the bones of the hero.
fn settle(app: &mut App, hero: Entity) {
    run_until(app, |app| {
        app.world().get::<MgeSkeleton>(hero).is_some()
            && local(app, hero, "upper")
                .rotation
                .angle_between(Quat::from_rotation_z(WAVED))
                < 1e-4
    });
}

/// The arm with an animator that plays the clip and knows the chain "arm".
fn staged(name: &str) -> (App, Entity) {
    let mut app = app(write_world(name, false));
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    let clip = app.world().resource::<AssetServer>().load(WAVE);
    let animator = MgeAnimator::from_clips([("wave", clip)]).with_ik_chain(chain());
    app.world_mut().entity_mut(hero).insert(animator);
    settle(&mut app, hero);
    (app, hero)
}

fn animator(app: &mut App, hero: Entity) -> Mut<'_, MgeAnimator> {
    app.world_mut().get_mut::<MgeAnimator>(hero).unwrap()
}

fn bone(app: &App, hero: Entity, name: &str) -> Entity {
    let skeleton = app.world().get::<MgeSkeleton>(hero).unwrap();
    skeleton.bone(name).unwrap()
}

fn local(app: &App, hero: Entity, name: &str) -> Transform {
    let skeleton = app.world().get::<MgeSkeleton>(hero);
    let bone = skeleton.and_then(|skeleton| skeleton.bone(name));
    bone.and_then(|bone| app.world().get::<Transform>(bone))
        .copied()
        .unwrap_or_default()
}

/// Where a bone is in the world, as of the frame that ran last.
fn place(app: &App, hero: Entity, name: &str) -> GlobalTransform {
    *app.world()
        .get::<GlobalTransform>(bone(app, hero, name))
        .unwrap()
}

fn frames(app: &mut App, count: usize) {
    for _ in 0..count {
        app.update();
    }
}

#[test]
fn the_tip_of_a_chain_goes_to_its_target() {
    let (mut app, hero) = staged("the_tip_of_a_chain_goes_to_its_target");
    let rest = place(&app, hero, "hand").translation();
    let target = Vec3::new(1.0, 1.6, 0.4);
    assert!(rest.distance(target) > 0.5);

    animator(&mut app, hero).set_ik("arm", target);
    assert_eq!(animator(&mut app, hero).ik("arm").unwrap().position, target);
    frames(&mut app, 2);
    assert!(place(&app, hero, "hand").translation().distance(target) < 1e-3);
    // it stays there while the clip plays on
    frames(&mut app, 5);
    assert!(place(&app, hero, "hand").translation().distance(target) < 1e-3);
    // the bones are as long as they were
    assert_eq!(local(&app, hero, "lower").translation, Vec3::Y);
    assert_eq!(local(&app, hero, "hand").translation, Vec3::Y);
}

#[test]
fn a_target_out_of_reach_is_pointed_at() {
    let (mut app, hero) = staged("a_target_out_of_reach_is_pointed_at");
    let target = Vec3::new(9.0, 1.0, 0.0);
    animator(&mut app, hero).set_ik("arm", target);
    frames(&mut app, 3);
    let hand = place(&app, hero, "hand").translation();
    assert!(hand.distance(Vec3::new(2.0, 1.0, 0.0)) < 1e-3, "{hand}");
}

#[test]
fn a_target_weighs_as_much_as_it_is_given() {
    let (mut app, hero) = staged("a_target_weighs_as_much_as_it_is_given");
    let clip = local(&app, hero, "upper").rotation;
    let target = Vec3::new(1.0, 1.6, 0.4);
    animator(&mut app, hero).set_ik("arm", target);
    frames(&mut app, 3);
    let full = local(&app, hero, "upper").rotation;
    assert!(full.angle_between(clip) > 0.2);

    animator(&mut app, hero).set_ik_weight("arm", 0.5);
    frames(&mut app, 2);
    let half = local(&app, hero, "upper").rotation;
    assert!(half.angle_between(clip.slerp(full, 0.5)) < 1e-3);
    // the weight stays when only the place changes
    animator(&mut app, hero).set_ik("arm", target);
    assert_eq!(animator(&mut app, hero).ik("arm").unwrap().weight, 0.5);

    animator(&mut app, hero).set_ik_weight("arm", 0.0);
    frames(&mut app, 2);
    assert!(local(&app, hero, "upper").rotation.angle_between(clip) < 1e-4);
}

#[test]
fn a_cleared_target_gives_the_bones_back_to_the_clip() {
    let (mut app, hero) = staged("a_cleared_target_gives_the_bones_back_to_the_clip");
    let clip = (
        local(&app, hero, "upper").rotation,
        local(&app, hero, "lower").rotation,
    );
    animator(&mut app, hero).ik_fade = 0.3;
    animator(&mut app, hero).set_ik("arm", Vec3::new(1.0, 1.6, 0.4));
    app.update();
    // a third of the way in
    let part = local(&app, hero, "upper").rotation.angle_between(clip.0);
    frames(&mut app, 4);
    let full = local(&app, hero, "upper").rotation.angle_between(clip.0);
    assert!(part > 0.01 && part < full * 0.6, "{part} of {full}");

    animator(&mut app, hero).clear_ik("arm");
    app.update();
    let left = local(&app, hero, "upper").rotation.angle_between(clip.0);
    assert!(left > 0.01 && left < full, "{left} of {full}");
    frames(&mut app, 4);
    assert!(local(&app, hero, "upper").rotation.angle_between(clip.0) < 1e-4);
    assert!(local(&app, hero, "lower").rotation.angle_between(clip.1) < 1e-4);
    assert!(animator(&mut app, hero).ik("arm").is_none());
}

#[test]
fn targets_are_places_in_the_world() {
    let (mut app, hero) = staged("targets_are_places_in_the_world");
    let moved = Transform {
        translation: Vec3::new(5.0, -2.0, 3.0),
        rotation: Quat::from_euler(EulerRot::YXZ, 1.1, 0.3, -0.4),
        scale: Vec3::splat(2.0),
    };
    *app.world_mut().get_mut::<Transform>(hero).unwrap() = moved;
    app.update();
    let shoulder = place(&app, hero, "upper").translation();
    // the arm is four units long now
    let target = shoulder + Vec3::new(1.5, 2.0, -1.0);
    animator(&mut app, hero).set_ik("arm", target);
    frames(&mut app, 3);
    let hand = place(&app, hero, "hand").translation();
    assert!(hand.distance(target) < 1e-2, "{hand} for {target}");
}

#[test]
fn the_tip_faces_as_the_target_does_when_the_chain_says_so() {
    let (mut app, hero) = staged("the_tip_faces_as_the_target_does_when_the_chain_says_so");
    let facing = Quat::from_rotation_x(0.8);
    let target = IkTarget {
        rotation: Some(facing),
        ..IkTarget::at(Vec3::new(1.0, 1.6, 0.4))
    };
    // the chain does not turn its tip
    animator(&mut app, hero).set_ik_with("arm", target);
    frames(&mut app, 3);
    assert!(place(&app, hero, "hand").rotation().angle_between(facing) > 0.1);

    let turning = IkChainDef {
        rotate_tip: true,
        ..chain()
    };
    let clip = app.world().resource::<AssetServer>().load(WAVE);
    let animator = MgeAnimator::from_clips([("wave", clip)]).with_ik_chain(turning);
    app.world_mut().entity_mut(hero).insert(animator);
    self::animator(&mut app, hero).set_ik_with("arm", target);
    frames(&mut app, 4);
    assert!(place(&app, hero, "hand").rotation().angle_between(facing) < 1e-3);
    assert!(
        place(&app, hero, "hand")
            .translation()
            .distance(target.position)
            < 1e-3
    );
}

#[test]
fn chains_that_share_bones_do_not_break_them() {
    let (mut app, hero) = staged("chains_that_share_bones_do_not_break_them");
    let clip = app.world().resource::<AssetServer>().load(WAVE);
    let animator = MgeAnimator::from_clips([("wave", clip)])
        .with_ik_chain(chain())
        .with_ik_chain(IkChainDef::new("wrist", "hand", 1));
    app.world_mut().entity_mut(hero).insert(animator);
    self::animator(&mut app, hero)
        .set_ik("arm", Vec3::new(1.0, 1.6, 0.4))
        .set_ik("wrist", Vec3::new(-3.0, 0.0, 1.0))
        // names nobody knows are told about and left alone
        .set_ik("leg", Vec3::ZERO)
        .look_at("nose", Vec3::ZERO)
        // a place that is none
        .set_ik("arm", Vec3::NAN);
    frames(&mut app, 4);
    for name in ["upper", "lower", "hand"] {
        let bone = local(&app, hero, name);
        assert!(bone.is_finite(), "{name} {bone:?}");
        assert!(bone.rotation.is_normalized(), "{name}");
    }
    // the target waits for a chain of that name to come
    assert!(self::animator(&mut app, hero).ik("leg").is_some());
}

#[test]
fn a_goal_pulls_its_chain_to_where_it_is() {
    let (mut app, hero) = staged("a_goal_pulls_its_chain_to_where_it_is");
    let clip = local(&app, hero, "upper").rotation;
    let at = Vec3::new(1.0, 1.6, 0.4);
    let goal = app
        .world_mut()
        .spawn((Transform::from_translation(at), IkGoal::new(hero, "arm")))
        .id();
    frames(&mut app, 4);
    assert!(place(&app, hero, "hand").translation().distance(at) < 1e-3);

    let next = Vec3::new(-0.5, 2.0, 1.0);
    app.world_mut()
        .get_mut::<Transform>(goal)
        .unwrap()
        .translation = next;
    // the hand is there in the frame the goal moved
    frames(&mut app, 1);
    assert!(place(&app, hero, "hand").translation().distance(next) < 1e-3);

    app.world_mut().despawn(goal);
    frames(&mut app, 4);
    assert!(local(&app, hero, "upper").rotation.angle_between(clip) < 1e-4);
}

#[test]
fn a_bone_looks_at_a_place() {
    let (mut app, hero) = staged("a_bone_looks_at_a_place");
    let before = local(&app, hero, "hand").rotation;
    let facing = |app: &App| {
        let hand = place(app, hero, "hand");
        (hand.translation(), hand.rotation() * Vec3::Z)
    };
    let (_, ahead) = facing(&app);
    let target = Vec3::new(2.0, 3.5, 4.0);

    animator(&mut app, hero).look_at_within("hand", target, 4.0);
    frames(&mut app, 3);
    let (hand, looks) = facing(&app);
    assert!(looks.angle_between(target - hand) < 1e-3);
    // nothing else turned
    assert!(
        local(&app, hero, "upper")
            .rotation
            .angle_between(Quat::from_rotation_z(WAVED))
            < 1e-4
    );

    // no further than it may
    animator(&mut app, hero).look_at_within("hand", target, 0.2);
    frames(&mut app, 3);
    let (_, looks) = facing(&app);
    assert!((looks.angle_between(ahead) - 0.2).abs() < 1e-3);

    animator(&mut app, hero).clear_look_at("hand");
    frames(&mut app, 3);
    assert!(local(&app, hero, "hand").rotation.angle_between(before) < 1e-4);
}

#[test]
fn the_rig_next_to_a_model_brings_its_chains() {
    let root = write_world("the_rig_next_to_a_model_brings_its_chains", true);
    let mut rig = RigDef::new(AssetRef::new(MODEL), 0);
    rig.ik_chains.push(IkChainDef {
        weight: 0.5,
        ..chain()
    });
    write(
        &root,
        RigDef::path_for(&AssetRef::new(MODEL)).as_str(),
        rig.to_ron().unwrap(),
    );
    let mut app = app(root);
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    settle(&mut app, hero);
    assert_eq!(
        app.world().get::<MgeRig>(hero).unwrap().0.ik_chains.len(),
        1
    );

    let clip = local(&app, hero, "upper").rotation;
    let target = Vec3::new(1.0, 1.6, 0.4);
    animator(&mut app, hero).set_ik("arm", target);
    frames(&mut app, 3);
    // the chain of the rig takes half of a target
    let half = local(&app, hero, "upper").rotation;
    assert!(half.angle_between(clip) > 0.05);
    assert!(place(&app, hero, "hand").translation().distance(target) > 0.05);

    // one the animator is given in code goes first
    let own = app.world().get::<MgeAnimator>(hero).unwrap().clone();
    app.world_mut()
        .entity_mut(hero)
        .insert(own.with_ik_chain(chain()));
    animator(&mut app, hero).set_ik("arm", target);
    frames(&mut app, 4);
    assert!(place(&app, hero, "hand").translation().distance(target) < 1e-3);
}

#[test]
fn a_model_without_a_rig_spawns_all_the_same() {
    let mut app = app(write_world(
        "a_model_without_a_rig_spawns_all_the_same",
        true,
    ));
    run_until(&mut app, |app| hero(app).is_some());
    let hero = hero(&mut app).unwrap();
    settle(&mut app, hero);
    assert!(app.world().get::<MgeRig>(hero).is_none());
}
