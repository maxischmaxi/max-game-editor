//! A ball falls through a zone, which says when it enters and leaves.
//!
//! ```text
//! cargo run -p mge_runtime --example trigger --features avian3d
//! ```

use avian3d::prelude::*;
use bevy::prelude::*;
use mge_runtime::prelude::*;

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins,
            PhysicsPlugins::default(),
            MgePlugin::default(),
        ))
        .add_systems(Startup, setup)
        .add_observer(|entered: On<Entered>, zones: Query<&Trigger>| {
            if let Ok(zone) = zones.get(entered.entity) {
                info!("{} entered {}", entered.other, zone.name);
            }
        })
        .add_observer(|left: On<Left>, zones: Query<&Trigger>| {
            if let Ok(zone) = zones.get(left.entity) {
                info!("{} left {}", left.other, zone.name);
            }
        })
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 4.0, 14.0).looking_at(Vec3::Y * 4.0, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    // the zone: a trigger with a sensor collider on a body that stays put
    let zone = Cuboid::new(4.0, 2.0, 4.0);
    commands.spawn((
        Trigger {
            name: "zone".into(),
            ..default()
        },
        RigidBody::Static,
        Collider::cuboid(4.0, 2.0, 4.0),
        Sensor,
        Mesh3d(meshes.add(zone)),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 0.6, 0.2, 0.25),
            alpha_mode: AlphaMode::Blend,
            ..default()
        })),
        Transform::from_xyz(0.0, 4.0, 0.0),
    ));
    commands.spawn((
        Name::new("ball"),
        RigidBody::Dynamic,
        Collider::sphere(0.4),
        Mesh3d(meshes.add(Sphere::new(0.4))),
        MeshMaterial3d(materials.add(Color::srgb(0.9, 0.35, 0.2))),
        Transform::from_xyz(0.0, 9.0, 0.0),
    ));
}
