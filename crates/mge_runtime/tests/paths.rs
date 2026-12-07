use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;

const TICK: f32 = 1.0 / 64.0;

type Seen = Arc<Mutex<Vec<usize>>>;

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
    app.finish();
    app.cleanup();
    app
}

/// A straight path of 4 m along x and 3 m along z.
fn corner(app: &mut App, at: Transform) -> Entity {
    let def = PathDef {
        points: vec![
            Vec3::ZERO,
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 3.0),
        ],
        curve: PathCurve::Straight,
        ..default()
    };
    app.world_mut().spawn((Path::new(def), at)).id()
}

fn follower(app: &mut App, path: Entity, end: PathEnd) -> Entity {
    let def = PathFollowerDef {
        speed: 2.0,
        end,
        ..default()
    };
    app.world_mut().spawn(PathFollower::new(path, def)).id()
}

/// The points passed, and 99 for every end reported.
fn watch(app: &mut App) -> Seen {
    let seen = Seen::default();
    let (points, ends) = (seen.clone(), seen.clone());
    app.add_observer(move |event: On<PathPointPassed>| points.lock().unwrap().push(event.point));
    app.add_observer(move |_: On<PathEnded>| ends.lock().unwrap().push(99));
    seen
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world()
        .get::<GlobalTransform>(entity)
        .unwrap()
        .translation()
}

fn near(found: Vec3, wanted: Vec3) {
    assert!(found.distance(wanted) < 0.05, "{found} is not {wanted}");
}

#[test]
fn a_follower_reaches_the_end_and_reports() {
    let mut app = app();
    let seen = watch(&mut app);
    let path = corner(&mut app, Transform::IDENTITY);
    let entity = follower(&mut app, path, PathEnd::Stop);
    run(&mut app, 1.0);
    near(place(&app, entity), Vec3::new(2.0, 0.0, 0.0));
    run(&mut app, 4.0);
    near(place(&app, entity), Vec3::new(4.0, 0.0, 3.0));
    assert_eq!(*seen.lock().unwrap(), vec![1, 2, 99]);
    assert!(!app.world().get::<PathFollower>(entity).unwrap().playing);
    // it looks the way the path went last
    let ahead = app.world().get::<Transform>(entity).unwrap().forward();
    near(*ahead, Vec3::Z);
}

#[test]
fn ping_pong_turns_around() {
    let mut app = app();
    let seen = watch(&mut app);
    let path = corner(&mut app, Transform::IDENTITY);
    let entity = follower(&mut app, path, PathEnd::PingPong);
    // 7 m there and 3 m back
    run(&mut app, 5.0);
    near(place(&app, entity), Vec3::new(4.0, 0.0, 0.0));
    assert!(app.world().get::<PathFollower>(entity).unwrap().speed < 0.0);
    run(&mut app, 3.0);
    // and on again from the start
    near(place(&app, entity), Vec3::new(2.0, 0.0, 0.0));
    assert!(!seen.lock().unwrap().contains(&99));
}

#[test]
fn looping_never_ends() {
    let mut app = app();
    let seen = watch(&mut app);
    let path = corner(&mut app, Transform::IDENTITY);
    let entity = follower(&mut app, path, PathEnd::Loop);
    run(&mut app, 3.5 * 3.0 + 1.0);
    near(place(&app, entity), Vec3::new(2.0, 0.0, 0.0));
    assert!(app.world().get::<PathFollower>(entity).unwrap().playing);
    assert!(!seen.lock().unwrap().contains(&99));
}

#[test]
fn a_follower_can_leave_at_the_end() {
    let mut app = app();
    let seen = watch(&mut app);
    let path = corner(&mut app, Transform::IDENTITY);
    let entity = follower(&mut app, path, PathEnd::Despawn);
    run(&mut app, 4.0);
    assert!(app.world().get_entity(entity).is_err());
    assert_eq!(seen.lock().unwrap().last(), Some(&99));
}

#[test]
fn points_are_reported_in_order() {
    let mut app = app();
    let seen = watch(&mut app);
    let def = PathDef {
        points: vec![
            Vec3::ZERO,
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 2.0),
        ],
        closed: true,
        ..default()
    };
    let path = app.world_mut().spawn(Path::new(def)).id();
    let length = app.world().get::<Path>(path).unwrap().length();
    follower(&mut app, path, PathEnd::Stop);
    // once around and a little more
    run(&mut app, length / 2.0 + 0.2);
    assert_eq!(*seen.lock().unwrap(), vec![1, 2, 3, 0]);
}

#[test]
fn a_moved_path_moves_its_follower() {
    let mut app = app();
    let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let at = Transform::from_xyz(10.0, 1.0, 0.0).with_rotation(turn);
    let path = corner(&mut app, at);
    // the follower hangs under something that is moved and turned itself
    let parent = Transform::from_xyz(-3.0, 2.0, 5.0).with_rotation(Quat::from_rotation_y(1.0));
    let parent = app.world_mut().spawn(parent).id();
    let entity = follower(&mut app, path, PathEnd::Stop);
    app.world_mut().entity_mut(entity).insert(ChildOf(parent));
    run(&mut app, 1.0);
    // 2 m along the path's x, which looks down -z in the world
    near(place(&app, entity), Vec3::new(10.0, 1.0, -2.0));
    let ahead = app
        .world()
        .get::<GlobalTransform>(entity)
        .unwrap()
        .forward();
    near(*ahead, Vec3::NEG_Z);

    app.world_mut()
        .get_mut::<Transform>(path)
        .unwrap()
        .translation
        .y = 4.0;
    run(&mut app, TICK * 2.0);
    assert!((place(&app, entity).y - 4.0).abs() < 0.01);
}

#[test]
fn a_scaled_path_is_walked_in_world_metres() {
    let mut app = app();
    let path = corner(&mut app, Transform::from_scale(Vec3::splat(3.0)));
    let entity = follower(&mut app, path, PathEnd::Stop);
    run(&mut app, 2.0);
    near(place(&app, entity), Vec3::new(4.0, 0.0, 0.0));
}

#[test]
fn followers_stand_at_their_start_while_paths_rest() {
    let mut app = app();
    let path = corner(&mut app, Transform::IDENTITY);
    let entity = follower(&mut app, path, PathEnd::Stop);
    app.world_mut()
        .get_mut::<PathFollower>(entity)
        .unwrap()
        .start = 0.5;
    run(&mut app, 1.0);
    near(place(&app, entity), Vec3::new(4.0, 0.0, 1.5));
    app.insert_resource(PathsRunning(false));
    run(&mut app, 1.0);
    near(place(&app, entity), Vec3::new(3.5, 0.0, 0.0));
    app.world_mut()
        .get_mut::<PathFollower>(entity)
        .unwrap()
        .offset = Vec3::new(0.0, 1.0, 0.0);
    run(&mut app, TICK * 2.0);
    near(place(&app, entity), Vec3::new(3.5, 1.0, 0.0));
}
