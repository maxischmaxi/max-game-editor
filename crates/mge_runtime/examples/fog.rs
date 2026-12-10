//! Fog that lies low: the fog of the map thins going up, a box of fog of its
//! own fills a hollow, and the sun shines through both between the pillars.
//!
//! f switches the fog off and on.
//!
//! `--shot file.png` saves a picture after a moment and quits. `--even`
//! makes the fog of the map as thick everywhere, `--no-box` leaves the box
//! of fog out, `--clear` the fog of the map.

use bevy::camera::Hdr;
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use mge_format::{FogVolumeDef, LookDef, MapKind, MapSettings, Rgba, VolumetricFogDef};
use mge_runtime::MapInfo;
use mge_runtime::prelude::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let shot = args
        .iter()
        .position(|arg| arg == "--shot")
        .and_then(|at| args.get(at + 1).cloned());
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            MgePlugin::default(),
        ))
        .insert_resource(Shot(shot))
        .insert_resource(Setup {
            even: has("--even"),
            boxed: !has("--no-box"),
            clear: has("--clear"),
        })
        .add_systems(Startup, setup)
        .add_systems(Update, (toggle, take))
        .run();
}

#[derive(Resource)]
struct Shot(Option<String>);

#[derive(Resource)]
struct Setup {
    even: bool,
    boxed: bool,
    clear: bool,
}

fn setup(
    mut commands: Commands,
    setup: Res<Setup>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let ground = materials.add(StandardMaterial {
        base_color: Color::srgb(0.35, 0.4, 0.3),
        perceptual_roughness: 0.95,
        ..default()
    });
    let stone = materials.add(StandardMaterial {
        base_color: Color::srgb(0.6, 0.58, 0.55),
        perceptual_roughness: 0.8,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(400.0, 400.0))),
        MeshMaterial3d(ground),
        Transform::default(),
    ));
    // a hollow the box of fog lies in, with a rim around it
    let rim = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
    for (x, z, w, d) in [
        (0.0, -12.0, 26.0, 2.0),
        (-12.0, 0.0, 2.0, 22.0),
        (12.0, 0.0, 2.0, 22.0),
    ] {
        commands.spawn((
            Mesh3d(rim.clone()),
            MeshMaterial3d(stone.clone()),
            Transform::from_xyz(x, 0.6, z - 6.0).with_scale(Vec3::new(w, 1.2, d)),
        ));
    }
    let pillar = meshes.add(Cuboid::new(1.2, 14.0, 1.2));
    for row in 0..6 {
        for side in [-1.0, 1.0] {
            commands.spawn((
                Mesh3d(pillar.clone()),
                MeshMaterial3d(stone.clone()),
                Transform::from_xyz(side * 18.0, 7.0, -row as f32 * 8.0),
            ));
        }
    }
    commands.spawn((
        DirectionalLight {
            illuminance: 15000.0,
            shadow_maps_enabled: true,
            color: Color::srgb(1.0, 0.92, 0.8),
            ..default()
        },
        Transform::from_xyz(-30.0, 14.0, -10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let fog = VolumetricFogDef {
        color: Rgba([0.8, 0.85, 0.9, 1.0]),
        density: 0.02,
        ambient: 0.2,
        reach: 120.0,
        falloff: if setup.even { 0.0 } else { 0.3 },
        floor: 0.0,
        ..default()
    };
    commands.spawn(MapInfo {
        kind: MapKind::D3,
        settings: MapSettings {
            look: LookDef {
                volumetric_fog: (!setup.clear).then_some(fog),
                ..default()
            },
            ..default()
        },
    });
    if setup.boxed {
        commands.spawn((
            Name::new("Hollow"),
            MgeFogVolume::new(FogVolumeDef {
                size: Vec3::new(22.0, 5.0, 20.0),
                color: Rgba([1.0, 0.95, 0.85, 1.0]),
                density: 0.3,
                falloff: 0.6,
                edge: 0.6,
                ..default()
            }),
            // the box is centred on its entity, its bottom on the ground
            Transform::from_xyz(0.0, 2.5, -6.0),
        ));
    }
    commands.spawn((
        Camera3d::default(),
        Hdr,
        Transform::from_xyz(0.0, 4.0, 24.0).looking_at(Vec3::new(0.0, 3.0, -20.0), Vec3::Y),
    ));
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut settings: ResMut<GraphicsSettings>) {
    if keys.just_pressed(KeyCode::KeyF) {
        let on = &mut settings.effects.volumetric_fog;
        *on = !*on;
        info!("fog {}", if *on { "on" } else { "off" });
    }
}

fn take(
    mut commands: Commands,
    shot: Res<Shot>,
    mut frames: Local<u32>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(file) = &shot.0 else {
        return;
    };
    *frames += 1;
    if *frames == 90 {
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(file.clone()));
    }
    if *frames == 100 {
        exit.write(AppExit::Success);
    }
}
