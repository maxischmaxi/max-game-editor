//! Vehicles: a body that is carried by springs and driven by its wheels.
#![cfg(feature = "avian3d")]

use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;

const TICK: f32 = 1.0 / 64.0;
/// How far the body of the car is above the ground when it rests.
const REST: f32 = 0.6;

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
    )))
    .add_plugins(PhysicsPlugins::default());
    app.finish();
    app.cleanup();
    app
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

/// Ground that is turned by `tilt` radians around x: it falls towards -z.
fn ground(app: &mut App, tilt: f32) {
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(400.0, 1.0, 400.0),
        Transform::from_xyz(0.0, -0.5, 0.0).with_rotation(Quat::from_rotation_x(tilt)),
    ));
}

/// A car of 1200 kg whose wheels reach 0.6 m below it, it looks along -z.
fn car(app: &mut App, def: VehicleDef, at: Vec3) -> Entity {
    (app.world_mut())
        .spawn((
            RigidBody::Dynamic,
            Collider::cuboid(1.8, 0.6, 4.0),
            Mass(1200.0),
            NoAutoMass,
            Transform::from_translation(at),
            Vehicle::new(def),
        ))
        .id()
}

fn def() -> VehicleDef {
    VehicleDef::car(2.0, 2.6, 0.25, 0.35)
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn vehicle(app: &App, entity: Entity) -> &Vehicle {
    app.world().get::<Vehicle>(entity).unwrap()
}

fn intend(app: &mut App, entity: Entity, intent: VehicleIntent) {
    *app.world_mut().get_mut::<VehicleIntent>(entity).unwrap() = intent;
}

#[test]
fn a_car_rests_on_its_springs_with_its_wheels_where_they_are_placed() {
    let mut app = app();
    ground(&mut app, 0.0);
    let car = car(&mut app, def(), Vec3::new(0.0, 1.5, 0.0));
    run(&mut app, 3.0);
    let at = place(&app, car);
    assert!((at.y - REST).abs() < 0.03, "it rests at {at}");
    assert!(at.xz().length() < 0.05, "it crept to {at}");
    let vehicle = vehicle(&app, car);
    assert_eq!(vehicle.grounded(), 4);
    for wheel in vehicle.wheels() {
        assert!(wheel.drop.abs() < 0.03, "{wheel:?}");
        // each carries a quarter of the car
        assert!(
            (wheel.load - 1200.0 * 9.81 / 4.0).abs() < 300.0,
            "{wheel:?}"
        );
    }
    assert!(vehicle.speed().abs() < 0.05);
}

#[test]
fn the_throttle_drives_it_ahead_up_to_its_top_speed() {
    let mut app = app();
    ground(&mut app, 0.0);
    let def = VehicleDef {
        top_speed: 12.0,
        ..def()
    };
    let car = car(&mut app, def, Vec3::new(0.0, REST, 0.0));
    run(&mut app, 0.5);
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: 1.0,
            ..default()
        },
    );
    run(&mut app, 1.0);
    let early = vehicle(&app, car).speed();
    assert!(early > 2.0, "after a second it does {early}");
    run(&mut app, 11.0);
    let at = place(&app, car);
    let speed = vehicle(&app, car).speed();
    assert!(at.z < -60.0, "it got to {at}");
    assert!(at.x.abs() < 1.0, "it left its line: {at}");
    assert!(speed > 9.0 && speed < 12.5, "it does {speed}");
    assert!(vehicle(&app, car).wheels()[2].roll > 50.0);
}

#[test]
fn the_brake_stops_it_and_back_then_drives_it_backwards() {
    let mut app = app();
    ground(&mut app, 0.0);
    let car = car(&mut app, def(), Vec3::new(0.0, REST, 0.0));
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: 1.0,
            ..default()
        },
    );
    run(&mut app, 4.0);
    let fast = vehicle(&app, car).speed();
    assert!(fast > 8.0, "it does {fast}");
    // back against the roll is the brake
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: -1.0,
            ..default()
        },
    );
    run(&mut app, 0.5);
    let slower = vehicle(&app, car).speed();
    assert!(
        slower < fast - 2.0 && slower > -0.5,
        "from {fast} to {slower}"
    );
    run(&mut app, 6.0);
    let back = vehicle(&app, car).speed();
    assert!(back < -3.0 && back > -8.5, "backwards it does {back}");
}

