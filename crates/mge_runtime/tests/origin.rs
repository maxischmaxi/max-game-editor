#![cfg(feature = "avian3d")]

use std::time::Duration;

use avian3d::prelude::*;
use bevy::math::DVec3;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_format::{MapKind, MapSettings};
use mge_runtime::components::MapInfo;
use mge_runtime::prelude::*;

/// One fixed step.
const TICK: f32 = 1.0 / 64.0;
/// How far above the ground a standing body may hover.
const SKIN: f32 = 0.05;

#[derive(Resource, Default)]
struct Shifts(Vec<Vec3>);

/// A world with a wide floor and a map that asks for an origin within `distance`.
fn app(distance: f32) -> App {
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
    .init_resource::<Shifts>()
    .add_observer(|shifted: On<OriginShifted>, mut shifts: ResMut<Shifts>| {
        shifts.0.push(shifted.by);
    })
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        TICK,
    )));
    app.finish();
    app.cleanup();
    app.world_mut().spawn(MapInfo {
        kind: MapKind::D3,
        settings: MapSettings {
            origin_distance: distance,
            ..default()
        },
    });
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(2000.0, 1.0, 2000.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));
    app
}

fn run(app: &mut App, seconds: f32) {
    for _ in 0..(seconds / TICK).round() as usize {
        app.update();
    }
}

fn place(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn hero(app: &mut App, at: Vec3) -> Entity {
    let body = (
        CharacterController::new(CharacterControllerDef::default()),
        Transform::from_translation(at),
        StreamAnchor,
    );
    app.world_mut().spawn(body).id()
}

/// A box that lies on the floor, with a lamp on top that is its child.
fn crate_with_lamp(app: &mut App, at: Vec3) -> (Entity, Entity) {
    let body = (
        RigidBody::Dynamic,
        Collider::cuboid(1.0, 1.0, 1.0),
        Transform::from_translation(at),
    );
    let lamp = app
        .world_mut()
        .spawn(Transform::from_xyz(0.0, 1.0, 0.0))
        .id();
    let body = app.world_mut().spawn(body).add_child(lamp).id();
    (body, lamp)
}

#[test]
fn far_from_the_origin_the_scene_moves_back() {
    let mut app = app(100.0);
    let hero = hero(&mut app, Vec3::new(130.0, 0.2, 10.0));
    let (body, lamp) = crate_with_lamp(&mut app, Vec3::new(133.0, 0.6, 10.0));
    run(&mut app, 1.0);

    // 130 is two steps of 64 from the origin
    let by = Vec3::new(128.0, 0.0, 0.0);
    assert_eq!(app.world().resource::<Shifts>().0, vec![by]);
    let origin = *app.world().resource::<WorldOrigin>();
    assert_eq!(origin.offset(), DVec3::new(128.0, 0.0, 0.0));

    // everything is where it was, seen from the map
    let stands = place(&app, hero);
    assert!(
        (stands - Vec3::new(2.0, 0.0, 10.0)).length() < SKIN,
        "the hero is at {stands}"
    );
    assert!((origin.to_world(stands).x - 130.0).abs() < f64::from(SKIN));
    let lies = place(&app, body);
    assert!(
        (lies - Vec3::new(5.0, 0.5, 10.0)).length() < SKIN,
        "the box is at {lies}"
    );
    // a child keeps its place in its parent
    assert_eq!(place(&app, lamp), Vec3::new(0.0, 1.0, 0.0));
    let lamp_at = app
        .world()
        .get::<GlobalTransform>(lamp)
        .unwrap()
        .translation();
    assert!(
        (lamp_at - Vec3::new(5.0, 1.5, 10.0)).length() < SKIN,
        "the lamp is at {lamp_at}"
    );

    // and physics agrees: the floor is still under both, nothing moves again
    run(&mut app, 2.0);
    assert!(app.world().get::<CharacterState>(hero).unwrap().grounded);
    assert!(place(&app, hero).distance(stands) < 1e-2);
    assert!(place(&app, body).distance(lies) < 1e-2);
    assert_eq!(app.world().resource::<Shifts>().0.len(), 1);
}

#[test]
fn a_map_without_a_distance_stays() {
    let mut app = app(0.0);
    let hero = hero(&mut app, Vec3::new(900.0, 0.2, 0.0));
    run(&mut app, 1.0);
    assert!(app.world().resource::<Shifts>().0.is_empty());
    assert_eq!(app.world().resource::<WorldOrigin>().offset(), DVec3::ZERO);
    assert!((place(&app, hero).x - 900.0).abs() < SKIN);
}

#[test]
fn a_held_origin_stays_on_a_map_with_a_distance() {
    let mut app = app(100.0);
    app.insert_resource(OriginHeld);
    let hero = hero(&mut app, Vec3::new(130.0, 0.2, 10.0));
    run(&mut app, 1.0);
    assert!(app.world().resource::<Shifts>().0.is_empty());
    assert_eq!(app.world().resource::<WorldOrigin>().offset(), DVec3::ZERO);
    assert!((place(&app, hero).x - 130.0).abs() < SKIN);
}
