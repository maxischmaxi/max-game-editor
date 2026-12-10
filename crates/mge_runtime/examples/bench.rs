//! Measures how fast a world runs in a game, without the editor.
//!
//! `cargo run --release -p mge_runtime --example bench --features bench,avian3d --
//! <world file> [map] --bench <result file>`, the options are those of
//! `BenchConfig::from_args`.

use std::path::PathBuf;

use bevy::prelude::*;
use bevy::winit::WinitSettings;
use mge_runtime::bench::{BenchCamera, BenchConfig, BenchPlugin};
use mge_runtime::prelude::*;

#[derive(Resource)]
struct Open {
    world: String,
    map: Option<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(config) = BenchConfig::from_args(&args, "example") else {
        eprintln!("usage: bench <world file> [map] --bench <result file>");
        std::process::exit(2);
    };
    let Some(path) = args.get(1).map(PathBuf::from) else {
        eprintln!("no world file given");
        std::process::exit(2);
    };
    let path = path.canonicalize().unwrap_or(path);
    let root = path
        .parent()
        .map(|root| root.to_string_lossy().into_owned());
    let world = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let map = args.get(2).filter(|arg| !arg.starts_with("--")).cloned();

    let mut app = App::new();
    app.add_plugins((
        DefaultPlugins
            .set(AssetPlugin {
                file_path: root.unwrap_or_else(|| ".".into()),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: Some(config.window(Window {
                    title: "bench".into(),
                    ..default()
                })),
                ..default()
            })
            .set(mge_runtime::render_plugin()),
        MgePlugin::default(),
    ));
    #[cfg(feature = "avian3d")]
    if !config.has("no_physics") {
        app.add_plugins(avian3d::prelude::PhysicsPlugins::default());
    }
    // keeps measuring while another window has the focus
    app.insert_resource(WinitSettings::continuous())
        .insert_resource(Open { world, map })
        .add_plugins(BenchPlugin(config))
        .add_systems(Startup, (setup, crowd))
        .add_systems(Update, (open, fly))
        .add_observer(|shifted: On<OriginShifted>, origin: Res<WorldOrigin>| {
            info!(
                "the scene moved back by {}, the origin is at {}",
                shifted.by,
                origin.offset()
            );
        })
        .run();
}

fn setup(
    mut commands: Commands,
    server: Res<AssetServer>,
    open: Res<Open>,
    config: Res<BenchConfig>,
) {
    commands.insert_resource(ActiveWorld(server.load(open.world.clone())));
    let transform = config
        .view
        .map(|view| view.transform())
        .unwrap_or_else(|| Transform::from_xyz(0.0, 12.0, 30.0).looking_at(Vec3::ZERO, Vec3::Y));
    commands.spawn((Camera3d::default(), transform));
}

/// Moves the camera along the path of the run. The path is in the world of
/// the map, the camera in the scene, which a map with an origin distance
/// moves back now and then.
fn fly(
    view: Res<BenchCamera>,
    origin: Res<WorldOrigin>,
    mut cameras: Query<&mut Transform, With<Camera3d>>,
) {
    let Some(view) = view.0.filter(|_| view.is_changed() || origin.is_changed()) else {
        return;
    };
    let mut place = view.transform();
    place.translation = origin.to_scene(place.translation.as_dvec3());
    for mut transform in &mut cameras {
        *transform = place;
    }
}

/// The toggle `crowd=<n>` fills the map with that many objects of 48
/// different meshes, to see how settings behave in a busy scene.
fn crowd(
    mut commands: Commands,
    config: Res<BenchConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(count) = config
        .toggles
        .iter()
        .find_map(|toggle| toggle.strip_prefix("crowd=")?.parse::<usize>().ok())
    else {
        return;
    };
    let shapes: Vec<Handle<Mesh>> = (0..48)
        .map(|index| {
            let size = 0.3 + (index % 8) as f32 * 0.08;
            match index % 3 {
                0 => meshes.add(Cuboid::new(size, size * 1.5, size)),
                1 => meshes.add(Sphere::new(size * 0.6).mesh().ico(2).unwrap()),
                _ => meshes.add(Cylinder::new(size * 0.4, size * 1.8)),
            }
        })
        .collect();
    let colors: Vec<Handle<StandardMaterial>> = (0..8)
        .map(|index| materials.add(Color::hsl(index as f32 * 45.0, 0.6, 0.5)))
        .collect();
    let side = (count as f32).sqrt().ceil() as usize;
    let spacing = 120.0 / side as f32;
    for index in 0..count {
        let x = (index % side) as f32 * spacing - 60.0;
        let z = (index / side) as f32 * spacing - 60.0;
        commands.spawn((
            Mesh3d(shapes[index % shapes.len()].clone()),
            MeshMaterial3d(colors[(index / 7) % colors.len()].clone()),
            Transform::from_xyz(x, 6.0 + (index % 5) as f32, z),
        ));
    }
}

/// Spawns the named map, or the one the world starts with.
fn open(
    mut commands: Commands,
    active: Res<ActiveWorld>,
    worlds: Res<Assets<MgeWorld>>,
    open: Res<Open>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let Some(world) = worlds.get(&active.0) else {
        return;
    };
    let name = open
        .map
        .clone()
        .or_else(|| world.def.default_map.clone())
        .or_else(|| world.def.maps.first().map(|map| map.name.clone()));
    match name {
        Some(name) => {
            commands.spawn_map(name);
        }
        None => error!("the world has no map"),
    }
    *done = true;
}
