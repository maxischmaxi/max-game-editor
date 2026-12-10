#![cfg(feature = "avian3d")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;

/// One fixed step.
const TICK: f32 = 1.0 / 64.0;
/// How far above the ground a standing body may hover.
const SKIN: f32 = 0.05;

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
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
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        TICK,
    )));
    app.finish();
    app.cleanup();
    app
}

/// A box with its top in the middle at `top`.
fn block(app: &mut App, top: Vec3, size: Vec3, rotation: Quat) -> Entity {
    let centre = top + rotation * Vec3::new(0.0, -size.y * 0.5, 0.0);
    app.world_mut()
        .spawn((
            RigidBody::Static,
            Collider::cuboid(size.x, size.y, size.z),
            Transform::from_translation(centre).with_rotation(rotation),
        ))
        .id()
}

fn floor(app: &mut App) -> Entity {
    block(app, Vec3::ZERO, Vec3::new(80.0, 1.0, 80.0), Quat::IDENTITY)
}

fn character_with(app: &mut App, at: Vec3, def: CharacterControllerDef) -> Entity {
    let body = (
        CharacterController::new(def),
        Transform::from_translation(at),
    );
    app.world_mut().spawn(body).id()
}

fn character(app: &mut App, at: Vec3) -> Entity {
    character_with(app, at, CharacterControllerDef::default())
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn state(app: &App, entity: Entity) -> CharacterState {
    *app.world().get::<CharacterState>(entity).unwrap()
}

fn walk(app: &mut App, entity: Entity, direction: Vec3) {
    app.world_mut()
        .get_mut::<MoveIntent>(entity)
        .unwrap()
        .direction = direction;
}

/// A character standing on a floor.
fn standing() -> (App, Entity) {
    let mut app = app();
    floor(&mut app);
    let hero = character(&mut app, Vec3::new(0.0, 0.2, 0.0));
    run(&mut app, 0.5);
    assert!(state(&app, hero).grounded, "it never came to stand");
    (app, hero)
}

#[test]
fn the_character_stands_on_a_floor() {
    let (mut app, hero) = standing();
    let before = place(&app, hero);
    assert!(before.y.abs() < SKIN, "it stands at {before}");
    run(&mut app, 2.0);
    let after = place(&app, hero);
    assert!(
        after.distance(before) < 1e-3,
        "it drifted from {before} to {after}"
    );
    let state = state(&app, hero);
    assert!(state.grounded);
    assert!(state.velocity.length() < 1e-3);
    assert_eq!(state.air_time, 0.0);
}

#[test]
fn it_walks_up_a_gentle_slope_at_full_speed() {
    let mut app = app();
    let tilt = Quat::from_rotation_z(20f32.to_radians());
    block(&mut app, Vec3::ZERO, Vec3::new(80.0, 1.0, 20.0), tilt);
    let hero = character(&mut app, Vec3::new(0.0, 0.2, 0.0));
    run(&mut app, 0.5);
    // it does not slide down while it stands
    let rest = place(&app, hero);
    assert!(rest.x.abs() < 1e-2, "it slid to {rest}");
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 1.0);
    let state = state(&app, hero);
    assert!(state.grounded);
    assert!(
        (state.velocity.length() - 5.0).abs() < 0.25,
        "it walks at {}",
        state.velocity
    );
    assert!(place(&app, hero).y > rest.y + 1.0);
}

#[test]
fn it_does_not_climb_a_steep_slope() {
    let mut app = app();
    floor(&mut app);
    let tilt = Quat::from_rotation_z(60f32.to_radians());
    block(
        &mut app,
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(20.0, 1.0, 20.0),
        tilt,
    );
    let hero = character(&mut app, Vec3::new(0.0, 0.2, 0.0));
    run(&mut app, 0.5);
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 3.0);
    let at = place(&app, hero);
    assert!(at.y < 0.3, "it climbed to {at}");
    assert!(at.x < 2.5, "it got to {at}");
}

