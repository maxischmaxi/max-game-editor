//! A light volume: the sun falls through a window onto a red floor, the
//! room is lit by what bounces off it instead of by the sky.
//!
//! v switches the light volumes on and off.
//!
//! `--shot file.png` saves a picture once the light was taken in and quits,
//! with `--off` the volume stays off for it. `--lamp` lights the room by a
//! lamp over the floor instead of the sun, `--free` draws without vsync to
//! measure the frames. `--keep file` writes the light once taken in,
//! `--stored file` lights with what was written instead of taking it in.

use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use mge_runtime::MgeLightBake;
use mge_runtime::prelude::*;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|arg| arg == "--shot")
        .and_then(|at| args.get(at + 1).cloned());
    let mut graphics = GraphicsSettings::default();
    graphics.effects.light_volumes = !args.iter().any(|arg| arg == "--off");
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
            MgePlugin {
                graphics,
                ..default()
            },
        ))
        .insert_resource(Shot(shot))
        .insert_resource(Files {
            keep: value(&args, "--keep"),
            stored: value(&args, "--stored"),
        })
        .insert_resource(Lamp(args.iter().any(|arg| arg == "--lamp")))
        .add_systems(Startup, setup)
        .add_systems(Update, (toggle, take))
        .run();
}

#[derive(Resource)]
struct Shot(Option<String>);

/// Where the light is written to and read from.
#[derive(Resource)]
struct Files {
    keep: Option<String>,
    stored: Option<String>,
}

fn value(args: &[String], name: &str) -> Option<String> {
    let at = args.iter().position(|arg| arg == name)?;
    args.get(at + 1).cloned()
}

/// Whether a lamp lights the room instead of the sun.
#[derive(Resource)]
struct Lamp(bool);

/// Half the inside of the room.
const ROOM: Vec3 = Vec3::new(4.0, 2.0, 4.0);
const WALL: f32 = 0.2;

fn setup(
    mut commands: Commands,
    files: Res<Files>,
    mut bakes: ResMut<Assets<MgeLightBake>>,
    lamp: Res<Lamp>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let white = materials.add(StandardMaterial {
        base_color: Color::srgb(0.8, 0.8, 0.8),
        perceptual_roughness: 0.9,
        ..default()
    });
    let red = materials.add(StandardMaterial {
        base_color: Color::srgb(0.85, 0.1, 0.08),
        perceptual_roughness: 0.9,
        ..default()
    });
    let mut slab =
        |commands: &mut Commands, middle: Vec3, size: Vec3, material: &Handle<StandardMaterial>| {
            commands.spawn((
                Mesh3d(meshes.add(Cuboid::from_size(size))),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(middle),
            ));
        };
    let (x, y, z) = (ROOM.x, ROOM.y, ROOM.z);
    // floor and ceiling
    slab(
        &mut commands,
        Vec3::new(0.0, -WALL / 2.0, 0.0),
        Vec3::new(2.0 * x + 2.0 * WALL, WALL, 2.0 * z + 2.0 * WALL),
        &red,
    );
    slab(
        &mut commands,
        Vec3::new(0.0, 2.0 * y + WALL / 2.0, 0.0),
        Vec3::new(2.0 * x + 2.0 * WALL, WALL, 2.0 * z + 2.0 * WALL),
        &white,
    );
    // back, left and front walls
    slab(
        &mut commands,
        Vec3::new(0.0, y, -z - WALL / 2.0),
        Vec3::new(2.0 * x, 2.0 * y, WALL),
        &white,
    );
    slab(
        &mut commands,
        Vec3::new(-x - WALL / 2.0, y, 0.0),
        Vec3::new(WALL, 2.0 * y, 2.0 * z),
        &white,
    );
    slab(
        &mut commands,
        Vec3::new(0.0, y, z + WALL / 2.0),
        Vec3::new(2.0 * x, 2.0 * y, WALL),
        &white,
    );
    // the right wall around a window of 3 by 2 metres
    let wall_x = x + WALL / 2.0;
    slab(
        &mut commands,
        Vec3::new(wall_x, 0.4, 0.0),
        Vec3::new(WALL, 0.8, 2.0 * z),
        &white,
    );
    slab(
        &mut commands,
        Vec3::new(wall_x, 3.4, 0.0),
        Vec3::new(WALL, 1.2, 2.0 * z),
        &white,
    );
    slab(
        &mut commands,
        Vec3::new(wall_x, 1.8, -2.75),
        Vec3::new(WALL, 2.0, 2.5),
        &white,
    );
    slab(
        &mut commands,
        Vec3::new(wall_x, 1.8, 2.75),
        Vec3::new(WALL, 2.0, 2.5),
        &white,
    );
    // the ground outside
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(60.0, 60.0))),
        MeshMaterial3d(white.clone()),
        Transform::from_xyz(0.0, -WALL - 0.01, 0.0),
    ));

    if lamp.0 {
        commands.spawn((
            PointLight {
                intensity: 400_000.0,
                range: 20.0,
                shadow_maps_enabled: true,
                ..default()
            },
            Transform::from_xyz(1.5, 0.6, -1.5),
        ));
    } else {
        commands.spawn((
            DirectionalLight {
                illuminance: 20000.0,
                shadow_maps_enabled: true,
                ..default()
            },
            Transform::from_xyz(10.0, 7.0, 1.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }
    let stored = files.stored.as_ref().map(|file| {
        let bytes = std::fs::read(file).expect("the light file is there");
        let def = <mge_runtime::format::LightBakeDef as mge_runtime::format::Document>::from_bytes(
            &bytes,
        )
        .expect("the light file is read");
        bakes.add(MgeLightBake { def })
    });
    commands.spawn((
        LightVolume::new(mge_runtime::format::LightVolumeDef {
            size: 2.0 * ROOM,
            spacing: 1.0,
            ..default()
        })
        .with_stored(stored),
        Transform::from_translation(Vec3::new(0.0, y, 0.0)),
    ));
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(-3.5, 1.6, 3.5).looking_at(Vec3::new(2.0, 1.2, -2.0), Vec3::Y),
    ));
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut graphics: ResMut<GraphicsSettings>) {
    if keys.just_pressed(KeyCode::KeyV) {
        let on = &mut graphics.effects.light_volumes;
        *on = !*on;
        info!("light volumes {}", if *on { "on" } else { "off" });
    }
}

