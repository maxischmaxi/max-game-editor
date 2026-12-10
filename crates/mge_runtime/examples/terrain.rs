//! Walks a ball over an island made with the terrain tools.
//!
//! Run `write_demo_world` first. Arrow keys push the ball, space drops a crate.
//!
//! `--shot file.png` saves a picture once the grass has grown and quits,
//! with `--bare` no ground cover grows for it, with `--low` the camera
//! looks over the grass from close by, `--free` draws without vsync and
//! tells what a frame took after the grass has grown.

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use mge_runtime::prelude::*;

const PUSH: f32 = 14.0;

#[derive(Component)]
struct Ball;

#[derive(Resource)]
struct Shot(Option<String>);

/// Where the camera stays from the ball.
#[derive(Resource)]
struct Follow(Vec3, Vec3);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|arg| arg == "--shot")
        .and_then(|at| args.get(at + 1).cloned());
    let mut graphics = GraphicsSettings::default();
    if args.iter().any(|arg| arg == "--bare") {
        graphics.effects.ground_cover = 0.0;
    }
    App::new()
        .add_plugins((
            DefaultPlugins
                .set(mge_runtime::render_plugin())
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        present_mode: match args.iter().any(|arg| arg == "--free") {
                            true => bevy::window::PresentMode::AutoNoVsync,
                            false => bevy::window::PresentMode::AutoVsync,
                        },
                        ..default()
                    }),
                    ..default()
                }),
            PhysicsPlugins::default(),
            MgePlugin {
                graphics,
                ..default()
            },
        ))
        .insert_resource(Shot(shot))
        .insert_resource(if args.iter().any(|arg| arg == "--low") {
            Follow(Vec3::new(-6.0, 2.2, -26.0), Vec3::new(-6.0, 0.0, -40.0))
        } else {
            Follow(Vec3::new(0.0, 14.0, 24.0), Vec3::ZERO)
        })
        .add_systems(Startup, setup)
        .add_systems(Update, (steer, follow, drop_crate, take))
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
    follow: Res<Follow>,
    terrain: Terrain,
) {
    let mut target = ball.translation + follow.0;
    // never below the ground
    if let Some(ground) = terrain.height_at(target.x, target.z) {
        target.y = target.y.max(ground + follow.0.y.min(2.0));
    }
    camera.translation = camera.translation.lerp(target, 0.1);
    let mut look = ball.translation + follow.1;
    if let Some(ground) = terrain.height_at(look.x, look.z) {
        look.y = look.y.max(ground);
    }
    camera.look_at(look, Vec3::Y);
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

/// Once nothing grows any more, a picture is taken.
fn take(
    mut commands: Commands,
    shot: Res<Shot>,
    covers: Query<&mge_runtime::terrain::TerrainCover>,
    mut frames: Local<u32>,
    mut ready: Local<Option<u32>>,
    mut after: Local<Vec<f32>>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(file) = &shot.0 else {
        return;
    };
    *frames += 1;
    let grown = covers.iter().all(|cover| cover.growing() == 0);
    if ready.is_none() && (grown && *frames > 240 || *frames > 3000) {
        let chunks: usize = covers.iter().map(|cover| cover.grown()).sum();
        info!(
            "{chunks} chunks of ground cover grown after {} frames",
            *frames
        );
        *ready = Some(*frames);
    }
    let Some(at) = *ready else {
        return;
    };
    if *frames > at + 20 && *frames <= at + 320 {
        after.push(time.delta_secs() * 1000.0);
    }
    if *frames == at + 320 {
        after.sort_by(f32::total_cmp);
        let mean = after.iter().sum::<f32>() / after.len() as f32;
        info!(
            "after growing: {mean:.2} ms a frame, median {:.2} ms",
            after[after.len() / 2]
        );
    }
    if *frames == at + 320 {
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(file.clone()));
    }
    if *frames == at + 330 {
        exit.write(AppExit::Success);
    }
}