/// A ledge of this height ahead of a walking character.
fn ledge(height: f32) -> (App, Entity) {
    let (mut app, hero) = standing();
    block(
        &mut app,
        Vec3::new(4.0, height, 0.0),
        Vec3::new(6.0, height, 6.0),
        Quat::IDENTITY,
    );
    walk(&mut app, hero, Vec3::X);
    // long enough to get onto it, too short to walk off its far end
    run(&mut app, 0.8);
    (app, hero)
}

#[test]
fn it_steps_onto_a_low_ledge() {
    let (app, hero) = ledge(0.25);
    let at = place(&app, hero);
    assert!(at.x > 2.0, "it stopped at {at}");
    assert!((at.y - 0.25).abs() < SKIN, "it stands at {at}");
    assert!(state(&app, hero).grounded);
}

#[test]
fn it_stops_at_a_high_ledge() {
    let (app, hero) = ledge(0.6);
    let at = place(&app, hero);
    assert!(at.x < 1.0, "it got to {at}");
    assert!(at.y.abs() < SKIN, "it stands at {at}");
}

#[test]
fn it_does_not_hop_walking_down_stairs() {
    let mut app = app();
    // a landing and ten steps down from it
    block(
        &mut app,
        Vec3::new(-5.0, 0.0, 0.0),
        Vec3::new(10.0, 1.0, 4.0),
        Quat::IDENTITY,
    );
    for step in 0..10 {
        let top = Vec3::new(0.2 + step as f32 * 0.4, -0.2 * (step + 1) as f32, 0.0);
        block(&mut app, top, Vec3::new(0.4, 1.0, 4.0), Quat::IDENTITY);
    }
    block(
        &mut app,
        Vec3::new(9.0, -2.0, 0.0),
        Vec3::new(10.0, 1.0, 4.0),
        Quat::IDENTITY,
    );
    let hero = character(&mut app, Vec3::new(-1.0, 0.2, 0.0));
    run(&mut app, 0.5);
    let landed = Arc::new(Mutex::new(0));
    let count = landed.clone();
    app.world_mut()
        .add_observer(move |_: On<Landed>| *count.lock().unwrap() += 1);
    walk(&mut app, hero, Vec3::X);
    for _ in 0..(1.5 / TICK) as usize {
        app.update();
        assert!(
            state(&app, hero).grounded,
            "it left the ground at {}",
            place(&app, hero)
        );
    }
    let at = place(&app, hero);
    assert!((at.y + 2.0).abs() < SKIN, "it ended at {at}");
    assert_eq!(*landed.lock().unwrap(), 0);
}

#[test]
fn it_rides_a_moving_platform() {
    let mut app = app();
    let platform = app
        .world_mut()
        .spawn((
            RigidBody::Kinematic,
            Collider::cuboid(6.0, 1.0, 6.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ))
        .id();
    let hero = character(&mut app, Vec3::new(1.0, 0.2, 0.0));
    run(&mut app, 0.5);
    let velocity = Vec3::new(2.0, 0.5, 0.0);
    app.world_mut()
        .entity_mut(platform)
        .insert(LinearVelocity(velocity));
    run(&mut app, 2.0);
    let ground = app.world().get::<Position>(platform).unwrap().0;
    assert!(ground.x > 3.5, "the platform is at {ground}");
    let at = place(&app, hero);
    assert!(
        (at.x - ground.x - 1.0).abs() < 0.1,
        "it is at {at}, the platform at {ground}"
    );
    assert!(
        (at.y - ground.y - 0.5).abs() < SKIN + 0.02,
        "it is at {at}, the platform at {ground}"
    );
    let state = state(&app, hero);
    assert!(state.grounded);
    assert_eq!(state.ground_entity, Some(platform));
    assert!(
        state.velocity.distance(velocity) < 0.2,
        "it moves at {}",
        state.velocity
    );
}

#[test]
fn walls_do_not_stop_sliding() {
    let (mut app, hero) = standing();
    // a wall across the way, walked into at a slant
    block(
        &mut app,
        Vec3::new(2.5, 3.0, 0.0),
        Vec3::new(1.0, 3.0, 60.0),
        Quat::IDENTITY,
    );
    walk(&mut app, hero, Vec3::new(1.0, 0.0, 1.0).normalize());
    run(&mut app, 2.0);
    let at = place(&app, hero);
    assert!(at.x < 2.0, "it went through to {at}");
    assert!(at.z > 5.0, "it got stuck at {at}");
    assert!(state(&app, hero).grounded);
}

#[test]
fn teleport_clears_velocity() {
    let (mut app, hero) = standing();
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 0.5);
    assert!(state(&app, hero).velocity.x > 4.0);
    walk(&mut app, hero, Vec3::ZERO);
    let target = Vec3::new(10.0, 5.0, 10.0);
    CharacterController::teleport(&mut app.world_mut().commands(), hero, target);
    app.world_mut().flush();
    assert_eq!(place(&app, hero), target);
    let now = state(&app, hero);
    assert_eq!(now.velocity, Vec3::ZERO);
    assert!(!now.grounded);
    // it falls from where it was put, without what it had
    run(&mut app, 0.2);
    let at = place(&app, hero);
    assert!(
        (at.x - 10.0).abs() < 1e-3 && (at.z - 10.0).abs() < 1e-3,
        "it is at {at}"
    );
    assert!(at.y < 5.0 && at.y > 4.0, "it is at {at}");
}

