//! Loads the 2d map of the demo world: a tilemap, sprites and 2d physics.
//!
//! Run `cargo run -p mge_runtime --example write_demo_world` once to
//! regenerate the world files.
//!
//! space: drop a box, arrow keys: push the ball

use avian2d::prelude::*;
use bevy::{camera::ScalingMode, prelude::*};
use mge_runtime::format::CameraDef;
use mge_runtime::prelude::*;

/// Gameplay marker added by the game, not by the editor.
#[derive(Component)]
struct Player;

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(ImagePlugin::default_nearest()),
            PhysicsPlugins::default(),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (spawn_on_key, push))
        .add_observer(use_editor_camera)
        .add_observer(find_player)
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    commands.insert_resource(ActiveWorld(server.load("demo_world/demo.world.ron")));
    commands.spawn_map("level_2d");
}

/// Turns the camera placed in the editor into a real one.
fn use_editor_camera(
    added: On<Add<MgeCamera>>,
    cameras: Query<&MgeCamera>,
    mut commands: Commands,
) {
    let Ok(MgeCamera(CameraDef::Orthographic { height })) = cameras.get(added.entity) else {
        return;
    };
    commands.entity(added.entity).insert((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::FixedVertical {
                viewport_height: *height,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));
}

/// Entities are found by the name they have in the editor.
fn find_player(ready: On<MapReady>, names: Query<(Entity, &Name)>, mut commands: Commands) {
    info!("map {} is ready", ready.entity);
    for (entity, name) in &names {
        if name.as_str() == "ball" {
            commands.entity(entity).insert(Player);
        }
    }
}

fn spawn_on_key(mut commands: Commands, keys: Res<ButtonInput<KeyCode>>, mut count: Local<u32>) {
    if keys.just_pressed(KeyCode::Space) {
        *count += 1;
        let x = (*count % 7) as f32 - 3.0;
        commands.spawn_prefab("box_2d", Transform::from_xyz(x, 9.0, 1.0));
    }
}

fn push(keys: Res<ButtonInput<KeyCode>>, mut players: Query<&mut LinearVelocity, With<Player>>) {
    let direction =
        f32::from(keys.pressed(KeyCode::ArrowRight)) - f32::from(keys.pressed(KeyCode::ArrowLeft));
    for mut velocity in &mut players {
        if direction != 0.0 {
            velocity.x = direction * 5.0;
        }
        if keys.just_pressed(KeyCode::ArrowUp) {
            velocity.y = 7.0;
        }
    }
}
