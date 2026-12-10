//! Clouds drifting over a field: their shadows run over the ground, they hide
//! the sun and grey the light of the sky, and at night the stars show between
//! them.
//!
//! 1 to 7 blend to the clouds of a preset over five seconds, 0 back to those
//! of the map. n and m turn the clock, space stops it. o swaps the clouds of
//! the sky for clouds of the game: simple puffs placed where the sky would
//! draw its own, the way a game would put real volumes in.
//!
//! `--shot file.png` saves a picture after a moment and quits, `--preset
//! name`, `--hour h` and `--own` set it up beforehand.

use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use mge_format::{CloudPreset, CloudsDef, SkyDef};
use mge_runtime::prelude::*;
use mge_runtime::{CloudWeather, MapSky, SkyClouds, TimeOfDay};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|at| args.get(at + 1).cloned())
    };
    let preset = value("--preset")
        .and_then(|name| CloudPreset::from_name(&name))
        .unwrap_or(CloudPreset::Scattered);
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            MgePlugin::default(),
        ))
        .insert_resource(Setup {
            shot: value("--shot"),
            preset,
            hour: value("--hour")
                .and_then(|hour| hour.parse().ok())
                .unwrap_or(10.0),
            own: args.iter().any(|arg| arg == "--own"),
            top: args.iter().any(|arg| arg == "--top"),
        })
        .add_systems(Startup, setup)
        // after the map set its own starting hour
        .add_systems(
            PostStartup,
            |setup: Res<Setup>, mut clock: ResMut<TimeOfDay>| {
                clock.hour = setup.hour;
                clock.paused = true;
            },
        )
        .add_systems(Update, (keys, own_clouds, take))
        .run();
}

#[derive(Resource)]
struct Setup {
    shot: Option<String>,
    preset: CloudPreset,
    hour: f32,
    own: bool,
    top: bool,
}

/// A puff of the clouds of the game.
#[derive(Component)]
struct Puff(Vec2);

/// How high the clouds of the game float and how far apart their puffs are.
const PUFF_HEIGHT: f32 = 140.0;
const PUFF_SPACING: f32 = 24.0;
const PUFFS: i32 = 16;

fn setup(
    mut commands: Commands,
    setup: Res<Setup>,
    mut clouds: ResMut<SkyClouds>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let field = materials.add(StandardMaterial {
        base_color: Color::srgb(0.32, 0.45, 0.2),
        perceptual_roughness: 0.95,
        ..default()
    });
    let stone = materials.add(StandardMaterial {
        base_color: Color::srgb(0.7, 0.68, 0.64),
        perceptual_roughness: 0.8,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(1200.0, 1200.0))),
        MeshMaterial3d(field),
    ));
    let block = meshes.add(Cuboid::new(4.0, 8.0, 4.0));
    for i in 0..9 {
        let angle = i as f32 * 0.7;
        commands.spawn((
            Mesh3d(block.clone()),
            MeshMaterial3d(stone.clone()),
            Transform::from_xyz(
                angle.cos() * (20.0 + i as f32 * 6.0),
                4.0,
                -30.0 - i as f32 * 12.0,
            ),
        ));
    }

    let sky = SkyDef {
        clouds: (setup.preset != CloudPreset::Clear).then(|| CloudsDef::preset(setup.preset)),
        ..default()
    };
    commands.spawn((
        Name::new("Map"),
        MapSky(sky),
        Transform::default(),
        Visibility::default(),
    ));
    clouds.draw_in_sky = !setup.own;

    // the clouds of the game, hidden while the sky draws its own
    let puff = meshes.add(Sphere::new(1.0).mesh().ico(3).unwrap());
    let white = materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.95, 0.97),
        perceptual_roughness: 1.0,
        ..default()
    });
    for x in -PUFFS..PUFFS {
        for z in -PUFFS..PUFFS {
            let at = Vec2::new(x as f32, z as f32) * PUFF_SPACING;
            commands.spawn((
                Puff(at),
                Mesh3d(puff.clone()),
                MeshMaterial3d(white.clone()),
                Transform::from_xyz(at.x, PUFF_HEIGHT, at.y),
                Visibility::Hidden,
            ));
        }
    }

    commands.spawn((
        Camera3d::default(),
        if setup.top {
            Transform::from_xyz(0.0, 120.0, 60.0).looking_at(Vec3::new(0.0, 0.0, -40.0), Vec3::Y)
        } else {
            Transform::from_xyz(0.0, 6.0, 30.0).looking_at(Vec3::new(0.0, 20.0, -60.0), Vec3::Y)
        },
    ));
}

fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut weather: ResMut<CloudWeather>,
    mut clouds: ResMut<SkyClouds>,
    mut clock: ResMut<TimeOfDay>,
    time: Res<Time>,
) {
    let presets = [
        (KeyCode::Digit1, CloudPreset::Clear),
        (KeyCode::Digit2, CloudPreset::Fair),
        (KeyCode::Digit3, CloudPreset::Scattered),
        (KeyCode::Digit4, CloudPreset::Broken),
        (KeyCode::Digit5, CloudPreset::Overcast),
        (KeyCode::Digit6, CloudPreset::Storm),
        (KeyCode::Digit7, CloudPreset::Cirrus),
    ];
    for (key, preset) in presets {
        if keys.just_pressed(key) {
            info!("blending to {}", preset.name());
            weather.blend_to_preset(preset, 5.0);
        }
    }
    if keys.just_pressed(KeyCode::Digit0) {
        weather.back_to_map(5.0);
    }
    if keys.just_pressed(KeyCode::KeyO) {
        clouds.draw_in_sky = !clouds.draw_in_sky;
    }
    if keys.just_pressed(KeyCode::Space) {
        clock.paused = !clock.paused;
    }
    let turn = time.delta_secs() * 2.0;
    if keys.pressed(KeyCode::KeyN) {
        clock.hour = (clock.hour - turn).rem_euclid(24.0);
    }
    if keys.pressed(KeyCode::KeyM) {
        clock.hour = (clock.hour + turn).rem_euclid(24.0);
    }
}

/// Clouds of the game: where the sky would draw a cloud above a puff, the
/// puff swells. Real volumes would read the same numbers.
fn own_clouds(clouds: Res<SkyClouds>, mut puffs: Query<(&Puff, &mut Transform, &mut Visibility)>) {
    for (puff, mut transform, mut visibility) in &mut puffs {
        let ray = Vec3::new(puff.0.x, PUFF_HEIGHT, puff.0.y).normalize();
        let cover = if clouds.draw_in_sky {
            0.0
        } else {
            clouds.cover_at(ray)
        };
        let shown = cover > 0.05;
        let wanted = if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
        transform.scale = Vec3::new(1.4, 0.7, 1.4) * PUFF_SPACING * 0.6 * cover;
    }
}

fn take(
    mut commands: Commands,
    setup: Res<Setup>,
    mut frames: Local<u32>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(file) = &setup.shot else {
        return;
    };
    *frames += 1;
    if *frames == 120 {
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(file.clone()));
    }
    if *frames == 130 {
        exit.write(AppExit::Success);
    }
}
