use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::format::*;
use mge_runtime::prelude::*;

/// One fixed step.
const TICK: f32 = 1.0 / 64.0;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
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
    )));
    #[cfg(feature = "avian3d")]
    app.add_plugins(avian3d::prelude::PhysicsPlugins::default());
    app.finish();
    app.cleanup();
    app
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

/// Looks along -z from the origin, as everything does that was not turned.
fn watcher(app: &mut App, def: PerceptionDef) -> Entity {
    app.world_mut()
        .spawn((Perception::new(def), Transform::default()))
        .id()
}

fn tagged(app: &mut App, tag: &str, at: Vec3) -> Entity {
    (app.world_mut())
        .spawn((Tags(vec![tag.to_owned()]), Transform::from_translation(at)))
        .id()
}

fn move_to(app: &mut App, entity: Entity, at: Vec3) {
    app.world_mut()
        .get_mut::<Transform>(entity)
        .unwrap()
        .translation = at;
}

fn sees(app: &App, watcher: Entity, target: Entity) -> bool {
    app.world().get::<Perception>(watcher).unwrap().sees(target)
}

type Seen = Arc<Mutex<Vec<(Entity, Entity)>>>;

/// Who spotted whom, and who lost whom.
fn watch(app: &mut App) -> (Seen, Seen) {
    let spotted = Seen::default();
    let lost = Seen::default();
    let list = spotted.clone();
    (app.world_mut()).add_observer(move |event: On<Spotted>| {
        list.lock().unwrap().push((event.entity, event.target));
    });
    let list = lost.clone();
    (app.world_mut()).add_observer(move |event: On<Lost>| {
        list.lock().unwrap().push((event.entity, event.target));
    });
    (spotted, lost)
}

#[test]
fn it_sees_what_is_in_front_of_it_and_has_its_tag() {
    let mut app = app();
    let (spotted, lost) = watch(&mut app);
    let guard = watcher(
        &mut app,
        PerceptionDef {
            memory: 1.0,
            ..default()
        },
    );
    let ahead = tagged(&mut app, "player", Vec3::new(0.0, 0.0, -8.0));
    let behind = tagged(&mut app, "player", Vec3::new(0.0, 0.0, 8.0));
    let other = tagged(&mut app, "crate", Vec3::new(1.0, 0.0, -5.0));
    let far = tagged(&mut app, "player", Vec3::new(0.0, 0.0, -40.0));
    run(&mut app, 0.5);
    assert!(sees(&app, guard, ahead));
    for unseen in [behind, other, far] {
        assert!(!sees(&app, guard, unseen));
    }
    assert_eq!(*spotted.lock().unwrap(), [(guard, ahead)]);

    // behind its back it is not seen any more, but known for a while
    move_to(&mut app, ahead, Vec3::new(2.0, 0.0, 6.0));
    run(&mut app, 0.5);
    assert!(!sees(&app, guard, ahead));
    let known = app
        .world()
        .get::<Perception>(guard)
        .unwrap()
        .known()
        .to_vec();
    assert_eq!(known.len(), 1);
    // where it was seen last, not where it is
    assert!(
        known[0].point.distance(Vec3::new(0.0, 0.0, -8.0)) < 0.01,
        "{known:?}"
    );
    assert!(lost.lock().unwrap().is_empty());
    run(&mut app, 1.0);
    assert!(
        app.world()
            .get::<Perception>(guard)
            .unwrap()
            .known()
            .is_empty()
    );
    assert_eq!(*lost.lock().unwrap(), [(guard, ahead)]);

    // it turns around and sees the two behind it
    app.world_mut()
        .get_mut::<Transform>(guard)
        .unwrap()
        .rotation = Quat::from_rotation_y(std::f32::consts::PI);
    run(&mut app, 0.5);
    assert!(sees(&app, guard, ahead) && sees(&app, guard, behind));
    assert_eq!(spotted.lock().unwrap().len(), 3);

    // one that is gone is forgotten at once
    app.world_mut().despawn(behind);
    run(&mut app, 0.1);
    assert!(lost.lock().unwrap().contains(&(guard, behind)));
}

#[test]
fn what_is_close_is_noticed_without_looking() {
    let mut app = app();
    let guard = watcher(&mut app, default());
    let sneak = tagged(&mut app, "player", Vec3::new(0.0, 0.0, 1.2));
    run(&mut app, 0.5);
    assert!(sees(&app, guard, sneak));
    move_to(&mut app, sneak, Vec3::new(0.0, 0.0, 3.0));
    run(&mut app, 0.5);
    assert!(!sees(&app, guard, sneak));
}

#[cfg(feature = "avian3d")]
#[test]
fn a_wall_hides_what_is_behind_it() {
    use avian3d::prelude::*;

    let mut app = app();
    let guard = watcher(&mut app, default());
    let player = tagged(&mut app, "player", Vec3::new(0.0, 0.0, -8.0));
    let wall = (app.world_mut())
        .spawn((
            RigidBody::Static,
            Collider::cuboid(6.0, 6.0, 0.4),
            Transform::from_xyz(0.0, 1.0, -4.0),
        ))
        .id();
    run(&mut app, 0.5);
    assert!(!sees(&app, guard, player));
    // a body of its own does not stand in its way, the one it looks at neither
    app.world_mut()
        .entity_mut(guard)
        .insert((RigidBody::Kinematic, Collider::capsule(0.4, 1.0)));
    (app.world_mut().entity_mut(player))
        .insert((RigidBody::Kinematic, Collider::capsule(0.4, 1.0)));
    app.world_mut().despawn(wall);
    run(&mut app, 0.5);
    assert!(sees(&app, guard, player));
}

type Sounds = Arc<Mutex<Vec<(Entity, Vec3)>>>;

