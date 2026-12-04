//! Walks a ball over an island made with the terrain tools.
//!
//! Run `write_demo_world` first. Arrow keys push the ball, space drops a crate.

use avian3d::prelude::*;
use bevy::prelude::*;
use mge_runtime::prelude::*;

const PUSH: f32 = 14.0;

#[derive(Component)]
struct Ball;

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            PhysicsPlugins::default(),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (steer, follow, drop_crate))
        .add_observer(place_ball)
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    commands.insert_resource(ActiveWorld(server.load("demo_world/demo.world.ron")));
    commands.spawn_map("island");
    commands.spawn((Camera3d::default(), Transform::from_xyz(0.0, 60.0, 60.0)));
}

/// The terrain is ready with its map, so heights can be asked for right away.
fn place_ball(
    _ready: On<MapReady>,
    terrain: Terrain,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let ground = terrain.height_at(0.0, 0.0).unwrap_or(0.0);
    commands.spawn((
        Ball,
        Mesh3d(meshes.add(Sphere::new(1.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.9, 0.2, 0.2))),
        Transform::from_xyz(0.0, ground + 3.0, 0.0),
        RigidBody::Dynamic,
        Collider::sphere(1.0),
    ));
}

fn steer(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut ball: Single<&mut LinearVelocity, With<Ball>>,
) {
    let mut push = Vec3::ZERO;
    for (key, direction) in [
        (KeyCode::ArrowUp, Vec3::NEG_Z),
        (KeyCode::ArrowDown, Vec3::Z),
        (KeyCode::ArrowLeft, Vec3::NEG_X),
        (KeyCode::ArrowRight, Vec3::X),
    ] {
        if keys.pressed(key) {
            push += direction;
        }
    }
    ball.0 += push * PUSH * time.delta_secs();
}

fn follow(
    ball: Single<&Transform, (With<Ball>, Without<Camera3d>)>,
    mut camera: Single<&mut Transform, With<Camera3d>>,
) {
    let target = ball.translation + Vec3::new(0.0, 14.0, 24.0);
    camera.translation = camera.translation.lerp(target, 0.1);
    camera.look_at(ball.translation, Vec3::Y);
}

fn drop_crate(
    keys: Res<ButtonInput<KeyCode>>,
    ball: Single<&Transform, With<Ball>>,
    mut commands: Commands,
) {
    if keys.just_pressed(KeyCode::Space) {
        commands.spawn_prefab(
            "crate",
            Transform::from_translation(ball.translation + Vec3::new(0.0, 6.0, -3.0)),
        );
    }
}