#[test]
fn a_jump_reaches_its_height() {
    let (mut app, hero) = standing();
    let seen = Arc::new(Mutex::new((0, 0.0_f32)));
    let (jumps, lands) = (seen.clone(), seen.clone());
    app.world_mut()
        .add_observer(move |_: On<Jumped>| jumps.lock().unwrap().0 += 1);
    app.world_mut()
        .add_observer(move |landed: On<Landed>| lands.lock().unwrap().1 = landed.speed);
    let rest = place(&app, hero).y;
    app.world_mut().get_mut::<MoveIntent>(hero).unwrap().jump = true;
    let mut top = rest;
    for _ in 0..(1.5 / TICK) as usize {
        app.update();
        top = top.max(place(&app, hero).y);
    }
    assert!(
        (top - rest - 1.2).abs() < 0.06,
        "it jumped {} high",
        top - rest
    );
    assert!(state(&app, hero).grounded);
    assert!(!app.world().get::<MoveIntent>(hero).unwrap().jump);
    let (jumps, speed) = *seen.lock().unwrap();
    assert_eq!(jumps, 1);
    assert!(speed > 3.0, "it landed at {speed}");
}

#[test]
fn a_fling_throws_it() {
    let (mut app, hero) = standing();
    app.world_mut()
        .entity_mut(hero)
        .insert(Fling(Vec3::new(4.0, 6.0, 0.0)));
    run(&mut app, 0.2);
    assert!(app.world().get::<Fling>(hero).is_none());
    let at = place(&app, hero);
    assert!(at.y > 0.5 && at.x > 0.3, "it is at {at}");
    assert!(!state(&app, hero).grounded);
}

#[test]
fn it_pushes_what_it_walks_into() {
    let (mut app, hero) = standing();
    app.world_mut()
        .get_mut::<CharacterController>(hero)
        .unwrap()
        .def
        .push_force = 40.0;
    let crate_ = app
        .world_mut()
        .spawn((
            RigidBody::Dynamic,
            Collider::cuboid(0.6, 0.6, 0.6),
            Transform::from_xyz(1.5, 0.31, 0.0),
        ))
        .id();
    run(&mut app, 0.3);
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 1.5);
    let at = place(&app, crate_);
    assert!(at.x > 2.0, "the crate is at {at}");
}

#[test]
fn a_follow_camera_stays_behind_its_target() {
    let (mut app, hero) = standing();
    let def = FollowCameraDef {
        collide: false,
        ..default()
    };
    let camera = app
        .world_mut()
        .spawn(FollowCamera::new(def).with_target(hero))
        .id();
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 2.0);
    let (eye, body) = (
        *app.world().get::<Transform>(camera).unwrap(),
        place(&app, hero),
    );
    let pivot = body + Vec3::Y * def.height;
    // it trails a walking target a little and looks at it
    assert!(eye.translation.distance(pivot) < def.distance + 1.0);
    assert!(eye.translation.distance(pivot) > def.distance - 0.01);
    let aim = (pivot - eye.translation).normalize();
    assert!(eye.forward().dot(aim) > 0.99);
    // a wall behind the target brings it closer
    app.world_mut()
        .get_mut::<FollowCamera>(camera)
        .unwrap()
        .def
        .collide = true;
    let wall = Vec3::new(body.x, 3.0, 2.0);
    block(&mut app, wall, Vec3::new(40.0, 3.0, 1.0), Quat::IDENTITY);
    walk(&mut app, hero, Vec3::ZERO);
    run(&mut app, 1.0);
    let eye = app.world().get::<Transform>(camera).unwrap().translation;
    assert!(eye.z < 1.5, "the camera is at {eye}");
}

