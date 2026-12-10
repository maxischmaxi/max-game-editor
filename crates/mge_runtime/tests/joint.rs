#![cfg(feature = "avian3d")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;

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

/// A ball of ten kilograms.
fn ball(app: &mut App, at: Vec3) -> Entity {
    (app.world_mut())
        .spawn((
            RigidBody::Dynamic,
            Collider::sphere(0.2),
            Mass(10.0),
            NoAutoMass,
            Transform::from_translation(at),
        ))
        .id()
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

#[test]
fn a_hinge_to_the_world_lets_the_body_swing_around_its_anchor() {
    let mut app = app();
    let body = ball(&mut app, Vec3::new(1.0, 5.0, 0.0));
    app.world_mut()
        .entity_mut(body)
        .insert(Joint::new(JointDef {
            kind: JointKind::Hinge,
            anchor: Vec3::new(-1.0, 0.0, 0.0),
            axis: Vec3::Z,
            ..default()
        }));
    let pivot = Vec3::new(0.0, 5.0, 0.0);
    let mut lowest = f32::MAX;
    for _ in 0..12 {
        run(&mut app, 0.1);
        let at = place(&app, body);
        assert!(
            (at.distance(pivot) - 1.0).abs() < 0.05,
            "left its circle: {at}"
        );
        assert!(at.z.abs() < 0.02, "left its plane: {at}");
        lowest = lowest.min(at.y);
    }
    assert!(lowest < 4.2, "did not swing down: {lowest}");
    assert!(app.world().get::<Joint>(body).unwrap().holds());
}

#[test]
fn a_hinge_stops_at_its_limits() {
    let mut app = app();
    let body = ball(&mut app, Vec3::new(1.0, 5.0, 0.0));
    app.world_mut()
        .entity_mut(body)
        .insert(Joint::new(JointDef {
            kind: JointKind::Hinge,
            anchor: Vec3::new(-1.0, 0.0, 0.0),
            axis: Vec3::Z,
            limits: Some([30.0, -30.0]),
            ..default()
        }));
    let mut lowest = f32::MAX;
    for _ in 0..20 {
        run(&mut app, 0.1);
        lowest = lowest.min(place(&app, body).y);
    }
    // thirty degrees down from level is half a metre
    assert!(lowest < 4.6, "did not fall to its limit: {lowest}");
    assert!(lowest > 4.4, "fell through its limit: {lowest}");
}

#[test]
fn a_distance_joint_keeps_two_bodies_as_far_apart_as_they_were() {
    let mut app = app();
    let post = (app.world_mut())
        .spawn((RigidBody::Static, Transform::from_xyz(0.0, 10.0, 0.0)))
        .id();
    let body = ball(&mut app, Vec3::new(0.0, 8.0, 0.0));
    (app.world_mut().entity_mut(body)).insert((
        LinearVelocity(Vec3::new(3.0, 0.0, 0.0)),
        Joint::new(JointDef {
            kind: JointKind::Distance,
            ..default()
        })
        .with_other(post),
    ));
    let mut moved = 0.0f32;
    for _ in 0..15 {
        run(&mut app, 0.1);
        let at = place(&app, body);
        let apart = at.distance(Vec3::new(0.0, 10.0, 0.0));
        assert!((apart - 2.0).abs() < 0.08, "the rope is {apart} long");
        moved = moved.max(at.x.abs());
    }
    assert!(moved > 0.5, "did not swing: {moved}");
}

#[test]
fn a_rope_with_limits_only_holds_when_it_is_taut() {
    let mut app = app();
    let body = ball(&mut app, Vec3::new(0.0, 8.0, 0.0));
    app.world_mut()
        .entity_mut(body)
        .insert(Joint::new(JointDef {
            kind: JointKind::Distance,
            limits: Some([0.0, 1.5]),
            ..default()
        }));
    run(&mut app, 0.25);
    let early = place(&app, body).y;
    assert!(early < 7.8, "does not fall freely: {early}");
    run(&mut app, 2.0);
    let apart = place(&app, body).distance(Vec3::new(0.0, 8.0, 0.0));
    assert!(apart < 1.6, "the rope did not hold: {apart}");
    assert!(apart > 1.2, "the rope pulled it back up: {apart}");
}

#[test]
fn a_motor_turns_a_hinge_at_its_speed() {
    let mut app = app();
    let body = ball(&mut app, Vec3::new(0.0, 5.0, 0.0));
    (app.world_mut().entity_mut(body)).insert((
        GravityScale(0.0),
        Joint::new(JointDef {
            kind: JointKind::Hinge,
            axis: Vec3::Y,
            motor: Some(JointMotorDef {
                speed: 180.0,
                strength: 1000.0,
            }),
            ..default()
        }),
    ));
    run(&mut app, 2.0);
    let spin = app.world().get::<AngularVelocity>(body).unwrap().0;
    assert!(
        (spin.y.abs() - std::f32::consts::PI).abs() < 0.3,
        "it spins at {spin}"
    );
    assert!(
        spin.x.abs() < 0.1 && spin.z.abs() < 0.1,
        "it tumbles: {spin}"
    );
    assert!(place(&app, body).distance(Vec3::new(0.0, 5.0, 0.0)) < 0.05);
}

#[test]
fn a_joint_that_is_pulled_too_hard_breaks() {
    let mut app = app();
    let strong = ball(&mut app, Vec3::new(0.0, 5.0, 0.0));
    let weak = ball(&mut app, Vec3::new(4.0, 5.0, 0.0));
    app.world_mut()
        .entity_mut(strong)
        .insert(Joint::new(JointDef::default()));
    // ten kilograms pull with about a hundred newton
    app.world_mut()
        .entity_mut(weak)
        .insert(Joint::new(JointDef {
            breaks_at: 30.0,
            ..default()
        }));
    let broke = Arc::new(Mutex::new(Vec::new()));
    let seen = broke.clone();
    app.add_observer(move |event: On<JointBroke>| seen.lock().unwrap().push(event.entity));
    run(&mut app, 1.5);
    assert!(
        (place(&app, strong).y - 5.0).abs() < 0.02,
        "{}",
        place(&app, strong)
    );
    assert!(
        place(&app, weak).y < 3.0,
        "still hangs: {}",
        place(&app, weak)
    );
    assert_eq!(*broke.lock().unwrap(), vec![weak]);
    let joint = app.world().get::<Joint>(weak).unwrap();
    assert!(joint.broken() && !joint.holds());

    // mended it holds again where it is now, until it breaks again
    let fell = place(&app, weak).y;
    app.world_mut()
        .get_mut::<Joint>(weak)
        .unwrap()
        .def
        .breaks_at = 0.0;
    app.world_mut().get_mut::<Joint>(weak).unwrap().mend();
    app.world_mut().get_mut::<LinearVelocity>(weak).unwrap().0 = Vec3::ZERO;
    run(&mut app, 1.0);
    assert!(
        place(&app, weak).y > fell - 0.5,
        "{} from {fell}",
        place(&app, weak)
    );
}

#[test]
fn two_bodies_fixed_to_each_other_move_as_one() {
    let mut app = app();
    let first = ball(&mut app, Vec3::new(0.0, 5.0, 0.0));
    let second = ball(&mut app, Vec3::new(1.0, 5.0, 0.0));
    app.world_mut().entity_mut(first).insert(GravityScale(0.0));
    (app.world_mut().entity_mut(second)).insert((
        GravityScale(0.0),
        Joint::new(JointDef::default()).with_other(first),
    ));
    run(&mut app, 0.1);
    app.world_mut().get_mut::<LinearVelocity>(first).unwrap().0 = Vec3::new(0.0, 0.0, 2.0);
    run(&mut app, 1.0);
    let (a, b) = (place(&app, first), place(&app, second));
    assert!(b.z > 0.5, "was not pulled along: {b}");
    assert!((a.distance(b) - 1.0).abs() < 0.05, "{a} {b}");
}

#[test]
fn a_joint_that_is_taken_away_lets_go() {
    let mut app = app();
    let body = ball(&mut app, Vec3::new(0.0, 5.0, 0.0));
    app.world_mut()
        .entity_mut(body)
        .insert(Joint::new(JointDef::default()));
    run(&mut app, 0.5);
    assert!((place(&app, body).y - 5.0).abs() < 0.02);
    let joints = |app: &mut App| {
        let mut joints = app.world_mut().query::<&FixedJoint>();
        joints.iter(app.world()).count()
    };
    assert_eq!(joints(&mut app), 1);
    app.world_mut().entity_mut(body).remove::<Joint>();
    run(&mut app, 1.0);
    assert_eq!(joints(&mut app), 0);
    assert!(
        place(&app, body).y < 3.0,
        "still hangs: {}",
        place(&app, body)
    );
}
