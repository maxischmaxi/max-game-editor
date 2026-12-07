//! A capsule that walks over a floor, a ramp, stairs and a platform.
//!
//! WASD walks, shift runs, space jumps, the mouse turns the camera and
//! the wheel zooms.
//!
//! ```text
//! cargo run -p mge_runtime --example character --features avian3d
//! ```

use avian3d::prelude::*;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use mge_runtime::prelude::*;

/// Moves to and fro along x.
#[derive(Component)]
struct Platform;

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins,
            PhysicsPlugins::default(),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (steer, look))
        .add_systems(FixedUpdate, ferry)
        .add_observer(|jumped: On<Jumped>| info!("{} jumped", jumped.entity))
        .add_observer(|landed: On<Landed>| info!("landed at {:.1} m/s", landed.speed))
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let stone = materials.add(Color::srgb(0.55, 0.57, 0.6));
    let mut block = |size: Vec3, place: Transform, body: RigidBody| {
        commands
            .spawn((
                body,
                Collider::cuboid(size.x, size.y, size.z),
                Mesh3d(meshes.add(Cuboid::from_size(size))),
                MeshMaterial3d(stone.clone()),
                place,
            ))
            .id()
    };
    block(
        Vec3::new(40.0, 1.0, 40.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
        RigidBody::Static,
    );
    // a ramp it walks and one too steep for it
    for (x, degrees) in [(-6.0, 25.0_f32), (-10.0, 60.0)] {
        let place = Transform::from_xyz(x, 0.5, -6.0)
            .with_rotation(Quat::from_rotation_x(degrees.to_radians()));
        block(Vec3::new(3.0, 0.3, 8.0), place, RigidBody::Static);
    }
    // stairs
    for step in 0..8 {
        let top = 0.25 * (step + 1) as f32;
        let place = Transform::from_xyz(6.0, top * 0.5, -3.0 - step as f32 * 0.5);
        block(Vec3::new(3.0, top, 0.5), place, RigidBody::Static);
    }
    // a wall too high to step onto and a crate to shove
    block(
        Vec3::new(6.0, 2.0, 0.5),
        Transform::from_xyz(0.0, 1.0, 8.0),
        RigidBody::Static,
    );
    block(
        Vec3::splat(0.8),
        Transform::from_xyz(3.0, 0.4, 3.0),
        RigidBody::Dynamic,
    );
    let platform = block(
        Vec3::new(3.0, 0.3, 3.0),
        Transform::from_xyz(-6.0, 0.15, 5.0),
        RigidBody::Kinematic,
    );
    commands.entity(platform).insert(Platform);

    let def = CharacterControllerDef {
        push_force: 40.0,
        ..default()
    };
    let hero = commands
        .spawn((
            Name::new("hero"),
            CharacterController::new(def),
            Transform::from_xyz(0.0, 0.0, 0.0),
            Visibility::default(),
            // the entity is at the feet, what is seen sits above it
            children![(
                Mesh3d(meshes.add(Capsule3d::new(def.radius, def.height - def.radius * 2.0))),
                MeshMaterial3d(materials.add(Color::srgb(0.9, 0.35, 0.2))),
                Transform::from_xyz(0.0, def.height * 0.5, 0.0),
            )],
        ))
        .id();
    commands.spawn((
        Camera3d::default(),
        FollowCamera::new(FollowCameraDef::default()).with_target(hero),
    ));
    commands.spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4.0, 8.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn steer(
    keys: Res<ButtonInput<KeyCode>>,
    camera: Single<&Transform, With<Camera3d>>,
    mut hero: Single<&mut MoveIntent>,
) {
    let axis = |plus, minus| f32::from(keys.pressed(plus)) - f32::from(keys.pressed(minus));
    let stick = Vec2::new(
        axis(KeyCode::KeyD, KeyCode::KeyA),
        axis(KeyCode::KeyW, KeyCode::KeyS),
    );
    hero.direction = camera_relative(&camera, stick);
    hero.sprint = keys.pressed(KeyCode::ShiftLeft);
    hero.jump |= keys.just_pressed(KeyCode::Space);
}

fn look(
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    mut camera: Single<&mut CameraInput>,
) {
    camera.rotate += motion.delta * 0.004;
    camera.zoom += scroll.delta.y * 0.5;
}

fn ferry(time: Res<Time>, mut platforms: Query<&mut LinearVelocity, With<Platform>>) {
    for mut velocity in &mut platforms {
        velocity.0 = Vec3::X * (time.elapsed_secs() * 0.6).cos() * 2.0;
    }
}