fn listen(app: &mut App) -> Sounds {
    let heard = Sounds::default();
    let list = heard.clone();
    (app.world_mut()).add_observer(move |event: On<Heard>| {
        list.lock().unwrap().push((event.entity, event.point));
    });
    heard
}

#[test]
fn a_noise_is_heard_as_far_as_it_carries() {
    let mut app = app();
    let heard = listen(&mut app);
    let guard = watcher(&mut app, default());
    let keen = watcher(
        &mut app,
        PerceptionDef {
            hearing: 2.0,
            ..default()
        },
    );
    let deaf = watcher(
        &mut app,
        PerceptionDef {
            hearing: 0.0,
            ..default()
        },
    );
    let _ = deaf;
    run(&mut app, 0.1);
    let point = Vec3::new(30.0, 0.0, 0.0);
    let noise = |loudness: f32, source: Option<Entity>| Noise {
        point,
        loudness,
        source,
    };
    app.world_mut().write_message(noise(20.0, None));
    run(&mut app, 0.1);
    assert_eq!(*heard.lock().unwrap(), [(keen, point)]);
    heard.lock().unwrap().clear();
    app.world_mut().write_message(noise(35.0, None));
    run(&mut app, 0.1);
    let mut both = heard.lock().unwrap().clone();
    both.sort_by_key(|(entity, _)| *entity);
    let mut wanted = vec![(guard, point), (keen, point)];
    wanted.sort_by_key(|(entity, _)| *entity);
    assert_eq!(both, wanted);
    heard.lock().unwrap().clear();

    // nobody hears itself, nor what it carries
    let gun = app
        .world_mut()
        .spawn((Transform::default(), ChildOf(keen)))
        .id();
    app.world_mut().write_message(noise(100.0, Some(gun)));
    app.world_mut().write_message(noise(100.0, Some(guard)));
    run(&mut app, 0.1);
    let heard = heard.lock().unwrap().clone();
    assert_eq!(heard.len(), 2, "{heard:?}");
    assert_eq!(
        heard.iter().filter(|(entity, _)| *entity == keen).count(),
        1
    );
    assert_eq!(
        heard.iter().filter(|(entity, _)| *entity == guard).count(),
        1
    );
}

#[test]
fn its_behavior_tree_gets_who_it_sees_and_where() {
    let mut app = app();
    let mut tree = BehaviorDef::default();
    tree.keys.push(KeyDef {
        name: "enemy".to_owned(),
        kind: KeyKind::Entity,
    });
    tree.keys.push(KeyDef {
        name: "spot".to_owned(),
        kind: KeyKind::Point(None),
    });
    tree.add(BehaviorNodeDef::new(BehaviorKind::Wait {
        seconds: 100.0,
        spread: 0.0,
    }));
    let def = PerceptionDef {
        memory: 1.0,
        target_key: "enemy".to_owned(),
        place_key: "spot".to_owned(),
        ..default()
    };
    let guard = (app.world_mut())
        .spawn((
            Perception::new(def),
            MgeBehavior::from_def(tree),
            Transform::default(),
        ))
        .id();
    let mind = |app: &App| app.world().get::<MgeBehavior>(guard).unwrap().clone();
    run(&mut app, 0.5);
    assert_eq!(mind(&app).entity("enemy"), None);
    assert_eq!(mind(&app).point("spot"), None);

    // it goes to look where it heard something
    let bang = Vec3::new(5.0, 0.0, 9.0);
    app.world_mut().write_message(Noise {
        point: bang,
        loudness: 30.0,
        source: None,
    });
    run(&mut app, 0.1);
    assert_eq!(mind(&app).point("spot"), Some(bang));
    assert_eq!(mind(&app).entity("enemy"), None);

    let far = tagged(&mut app, "player", Vec3::new(0.0, 0.0, -12.0));
    run(&mut app, 0.5);
    assert_eq!(mind(&app).entity("enemy"), Some(far));
    assert_eq!(mind(&app).point("spot"), Some(Vec3::new(0.0, 0.0, -12.0)));
    // the nearer one counts
    let near = tagged(&mut app, "player", Vec3::new(1.0, 0.0, -4.0));
    run(&mut app, 0.5);
    assert_eq!(mind(&app).entity("enemy"), Some(near));

    // out of sight it is still after it, then it only knows where it was
    move_to(&mut app, near, Vec3::new(0.0, 0.0, 30.0));
    move_to(&mut app, far, Vec3::new(0.0, 0.0, 30.0));
    run(&mut app, 0.5);
    assert!(mind(&app).entity("enemy").is_some());
    run(&mut app, 1.0);
    assert_eq!(mind(&app).entity("enemy"), None);
    let spot = mind(&app).point("spot").unwrap();
    assert!(spot.z < 0.0, "{spot}");
}

#[cfg(feature = "avian3d")]
#[test]
fn a_shot_is_heard() {
    let mut app = app();
    let heard = listen(&mut app);
    let guard = watcher(&mut app, default());
    let gun = app.world_mut().spawn(Transform::default()).id();
    run(&mut app, 0.1);
    let origin = Vec3::new(0.0, 1.0, 20.0);
    let shot = ShotFired {
        entity: gun,
        origin,
        end: origin + Vec3::X,
        hit: None,
        projectile: None,
    };
    app.world_mut().trigger(shot);
    run(&mut app, 0.1);
    assert_eq!(*heard.lock().unwrap(), [(guard, origin)]);
    heard.lock().unwrap().clear();

    app.world_mut().insert_resource(ShotLoudness(0.0));
    app.world_mut().trigger(shot);
    run(&mut app, 0.1);
    assert!(heard.lock().unwrap().is_empty());
}