/// What the example measured so far.
#[derive(Default)]
struct Measure {
    frames: u32,
    seconds: f32,
    /// The frame and second the light was in, once it was.
    done: Option<(u32, f32)>,
    /// The longest frame while the light was taken in.
    longest: f32,
    /// Frames and their seconds while it was taken in, after the first.
    during: (u32, f32),
    /// Seconds of the frames after it, to compare with.
    after: Vec<f32>,
}

fn take(
    mut commands: Commands,
    time: Res<Time>,
    shot: Res<Shot>,
    graphics: Res<GraphicsSettings>,
    files: Res<Files>,
    mut volumes: Query<&mut LightVolume>,
    mut measure: Local<Measure>,
    mut exit: MessageWriter<AppExit>,
) {
    let measure = &mut *measure;
    measure.frames += 1;
    measure.seconds += time.delta_secs();
    let baking = graphics.effects.light_volumes && volumes.iter().any(|volume| volume.is_baking());
    match measure.done {
        None if baking && measure.frames > 2 => {
            measure.longest = measure.longest.max(time.delta_secs());
            if measure.frames > 60 {
                measure.during.0 += 1;
                measure.during.1 += time.delta_secs();
            }
        }
        // the first frames wait for the window and the pipelines
        None if measure.frames > 300 || !baking && measure.frames > 60 => {
            measure.done = Some((measure.frames, measure.seconds));
            info!(
                "light taken in after {} frames, {:.2} s, the longest frame {:.1} ms, {:.2} ms a frame",
                measure.frames,
                measure.seconds,
                measure.longest * 1000.0,
                measure.during.1 * 1000.0 / measure.during.0.max(1) as f32
            );
        }
        None => {}
        Some(_) if measure.after.len() < 1000 => measure.after.push(time.delta_secs()),
        Some(_) => {}
    }
    if let Some(keep) = &files.keep {
        for mut volume in &mut volumes {
            if let Some(bake) = volume.take_fresh() {
                let bytes =
                    mge_runtime::format::Document::to_bytes(&bake).expect("the light is written");
                std::fs::write(keep, bytes).expect("the light file is written");
                info!("the light was kept in {keep}");
            }
        }
    }
    let Some(file) = &shot.0 else {
        // the first frames after it still upload what was taken in
        if measure.after.len() == 1000 && measure.done.is_some() {
            let mean = measure.after[200..].iter().sum::<f32>() / 800.0;
            info!("after it {:.2} ms a frame", mean * 1000.0);
            measure.after.push(0.0);
        }
        return;
    };
    let Some((at, _)) = measure.done else {
        return;
    };
    if measure.frames == at + 20 {
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(file.clone()));
    }
    if measure.frames == at + 30 {
        exit.write(AppExit::Success);
    }
}