#[test]
fn steering_right_turns_it_right() {
    let mut app = app();
    ground(&mut app, 0.0);
    let car = car(&mut app, def(), Vec3::new(0.0, REST, 0.0));
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: 0.6,
            steer: 1.0,
            ..default()
        },
    );
    run(&mut app, 3.0);
    assert!(vehicle(&app, car).steering() > 0.5);
    let transform = *app.world().get::<Transform>(car).unwrap();
    let ahead = transform.forward();
    assert!(ahead.x > 0.4, "it looks along {ahead:?}");
    assert!(
        transform.translation.x > 1.0,
        "it is at {}",
        transform.translation
    );
    // and it stays on its wheels
    assert!(transform.up().y > 0.95, "it leans: {:?}", transform.up());
}

#[test]
fn it_stays_where_it_is_parked_on_a_slope_and_rolls_when_it_does_not_park() {
    for parks in [true, false] {
        let mut app = app();
        let tilt = 0.2f32;
        ground(&mut app, tilt);
        let def = VehicleDef { parks, ..def() };
        // on the slope, a little above it
        let turn = Quat::from_rotation_x(tilt);
        let car = (app.world_mut())
            .spawn((
                RigidBody::Dynamic,
                Collider::cuboid(1.8, 0.6, 4.0),
                Mass(1200.0),
                NoAutoMass,
                Transform::from_translation(turn * Vec3::new(0.0, REST + 0.1, 0.0))
                    .with_rotation(turn),
                Vehicle::new(def),
            ))
            .id();
        run(&mut app, 4.0);
        let moved = place(&app, car).distance(turn * Vec3::new(0.0, REST, 0.0));
        if parks {
            assert!(moved < 0.3, "it slid {moved}");
        } else {
            assert!(moved > 3.0, "it only rolled {moved}");
        }
    }
}

#[test]
fn the_handbrake_holds_the_wheels_that_have_one() {
    let mut app = app();
    ground(&mut app, 0.0);
    let car = car(&mut app, def(), Vec3::new(0.0, REST, 0.0));
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: 1.0,
            ..default()
        },
    );
    run(&mut app, 4.0);
    let fast = vehicle(&app, car).speed();
    intend(
        &mut app,
        car,
        VehicleIntent {
            handbrake: true,
            ..default()
        },
    );
    let rolled = vehicle(&app, car).wheels()[3].roll;
    run(&mut app, 1.0);
    let after = vehicle(&app, car);
    assert!(
        after.speed() < fast - 2.0,
        "from {fast} to {}",
        after.speed()
    );
    assert_eq!(after.wheels()[3].roll, rolled, "a held wheel does not roll");
    assert!(after.wheels()[0].roll > 1.0, "the front wheels still roll");
}

#[test]
fn in_the_air_no_wheel_touches_and_nothing_pushes() {
    let mut app = app();
    let car = car(&mut app, def(), Vec3::new(0.0, 50.0, 0.0));
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: 1.0,
            steer: 1.0,
            ..default()
        },
    );
    run(&mut app, 1.0);
    let vehicle = vehicle(&app, car);
    assert_eq!(vehicle.grounded(), 0);
    let at = place(&app, car);
    assert!(at.xz().length() < 0.01 && at.y < 46.0, "{at}");
}

#[test]
fn a_car_that_nobody_drives_falls_asleep_and_wakes_when_it_is_driven() {
    let mut app = app();
    ground(&mut app, 0.0);
    let car = car(&mut app, def(), Vec3::new(0.0, REST + 0.1, 0.0));
    run(&mut app, 4.0);
    assert!(
        app.world().get::<Sleeping>(car).is_some(),
        "it does not come to rest"
    );
    intend(
        &mut app,
        car,
        VehicleIntent {
            throttle: 1.0,
            ..default()
        },
    );
    run(&mut app, 2.0);
    assert!(app.world().get::<Sleeping>(car).is_none());
    let vehicle = app.world().get::<Vehicle>(car).unwrap();
    assert!(vehicle.speed() > 3.0, "it drives at {}", vehicle.speed());
}
