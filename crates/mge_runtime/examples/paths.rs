//! Boxes ride along two paths: around a closed round one, and there
//! and back on a straight one.
//!
//! ```text
//! cargo run -p mge_runtime --example paths
//! ```

use bevy::prelude::*;
use mge_runtime::prelude::*;

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, MgePlugin::default()))
        .add_systems(Startup, setup)
        .add_observer(|passed: On<PathPointPassed>| {
            info!("{} passed point {}", passed.entity, passed.point);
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
        Transform::from_xyz(0.0, 12.0, 14.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(24.0, 24.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.25, 0.3, 0.25))),
    ));

    let round = PathDef {
        points: vec![
            Vec3::new(-6.0, 0.5, -4.0),
            Vec3::new(6.0, 0.5, -4.0),
            Vec3::new(7.0, 2.5, 3.0),
            Vec3::new(-5.0, 0.5, 5.0),
        ],
        closed: true,
        ..default()
    };
    let straight = PathDef {
        points: vec![Vec3::new(-8.0, 0.5, 0.0), Vec3::new(8.0, 0.5, 0.0)],
        curve: PathCurve::Straight,
        ..default()
    };
    let cart = meshes.add(Cuboid::new(0.6, 0.6, 1.2));
    let paint = materials.add(Color::srgb(0.9, 0.55, 0.2));
    let round = commands.spawn(Path::new(round)).id();
    // three carts a third of the way apart
    for start in [0.0, 1.0 / 3.0, 2.0 / 3.0] {
        let def = PathFollowerDef {
            speed: 4.0,
            start,
            align: PathAlign::Full,
            ..default()
        };
        commands.spawn((
            PathFollower::new(round, def),
            Mesh3d(cart.clone()),
            MeshMaterial3d(paint.clone()),
        ));
    }
    let straight = commands.spawn(Path::new(straight)).id();
    let def = PathFollowerDef {
        speed: 3.0,
        end: PathEnd::PingPong,
        ..default()
    };
    commands.spawn((
        PathFollower::new(straight, def),
        Mesh3d(cart),
        MeshMaterial3d(paint),
    ));
}
