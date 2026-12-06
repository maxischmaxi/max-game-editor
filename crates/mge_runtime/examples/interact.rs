//! Three cubes to point at and click.
//!
//! ```text
//! cargo run -p mge_runtime --example interact --features picking
//! ```

use bevy::picking::mesh_picking::MeshPickingCamera;
use bevy::prelude::*;
use mge_runtime::prelude::*;

fn main() {
    App::new()
        .add_plugins((DefaultPlugins, MgePlugin::default()))
        .add_systems(Startup, setup)
        .add_observer(clicked)
        .add_observer(|started: On<HoverStarted>, names: Query<&Name>| {
            if let Ok(name) = names.get(started.entity) {
                info!("over {name}");
            }
        })
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // the camera has to take part in mesh picking
    commands.spawn((
        Camera3d::default(),
        MeshPickingCamera,
        Transform::from_xyz(0.0, 3.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let cube = meshes.add(Cuboid::from_length(1.5));
    let cubes = [
        ("red", Color::srgb(0.8, 0.25, 0.2), 0.0),
        ("green", Color::srgb(0.25, 0.7, 0.3), 0.0),
        // held down it clicks four times a second
        ("blue", Color::srgb(0.2, 0.4, 0.85), 4.0),
    ];
    for (index, (name, color, repeat)) in cubes.into_iter().enumerate() {
        commands.spawn((
            Name::new(name),
            Mesh3d(cube.clone()),
            MeshMaterial3d(materials.add(color)),
            Transform::from_xyz(index as f32 * 2.5 - 2.5, 0.0, 0.0),
            Interactable {
                repeat,
                ..default()
            },
        ));
    }
}

fn clicked(clicked: On<Clicked>, names: Query<&Name>) {
    if let Ok(name) = names.get(clicked.entity) {
        let again = if clicked.repeated { " again" } else { "" };
        info!("clicked {name}{again}");
    }
}
