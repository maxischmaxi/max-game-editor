#![cfg(feature = "avian3d")]

use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;
use mge_runtime::trigger::TriggerPlugin;

/// What the triggers reported, in order.
#[derive(Resource, Default)]
struct Seen {
    entered: Vec<(Entity, Entity)>,
    left: Vec<(Entity, Entity)>,
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        PhysicsPlugins::default(),
        TriggerPlugin,
    ))
    .init_asset::<Mesh>()
    .insert_resource(Gravity(Vec3::ZERO))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        20,
    )))
    .init_resource::<Seen>()
    .add_observer(|event: On<Entered>, mut seen: ResMut<Seen>| {
        seen.entered.push((event.entity, event.other));
    })
    .add_observer(|event: On<Left>, mut seen: ResMut<Seen>| {
        seen.left.push((event.entity, event.other));
    });
    app.finish();
    app.cleanup();
    app
}

fn steps(app: &mut App, count: usize) {
    for _ in 0..count {
        app.update();
    }
}

/// A zone of two metres around the origin.
fn zone(app: &mut App, trigger: Trigger) -> Entity {
    let zone = (
        trigger,
        Transform::default(),
        RigidBody::Static,
        Collider::cuboid(2.0, 2.0, 2.0),
        Sensor,
    );
    app.world_mut().spawn(zone).id()
}

/// A kinematic ball far away from everything.
fn ball(app: &mut App) -> Entity {
    let ball = (
        Transform::from_xyz(10.0, 0.0, 0.0),
        RigidBody::Kinematic,
        Collider::sphere(0.25),
    );
    app.world_mut().spawn(ball).id()
}

fn place(app: &mut App, entity: Entity, x: f32) {
    let mut transform = app.world_mut().get_mut::<Transform>(entity).unwrap();
    transform.translation.x = x;
}

fn seen(app: &App) -> (usize, usize) {
    let seen = app.world().resource::<Seen>();
    (seen.entered.len(), seen.left.len())
}

#[test]
fn a_body_entering_the_zone_is_reported_once() {
    let mut app = app();
    let zone = zone(&mut app, Trigger::default());
    let ball = ball(&mut app);
    steps(&mut app, 5);
    assert_eq!(seen(&app), (0, 0));

    // moved by its transform, the way a hand written controller does it
    place(&mut app, ball, 0.0);
    steps(&mut app, 10);
    assert_eq!(app.world().resource::<Seen>().entered, [(zone, ball)]);
    assert!(
        app.world()
            .get::<Occupants>(zone)
            .unwrap()
            .0
            .contains(&ball)
    );
    assert_eq!(seen(&app), (1, 0));
}

#[test]
fn leaving_is_reported_after_the_last_collider_left() {
    let mut app = app();
    let zone = zone(&mut app, Trigger::default());
    let ball = ball(&mut app);
    // a second collider one metre further out
    let arm = (
        ChildOf(ball),
        Transform::from_xyz(1.0, 0.0, 0.0),
        Collider::sphere(0.25),
    );
    app.world_mut().spawn(arm);
    place(&mut app, ball, 0.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));

    // the ball is out, its arm still reaches in
    place(&mut app, ball, -1.6);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));

    place(&mut app, ball, -10.0);
    steps(&mut app, 10);
    assert_eq!(app.world().resource::<Seen>().left, [(zone, ball)]);
    assert!(app.world().get::<Occupants>(zone).unwrap().0.is_empty());
}

#[test]
fn a_zone_of_two_colliders_reports_one_enter() {
    let mut app = app();
    let zone = app
        .world_mut()
        .spawn((Trigger::default(), Transform::default(), RigidBody::Static))
        .id();
    for x in [-0.5, 0.5] {
        let part = (
            ChildOf(zone),
            Transform::from_xyz(x, 0.0, 0.0),
            Collider::cuboid(2.0, 2.0, 2.0),
            Sensor,
        );
        app.world_mut().spawn(part);
    }
    let ball = ball(&mut app);
    steps(&mut app, 5);
    place(&mut app, ball, 0.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));

    // still inside one of the two
    place(&mut app, ball, 1.2);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));

    place(&mut app, ball, 10.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 1));
}

#[test]
fn entities_without_the_tag_are_ignored() {
    let mut app = app();
    let trigger = Trigger {
        tags: vec!["player".into()],
        ..Default::default()
    };
    zone(&mut app, trigger);
    let stranger = ball(&mut app);
    let player = ball(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(Tags(vec!["player".into()]));
    steps(&mut app, 5);

    place(&mut app, stranger, 0.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (0, 0));
    place(&mut app, stranger, 10.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (0, 0));

    place(&mut app, player, 0.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));
}

#[test]
fn a_spent_trigger_stays_quiet() {
    let mut app = app();
    let trigger = Trigger {
        once: true,
        ..Default::default()
    };
    let zone = zone(&mut app, trigger);
    let first = ball(&mut app);
    let second = ball(&mut app);
    steps(&mut app, 5);

    place(&mut app, first, 0.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));
    assert!(app.world().get::<Trigger>(zone).unwrap().spent);

    place(&mut app, second, 0.5);
    steps(&mut app, 10);
    place(&mut app, first, 10.0);
    place(&mut app, second, 10.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));
}

#[test]
fn a_despawned_occupant_leaves() {
    let mut app = app();
    let zone = zone(&mut app, Trigger::default());
    let ball = ball(&mut app);
    steps(&mut app, 5);
    place(&mut app, ball, 0.0);
    steps(&mut app, 10);
    assert_eq!(seen(&app), (1, 0));

    app.world_mut().despawn(ball);
    steps(&mut app, 5);
    assert_eq!(app.world().resource::<Seen>().left, [(zone, ball)]);
    assert!(app.world().get::<Occupants>(zone).unwrap().0.is_empty());
}