#[test]
fn a_first_person_camera_sits_in_the_eyes() {
    let (mut app, hero) = standing();
    let def = FollowCameraDef {
        mode: FollowMode::FirstPerson,
        pitch: 0.0,
        yaw: 0.0,
        ..default()
    };
    let camera = app
        .world_mut()
        .spawn(FollowCamera::new(def).with_target(hero))
        .id();
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 1.0);
    // no lag and no distance, also while it walks
    let eye = *app.world().get::<Transform>(camera).unwrap();
    let eyes = place(&app, hero) + Vec3::Y * def.height;
    assert!(eye.translation.distance(eyes) < 0.05, "{eye:?} {eyes}");
    assert!(eye.forward().dot(Vec3::NEG_Z) > 0.999);
    // it looks where the player turns it
    let turn = CameraInput {
        rotate: Vec2::new(-std::f32::consts::FRAC_PI_2, 0.0),
        zoom: 3.0,
    };
    *app.world_mut().get_mut::<CameraInput>(camera).unwrap() = turn;
    run(&mut app, 0.1);
    let eye = *app.world().get::<Transform>(camera).unwrap();
    assert!(
        eye.forward().dot(Vec3::NEG_X) > 0.999,
        "{:?}",
        eye.forward()
    );
    let eyes = place(&app, hero) + Vec3::Y * def.height;
    assert!(eye.translation.distance(eyes) < 0.05, "{eye:?} {eyes}");
}

#[test]
fn a_shoulder_camera_sits_to_the_side_and_gives_way_to_walls() {
    let (mut app, hero) = standing();
    let def = FollowCameraDef {
        mode: FollowMode::Shoulder,
        distance: 2.0,
        pitch: 0.0,
        yaw: 0.0,
        side: 0.6,
        smoothing: 0.0,
        ..default()
    };
    let camera = app
        .world_mut()
        .spawn(FollowCamera::new(def).with_target(hero))
        .id();
    run(&mut app, 0.2);
    let pivot = place(&app, hero) + Vec3::Y * def.height;
    let eye = *app.world().get::<Transform>(camera).unwrap();
    let from = eye.translation - pivot;
    assert!(from.abs_diff_eq(Vec3::new(0.6, 0.0, 2.0), 0.02), "{from}");
    // it looks ahead past the target, not at it
    assert!(eye.forward().dot(Vec3::NEG_Z) > 0.999);

    // a wall right of the target pushes it back towards the middle
    let wall = Vec3::new(pivot.x + 0.4 + 0.5, 3.0, 0.0);
    block(&mut app, wall, Vec3::new(1.0, 3.0, 40.0), Quat::IDENTITY);
    run(&mut app, 0.2);
    let eye = app.world().get::<Transform>(camera).unwrap().translation;
    let side = eye.x - pivot.x;
    assert!(
        side < 0.25 && side > -0.01,
        "the camera is {side} to the side"
    );

    // the left shoulder is free
    app.world_mut()
        .get_mut::<FollowCamera>(camera)
        .unwrap()
        .def
        .side = -0.6;
    run(&mut app, 0.2);
    let eye = app.world().get::<Transform>(camera).unwrap().translation;
    assert!(
        (eye.x - pivot.x + 0.6).abs() < 0.02,
        "the camera is at {eye}"
    );
}

