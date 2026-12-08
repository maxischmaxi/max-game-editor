#![cfg(feature = "avian3d")]

use std::time::Duration;

use avian3d::prelude::*;
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;

const TICK: f32 = 1.0 / 64.0;

struct Scene {
    app: App,
    floor: Entity,
    wall: Entity,
    /// A body whose collider is a child of it.
    crate_body: Entity,
    zone: Entity,
}

/// A floor with its top at 0, a wall at x 5, a crate at x 8 behind it and a
/// sensor at x 2 in front of it.
fn scene() -> Scene {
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
    let world = app.world_mut();
    let floor = world
        .spawn((
            RigidBody::Static,
            Collider::cuboid(40.0, 1.0, 40.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ))
        .id();
    let wall = world
        .spawn((
            RigidBody::Static,
            Collider::cuboid(1.0, 4.0, 4.0),
            CollisionLayers::from_bits(0b10, u32::MAX),
            Transform::from_xyz(5.0, 2.0, 0.0),
        ))
        .id();
    let crate_body = world
        .spawn((
            RigidBody::Static,
            Transform::from_xyz(8.0, 1.0, 0.0),
            children![(Collider::cuboid(1.0, 1.0, 1.0), Transform::default())],
        ))
        .id();
    let zone = world
        .spawn((
            Sensor,
            Collider::sphere(0.5),
            Transform::from_xyz(2.0, 1.0, 0.0),
        ))
        .id();
    for _ in 0..4 {
        app.update();
    }
    Scene {
        app,
        floor,
        wall,
        crate_body,
        zone,
    }
}

impl Scene {
    fn ask<T: 'static>(&mut self, question: impl Fn(&Casts) -> T + Send + Sync + 'static) -> T {
        let world = self.app.world_mut();
        world
            .run_system_once(move |casts: Casts| question(&casts))
            .unwrap()
    }
}

const FROM: Vec3 = Vec3::new(0.0, 1.0, 0.0);

#[test]
fn a_ray_hits_the_nearest_surface() {
    let mut scene = scene();
    let (floor, wall) = (scene.floor, scene.wall);
    let down = scene
        .ask(|casts| casts.raycast(Vec3::Y * 5.0, Dir3::NEG_Y, 20.0, &default()))
        .unwrap();
    assert_eq!(down.body, floor);
    assert!((down.distance - 5.0).abs() < 1e-3, "{down:?}");
    assert!(down.point.abs_diff_eq(Vec3::ZERO, 1e-3), "{down:?}");
    assert!(down.normal.abs_diff_eq(Vec3::Y, 1e-3), "{down:?}");

    // the sensor on the way is looked through
    let along = scene
        .ask(|casts| casts.raycast(FROM, Dir3::X, 20.0, &default()))
        .unwrap();
    assert_eq!(along.body, wall);
    assert!((along.distance - 4.5).abs() < 1e-3, "{along:?}");
    assert!(along.normal.abs_diff_eq(Vec3::NEG_X, 1e-3), "{along:?}");

    let short = scene.ask(|casts| casts.raycast(FROM, Dir3::X, 3.0, &default()));
    assert_eq!(short, None);
}

#[test]
fn a_filter_tells_what_counts() {
    let mut scene = scene();
    let (wall, body, zone) = (scene.wall, scene.crate_body, scene.zone);

    // without the wall the crate behind it is hit, and named by its body
    let hit = scene
        .ask(move |casts| casts.raycast(FROM, Dir3::X, 20.0, &CastFilter::ignoring(wall)))
        .unwrap();
    assert_eq!(hit.body, body);
    assert_ne!(hit.collider, body);
    assert!((hit.distance - 7.5).abs() < 1e-3, "{hit:?}");

    // the same by leaving out the layer of the wall
    let hit = scene
        .ask(|casts| {
            let filter = CastFilter::default().with_layers(!0b10);
            casts.raycast(FROM, Dir3::X, 20.0, &filter)
        })
        .unwrap();
    assert_eq!(hit.body, body);

    // a body is ignored with all of its colliders
    let filter = CastFilter {
        ignore: vec![wall, body],
        ..default()
    };
    let nothing = scene.ask(move |casts| casts.raycast(FROM, Dir3::X, 20.0, &filter));
    assert_eq!(nothing, None);

    let hit = scene
        .ask(|casts| {
            let filter = CastFilter::default().with_sensors();
            casts.raycast(FROM, Dir3::X, 20.0, &filter)
        })
        .unwrap();
    assert_eq!(hit.body, zone);
}

#[test]
fn all_hits_come_nearest_first() {
    let mut scene = scene();
    let (wall, body, zone) = (scene.wall, scene.crate_body, scene.zone);
    let hits = scene.ask(|casts| {
        let filter = CastFilter::default().with_sensors();
        casts.raycast_all(FROM, Dir3::X, 20.0, &filter)
    });
    let bodies: Vec<Entity> = hits.iter().map(|hit| hit.body).collect();
    assert_eq!(bodies, [zone, wall, body]);
    assert!(
        hits.windows(2)
            .all(|pair| pair[0].distance <= pair[1].distance)
    );
}

#[test]
fn a_shape_stops_where_it_touches() {
    let mut scene = scene();
    let wall = scene.wall;
    let hit = scene
        .ask(|casts| casts.spherecast(FROM, 0.5, Dir3::X, 20.0, &default()))
        .unwrap();
    assert_eq!(hit.body, wall);
    // the ball is half a metre thick
    assert!((hit.distance - 4.0).abs() < 1e-2, "{hit:?}");
    assert!((hit.point.x - 4.5).abs() < 1e-2, "{hit:?}");
}

#[test]
fn an_overlap_names_each_body_once() {
    let mut scene = scene();
    let (floor, wall, body, zone) = (scene.floor, scene.wall, scene.crate_body, scene.zone);
    let mut near =
        scene.ask(|casts| casts.overlap_sphere(Vec3::new(6.5, 1.0, 0.0), 1.5, &default()));
    near.sort();
    let mut wanted = vec![floor, wall, body];
    wanted.sort();
    assert_eq!(near, wanted);

    let above = scene.ask(|casts| {
        casts.overlap_box(
            Vec3::new(2.0, 1.0, 0.0),
            Vec3::splat(0.5),
            Quat::IDENTITY,
            &default(),
        )
    });
    assert_eq!(above, []);
    let with_zone = scene.ask(|casts| {
        let filter = CastFilter::default().with_sensors();
        casts.overlap_box(
            Vec3::new(2.0, 1.0, 0.0),
            Vec3::splat(0.5),
            Quat::IDENTITY,
            &filter,
        )
    });
    assert_eq!(with_zone, [zone]);
}
