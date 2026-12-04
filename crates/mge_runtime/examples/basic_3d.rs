//! Loads the demo world, spawns its map and drops prefabs into it.
//!
//! Run `cargo run -p mge_runtime --example write_demo_world` once to
//! regenerate the world files.
//!
//! space: spawn a crate, c: spawn a car, arrow keys: drive the cars,
//! tab: switch between the two 3d maps
//!
//! An exported world can be passed as argument, as a path below `assets`:
//! `cargo run -p mge_runtime --example basic_3d --features avian3d -- export/demo.world.bin`

use avian3d::prelude::*;
use bevy::prelude::*;
use mge_runtime::format::CameraDef;
use mge_runtime::prelude::*;

/// Gameplay marker added by the game, not by the editor.
#[derive(Component)]
struct Car;

const MAPS: [&str; 2] = ["level", "arena"];

/// Index into `MAPS` of the map that is open.
#[derive(Resource, Default)]
struct OpenMap(usize);

/// Rigid body of a car, steered with the arrow keys.
#[derive(Component)]
struct Driven;

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            PhysicsPlugins::default(),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .init_resource::<OpenMap>()
        .add_systems(Update, (spawn_on_key, drive, switch_map))
        .add_observer(use_editor_camera)
        .add_observer(make_drivable)
        .add_observer(|ready: On<MapReady>| info!("map {} is ready", ready.entity))
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    let world = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "demo_world/demo.world.ron".into());
    commands.insert_resource(ActiveWorld(server.load(world)));
    commands.spawn_map(MAPS[0]);
}

/// Despawning the root unloads a map with everything it spawned. Prefabs
/// dropped by the player are not part of the map, so they go separately.
fn switch_map(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<OpenMap>,
    roots: Query<
        Entity,
        Or<(
            With<MapRoot>,
            With<PrefabRoot>,
            With<MapByName>,
            With<PrefabByName>,
        )>,
    >,
    parents: Query<(), With<ChildOf>>,
) {
    if !keys.just_pressed(KeyCode::Tab) {
        return;
    }
    for root in &roots {
        if !parents.contains(root) {
            commands.entity(root).despawn();
        }
    }
    open.0 = (open.0 + 1) % MAPS.len();
    commands.spawn_map(MAPS[open.0]);
}

/// Turns the camera placed in the editor into a real one. Depth of field set up
/// in the editor follows by itself, `DofSettings` tunes it.
fn use_editor_camera(
    added: On<Add<MgeCamera>>,
    cameras: Query<&MgeCamera>,
    mut commands: Commands,
) {
    let Ok(camera) = cameras.get(added.entity) else {
        return;
    };
    let projection = match camera.0 {
        CameraDef::Perspective { fov_y } => Projection::Perspective(PerspectiveProjection {
            fov: fov_y,
            ..default()
        }),
        CameraDef::Orthographic { height } => Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                viewport_height: height,
            },
            ..OrthographicProjection::default_3d()
        }),
    };
    commands
        .entity(added.entity)
        .insert((Camera3d::default(), projection));
}

fn spawn_on_key(mut commands: Commands, keys: Res<ButtonInput<KeyCode>>, mut count: Local<u32>) {
    let offset = (*count % 5) as f32 * 1.5 - 3.0;
    if keys.just_pressed(KeyCode::Space) {
        *count += 1;
        commands.spawn_prefab("crate", Transform::from_xyz(offset, 8.0, 2.0));
    }
    if keys.just_pressed(KeyCode::KeyC) {
        *count += 1;
        commands
            .spawn_prefab("car", Transform::from_xyz(offset, 0.0, 6.0))
            .insert(Car);
    }
}

/// The prefab is spawned below the entity we got from `spawn_prefab`, so the
/// rigid body of the car is one of its descendants.
fn make_drivable(
    ready: On<PrefabReady>,
    cars: Query<(), With<Car>>,
    children: Query<&Children>,
    bodies: Query<(), With<MgeRigidBody>>,
    mut commands: Commands,
) {
    if !cars.contains(ready.entity) {
        return;
    }
    for entity in children.iter_descendants(ready.entity) {
        if bodies.contains(entity) {
            commands.entity(entity).insert(Driven);
        }
    }
}

fn drive(
    keys: Res<ButtonInput<KeyCode>>,
    mut cars: Query<(&Transform, &mut LinearVelocity, &mut AngularVelocity), With<Driven>>,
) {
    let axis =
        |positive, negative| f32::from(keys.pressed(positive)) - f32::from(keys.pressed(negative));
    let throttle = axis(KeyCode::ArrowUp, KeyCode::ArrowDown);
    let steering = axis(KeyCode::ArrowLeft, KeyCode::ArrowRight);
    if throttle == 0.0 && steering == 0.0 {
        return;
    }
    for (transform, mut linear, mut angular) in &mut cars {
        let target = transform.forward() * throttle * 8.0;
        linear.x = target.x;
        linear.z = target.z;
        angular.y = steering * 2.0;
    }
}