#[test]
fn a_sensor_notices_it() {
    let (mut app, hero) = standing();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let zone = (app.world_mut())
        .spawn((
            RigidBody::Static,
            Collider::cuboid(1.0, 2.0, 4.0),
            Sensor,
            CollisionEventsEnabled,
            Transform::from_xyz(3.0, 1.0, 0.0),
        ))
        .id();
    let found = seen.clone();
    app.add_observer(move |event: On<CollisionStart>| {
        found.lock().unwrap().push((event.collider1, event.body2));
    });
    walk(&mut app, hero, Vec3::X);
    run(&mut app, 1.0);
    // the zone does not stop it and tells who came
    assert!(
        place(&app, hero).x > 3.5,
        "it stands at {}",
        place(&app, hero)
    );
    assert!(seen.lock().unwrap().contains(&(zone, Some(hero))));
}

#[test]
fn a_puppet_moves_only_when_stepped_and_a_replay_ends_where_the_steps_did() {
    use bevy::ecs::system::RunSystemOnce;

    let mut app = app();
    floor(&mut app);
    // something to run into on the way
    block(
        &mut app,
        Vec3::new(3.0, 2.0, 0.5),
        Vec3::new(1.0, 2.0, 2.0),
        Quat::from_rotation_y(0.5),
    );
    let start = Vec3::new(0.0, 0.3, 0.0);
    let body = character(&mut app, start);
    app.world_mut().entity_mut(body).insert(Puppet);
    walk(&mut app, body, Vec3::X);
    run(&mut app, 0.5);
    // nobody stepped it: it hangs where it was put, whatever it wants
    assert_eq!(place(&app, body), start);

    let intent = |step: usize| MoveIntent {
        direction: Vec3::new(1.0, 0.0, if step > 40 { 0.6 } else { 0.0 }),
        sprint: step > 70,
        jump: step == 30 || step == 90,
        face: None,
    };
    let ends = app
        .world_mut()
        .run_system_once(move |mut sim: CharacterSim| {
            assert!(sim.snapshot(body).is_some());
            let mut kept = Vec::new();
            for step in 0..120 {
                assert!(sim.step_with(body, intent(step), TICK, false));
                // on the ground, in the air and after the wall
                if [20, 36, 100].contains(&step) {
                    kept.push((step, sim.snapshot(body).unwrap()));
                }
            }
            let end = sim.snapshot(body).unwrap();
            let mut again = Vec::new();
            for (from, snapshot) in kept {
                assert!(sim.restore(body, &snapshot));
                assert_eq!(sim.snapshot(body).unwrap(), snapshot);
                for step in from + 1..120 {
                    sim.step_with(body, intent(step), TICK, true);
                }
                again.push(sim.snapshot(body).unwrap());
            }
            (end, again)
        })
        .unwrap();
    let (end, again) = ends;
    // it did walk, jump and come down again
    assert!(end.position.x > 3.0, "{end:?}");
    assert!(end.grounded || end.position.y > 0.0, "{end:?}");
    for replayed in again {
        assert!(end.distance(&replayed) < 1e-4, "{end:?}\n{replayed:?}");
    }
    assert_eq!(place(&app, body), end.position);
}

#[test]
fn it_rides_a_platform_that_follows_a_path() {
    let mut app = app();
    app.insert_resource(PathsRunning(false));
    let def = PathDef {
        points: vec![Vec3::new(0.0, -0.5, 0.0), Vec3::new(8.0, -0.5, 0.0)],
        curve: PathCurve::Straight,
        ..default()
    };
    let path = app
        .world_mut()
        .spawn((Path::new(def), Transform::IDENTITY))
        .id();
    let follow = PathFollowerDef {
        speed: 2.0,
        ..default()
    };
    let platform = app
        .world_mut()
        .spawn((
            RigidBody::Kinematic,
            Collider::cuboid(6.0, 1.0, 6.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
            PathFollower::new(path, follow),
        ))
        .id();
    let hero = character(&mut app, Vec3::new(1.0, 0.2, 0.0));
    run(&mut app, 0.5);
    app.insert_resource(PathsRunning(true));
    run(&mut app, 2.0);
    let ground = app.world().get::<Transform>(platform).unwrap().translation;
    assert!(ground.x > 3.0, "the platform is at {ground}");
    let at = place(&app, hero);
    assert!(
        (at.x - ground.x - 1.0).abs() < 0.15,
        "it is at {at}, the platform at {ground}"
    );
    assert!(state(&app, hero).grounded);
}
