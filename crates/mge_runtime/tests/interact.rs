//! Pointing at and clicking entities, with the pointer events sent by hand.

use std::time::Duration;

use bevy::camera::NormalizedRenderTarget;
use bevy::picking::{
    backend::HitData,
    events::{Pointer, PointerClick, PointerOut, PointerOver, PointerPress},
    pointer::{Location, PointerButton, PointerId},
};
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::interact::InteractPlugin;
use mge_runtime::prelude::*;

/// What the observers of a test saw.
#[derive(Resource, Default)]
struct Seen {
    clicks: Vec<(Entity, bool)>,
    started: u32,
    ended: u32,
}

fn app() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<Hover>()
        .init_resource::<InteractionEnabled>()
        .init_resource::<Seen>()
        .add_plugins(InteractPlugin)
        .add_observer(|clicked: On<Clicked>, mut seen: ResMut<Seen>| {
            seen.clicks.push((clicked.entity, clicked.repeated));
        })
        .add_observer(|_: On<HoverStarted>, mut seen: ResMut<Seen>| seen.started += 1)
        .add_observer(|_: On<HoverEnded>, mut seen: ResMut<Seen>| seen.ended += 1);
    app
}

/// An interactable with two parts below it, like a model with two meshes.
fn thing(app: &mut App, interactable: Interactable) -> (Entity, Entity, Entity) {
    let world = app.world_mut();
    let root = world.spawn(interactable).id();
    let left = world.spawn(ChildOf(root)).id();
    let right = world.spawn(ChildOf(root)).id();
    (root, left, right)
}

fn pointer() -> Pointer {
    let location = Location {
        target: NormalizedRenderTarget::None {
            width: 100,
            height: 100,
        },
        position: Vec2::ZERO,
    };
    Pointer::new(PointerId::Mouse, location)
}

fn hit(depth: f32) -> HitData {
    HitData::new(Entity::PLACEHOLDER, depth, Some(Vec3::ONE), None)
}

fn over(app: &mut App, entity: Entity, depth: f32) {
    app.world_mut().trigger(PointerOver {
        entity,
        pointer: pointer(),
        hit: hit(depth),
    });
    app.world_mut().flush();
}

fn out(app: &mut App, entity: Entity) {
    app.world_mut().trigger(PointerOut {
        entity,
        pointer: pointer(),
        hit: hit(1.0),
    });
    app.world_mut().flush();
}

fn click(app: &mut App, entity: Entity, depth: f32) {
    app.world_mut().trigger(PointerClick {
        entity,
        pointer: pointer(),
        button: PointerButton::Primary,
        hit: hit(depth),
        duration: Duration::ZERO,
        count: 1,
    });
    app.world_mut().flush();
}

#[test]
fn a_click_on_a_child_mesh_reaches_the_interactable() {
    let mut app = app();
    let (root, left, _) = thing(&mut app, Interactable::default());
    click(&mut app, left, 1.0);
    assert_eq!(app.world().resource::<Seen>().clicks, [(root, false)]);
}

#[test]
fn a_disabled_interactable_ignores_clicks() {
    let mut app = app();
    let (_, left, _) = thing(
        &mut app,
        Interactable {
            enabled: false,
            ..default()
        },
    );
    click(&mut app, left, 1.0);
    over(&mut app, left, 1.0);
    let seen = app.world().resource::<Seen>();
    assert!(seen.clicks.is_empty());
    assert_eq!(seen.started, 0);

    // nor does anything while the game switched interaction off
    let (_, part, _) = thing(&mut app, Interactable::default());
    app.world_mut().resource_mut::<InteractionEnabled>().0 = false;
    click(&mut app, part, 1.0);
    assert!(app.world().resource::<Seen>().clicks.is_empty());
}

#[test]
fn moving_between_children_keeps_the_hover() {
    let mut app = app();
    let (root, left, right) = thing(&mut app, Interactable::default());
    over(&mut app, left, 1.0);
    over(&mut app, right, 1.0);
    out(&mut app, left);
    let seen = app.world().resource::<Seen>();
    assert_eq!((seen.started, seen.ended), (1, 0));
    assert_eq!(app.world().resource::<Hover>().0, Some(root));
    assert!(app.world().get::<Hovered3d>(root).is_some());
}

#[test]
fn hover_ends_when_the_last_child_is_left() {
    let mut app = app();
    let (root, left, right) = thing(&mut app, Interactable::default());
    over(&mut app, left, 1.0);
    over(&mut app, right, 1.0);
    out(&mut app, left);
    out(&mut app, right);
    let seen = app.world().resource::<Seen>();
    assert_eq!((seen.started, seen.ended), (1, 1));
    assert_eq!(app.world().resource::<Hover>().0, None);
    assert!(app.world().get::<Hovered3d>(root).is_none());
}

#[test]
fn a_click_beyond_the_distance_is_ignored() {
    let mut app = app();
    let (root, left, _) = thing(
        &mut app,
        Interactable {
            max_distance: 5.0,
            ..default()
        },
    );
    click(&mut app, left, 9.0);
    over(&mut app, left, 9.0);
    assert!(app.world().resource::<Seen>().clicks.is_empty());
    assert_eq!(app.world().resource::<Seen>().started, 0);
    click(&mut app, left, 4.0);
    assert_eq!(app.world().resource::<Seen>().clicks, [(root, false)]);
}

#[test]
fn held_clicks_repeat_at_the_rate() {
    let mut app = app();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        100,
    )));
    let (root, left, _) = thing(
        &mut app,
        Interactable {
            repeat: 5.0,
            ..default()
        },
    );
    app.update();
    over(&mut app, left, 1.0);
    app.world_mut().trigger(PointerPress {
        entity: left,
        pointer: pointer(),
        button: PointerButton::Primary,
        hit: hit(1.0),
        count: 1,
    });
    app.world_mut().flush();
    // a second held at five clicks a second
    for _ in 0..10 {
        app.update();
    }
    let repeats = |app: &App| app.world().resource::<Seen>().clicks.len();
    let count = repeats(&app);
    assert!((4..=6).contains(&count), "{count} clicks");
    assert!(
        app.world()
            .resource::<Seen>()
            .clicks
            .iter()
            .all(|click| *click == (root, true))
    );

    // leaving it stops the clicks
    out(&mut app, left);
    for _ in 0..10 {
        app.update();
    }
    assert_eq!(repeats(&app), count);
}
