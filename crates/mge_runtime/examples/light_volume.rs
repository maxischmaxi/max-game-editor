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
//! `--wall` parts the room by a thin wall, the half without the window has
//! to stay dark; with the feature `avian3d` the walls have colliders, which
//! the volume looks for walls with. `--move` lets the lamp circle the room
//! and makes the volume live, it follows the lamp a few points a frame.
//! `--measure` logs what a frame costs once the light is in and quits,
//! `--size 1920x1080` sets the size of the window for it.
//! `--solari`, with the feature `solari`, lights the room by bevy_solari's
//! ray tracing instead of the volume, to compare; it needs ray queries.
//! `--measure` logs what a frame after it costs on the cpu and the gpu,
//! which a window that is not seen does not hold back, and quits.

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
    if let Some(points) = value(&args, "--live").and_then(|n| n.parse().ok()) {
        graphics.effects.live_light = points;
    }
    let solari = args.iter().any(|arg| arg == "--solari");
    #[allow(unused_mut)]
    let mut render = mge_runtime::render_plugin();
    #[cfg(feature = "solari")]
    if solari {
        use bevy::render::settings::RenderCreation;
        if let RenderCreation::Automatic(settings) = &mut render.render_creation {
            settings.features |= bevy::solari::SolariPlugins::required_wgpu_features();
        }
        graphics.effects.light_volumes = false;
        graphics.anti_aliasing = mge_runtime::AntiAliasing::Off;
    }
    let mut app = App::new();
    app.add_plugins((
        DefaultPlugins.set(render).set(WindowPlugin {
            primary_window: Some(Window {
                resolution: value(&args, "--size")
                    .and_then(|size| {
                        let (width, height) = size.split_once('x')?;
                        Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?))
                    })
                    .map_or_else(default, |(width, height)| {
                        bevy::window::WindowResolution::new(width, height)
                            .with_scale_factor_override(1.0)
                    }),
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
    .insert_resource(Lamp(
        args.iter().any(|arg| arg == "--lamp" || arg == "--move"),
    ))
    .insert_resource(Moving(args.iter().any(|arg| arg == "--move")))
    .insert_resource(Live(
        args.iter().any(|arg| arg == "--move") || value(&args, "--live").is_some(),
    ))
    .insert_resource(Parted(args.iter().any(|arg| arg == "--wall")))
    .insert_resource(Solari(solari))
    .add_systems(Startup, setup)
    .add_systems(Update, (toggle, take, circle));
    #[cfg(feature = "solari")]
    if solari {
        app.add_plugins(bevy::solari::SolariPlugins)
            .add_systems(Update, traced);
    }
    #[cfg(not(feature = "solari"))]
    if solari {
        panic!("--solari needs the feature solari");
    }
    if args.iter().any(|arg| arg == "--fps") {
        app.add_plugins((
            bevy::diagnostic::FrameTimeDiagnosticsPlugin::default(),
            bevy::diagnostic::LogDiagnosticsPlugin::default(),
        ));
    }
    if args.iter().any(|arg| arg == "--measure") {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin)
            .insert_resource(Main::default())
            .add_systems(First, |mut main: ResMut<Main>| {
                main.began = Some(std::time::Instant::now())
            })
            .add_systems(Last, |mut main: ResMut<Main>| {
                main.last = main
                    .began
                    .map_or(0.0, |began| began.elapsed().as_secs_f32())
            })
            .add_systems(PostUpdate, report);
        use bevy::render::{Render, RenderApp, RenderSystems};
        app.sub_app_mut(RenderApp).add_systems(
            Render,
            (
                (|| *RENDER_BEGAN.lock().unwrap() = Some(std::time::Instant::now()))
                    .in_set(RenderSystems::ExtractCommands),
                (|| {
                    if let Some(began) = RENDER_BEGAN.lock().unwrap().take() {
                        let nanos = began.elapsed().as_nanos() as u64;
                        RENDER_NANOS.fetch_add(nanos, std::sync::atomic::Ordering::Relaxed);
                    }
                })
                .in_set(RenderSystems::PostCleanup),
            ),
        );
    }
    #[cfg(feature = "avian3d")]
    app.add_plugins(avian3d::prelude::PhysicsPlugins::default());
    app.run();
}

/// When the render schedule of this frame began, and how long all of them
/// took, in nanoseconds.
static RENDER_BEGAN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
static RENDER_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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

/// Whether the lamp circles the room and the volume is live.
#[derive(Resource)]
struct Moving(bool);

/// Whether the volume is live, with the lamp circling or not.
#[derive(Resource)]
struct Live(bool);

/// The lamp that circles.
#[derive(Component)]
struct Circling;

/// Whether bevy_solari lights the room.
#[derive(Resource)]
struct Solari(bool);

/// Gives every mesh the attributes ray tracing needs and puts it in the
/// scene of the rays.
#[cfg(feature = "solari")]
fn traced(
    mut commands: Commands,
    added: Query<(Entity, &Mesh3d), Added<Mesh3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    for (entity, mesh) in &added {
        let Some(mut asset) = meshes.get_mut(&mesh.0) else {
            continue;
        };
        if !asset.contains_attribute(Mesh::ATTRIBUTE_TANGENT) {
            let _ = asset.generate_tangents();
        }
        if let Some(bevy::mesh::Indices::U16(indices)) = asset.indices() {
            let wide = indices.iter().map(|&index| index as u32).collect();
            asset.insert_indices(bevy::mesh::Indices::U32(wide));
        }
        commands
            .entity(entity)
            .insert(bevy::solari::prelude::RaytracingMesh3d(mesh.0.clone()));
    }
}

/// Whether a thin wall parts the room.
#[derive(Resource)]
struct Parted(bool);

/// Half the inside of the room.
const ROOM: Vec3 = Vec3::new(4.0, 2.0, 4.0);
const WALL: f32 = 0.2;

fn setup(
    mut commands: Commands,
    files: Res<Files>,
    mut bakes: ResMut<Assets<MgeLightBake>>,
    lamp: Res<Lamp>,
    parted: Res<Parted>,
    moving: Res<Moving>,
    live: Res<Live>,
    solari: Res<Solari>,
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
            let _slab = commands.spawn((
                Mesh3d(meshes.add(Cuboid::from_size(size))),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(middle),
            ));
            #[cfg(feature = "avian3d")]
            {
                let mut slab = _slab;
                slab.insert((
                    avian3d::prelude::RigidBody::Static,
                    avian3d::prelude::Collider::cuboid(size.x, size.y, size.z),
                ));
            }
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
    if parted.0 {
        // a tenth of a metre, thinner than the points lie apart
        slab(
            &mut commands,
            Vec3::new(1.0, y, 0.0),
            Vec3::new(0.1, 2.0 * y, 2.0 * z),
            &white,
        );
    }
    // the ground outside
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(60.0, 60.0))),
        MeshMaterial3d(white.clone()),
        Transform::from_xyz(0.0, -WALL - 0.01, 0.0),
    ));

    if lamp.0 {
        let mut lamp = commands.spawn((
            PointLight {
                intensity: 400_000.0,
                range: 20.0,
                shadow_maps_enabled: true,
                ..default()
            },
            Transform::from_xyz(1.5, 0.6, -1.5),
        ));
        if moving.0 {
            lamp.insert(Circling);
        }
    } else {
        commands.spawn((
            DirectionalLight {
                illuminance: 20000.0,
                // bevy_solari casts its own shadows by rays
                shadow_maps_enabled: !solari.0,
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
            live: live.0,
            ..default()
        })
        .with_stored(stored),
        Transform::from_translation(Vec3::new(0.0, y, 0.0)),
    ));
    let camera = match parted.0 {
        // in the dark half, looking at the floor along the wall
        true => Transform::from_xyz(-3.5, 3.2, 3.5).looking_at(Vec3::new(0.8, 0.0, -1.5), Vec3::Y),
        false => Transform::from_xyz(-3.5, 1.6, 3.5).looking_at(Vec3::new(2.0, 1.2, -2.0), Vec3::Y),
    };
    let mut camera = commands.spawn((Camera3d::default(), camera));
    #[cfg(feature = "solari")]
    if solari.0 {
        use bevy::render::render_resource::TextureUsages;
        camera.insert((
            bevy::solari::prelude::SolariLighting {
                restir: std::env::args().any(|arg| arg == "--restir"),
                ..default()
            },
            bevy::camera::CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING),
            Msaa::Off,
        ));
    }
    let _ = &mut camera;
}

/// Takes the lamp around the room, once in eight seconds.
fn circle(time: Res<Time>, mut lamps: Query<&mut Transform, With<Circling>>) {
    let angle = time.elapsed_secs() * std::f32::consts::TAU / 8.0;
    for mut lamp in &mut lamps {
        lamp.translation = Vec3::new(2.5 * angle.cos(), 0.6, 2.5 * angle.sin());
    }
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut graphics: ResMut<GraphicsSettings>) {
    if keys.just_pressed(KeyCode::KeyV) {
        let on = &mut graphics.effects.light_volumes;
        *on = !*on;
        info!("light volumes {}", if *on { "on" } else { "off" });
    }
}

/// What the example measured so far.
/// How long the main schedule took in the last frame.
#[derive(Resource, Default)]
struct Main {
    began: Option<std::time::Instant>,
    last: f32,
}

/// The main schedule of the frames after the light was in, summed by
/// [`report`].
#[derive(Default)]
struct Costs {
    frames: u32,
    main: f32,
    /// What the render schedules had taken when measuring began.
    render: u64,
    began: Option<std::time::Instant>,
}

/// What a span costs a second: a span is measured once per view, the
/// capture cameras are views too, so the sum over the time its kept
/// measurements cover.
fn per_second(diagnostic: &bevy::diagnostic::Diagnostic) -> f64 {
    let mut measurements = diagnostic.measurements();
    let Some(first) = measurements.next() else {
        return 0.0;
    };
    let (mut sum, mut last) = (0.0, first.time);
    for measurement in measurements {
        sum += measurement.value;
        last = measurement.time;
    }
    let seconds = (last - first.time).as_secs_f64();
    if seconds > 0.0 { sum / seconds } else { 0.0 }
}

/// Logs the mean main schedule and what the passes drawn take on the cpu
/// and the gpu a frame over the frames 200 to 1000 after the light was in,
/// and quits.
fn report(
    main: Res<Main>,
    time: Res<Time>,
    solari: Res<Solari>,
    diagnostics: Res<bevy::diagnostic::DiagnosticsStore>,
    windows: Query<&Window>,
    volumes: Query<&LightVolume>,
    mut after: Local<u32>,
    mut costs: Local<Costs>,
    mut exit: MessageWriter<AppExit>,
) {
    // the rays start once their pipelines are built, that takes seconds
    let restir = std::env::args().any(|arg| arg == "--restir");
    let traced = diagnostics
        .get(&bevy::diagnostic::DiagnosticPath::new(
            "render/solari_lighting/lighting/elapsed_gpu",
        ))
        .and_then(|diagnostic| diagnostic.measurements().last())
        .is_some_and(|last| last.time.elapsed().as_secs_f32() < 0.1);
    let waiting = match solari.0 {
        // the pipelines of restir take longer still and the rays without
        // them run meanwhile
        true => !traced || time.elapsed_secs() < if restir { 60.0 } else { 3.0 },
        false => volumes.iter().any(|volume| volume.is_baking()),
    };
    if waiting && *after == 0 {
        return;
    }
    *after += 1;
    if *after < 200 {
        return;
    }
    if costs.began.is_none() {
        costs.began = Some(std::time::Instant::now());
        costs.render = RENDER_NANOS.load(std::sync::atomic::Ordering::Relaxed);
    }
    costs.frames += 1;
    costs.main += main.last;
    if costs.frames < 800 {
        return;
    }
    let frame = costs
        .began
        .map_or(0.0, |began| began.elapsed().as_secs_f64())
        / 800.0;
    let (mut cpu, mut gpu, mut rays) = (0.0, 0.0, 0.0);
    for diagnostic in diagnostics.iter() {
        let Some(pass) = diagnostic.path().as_str().strip_prefix("render/") else {
            continue;
        };
        // the spans of bevy_solari stand on their own a level deeper
        if pass.starts_with("solari_lighting/") && pass.ends_with("/elapsed_gpu") {
            rays += per_second(diagnostic) * frame;
        }
        // nested spans are part of their parents already
        if pass.matches('/').count() != 1 {
            continue;
        }
        if pass.ends_with("/elapsed_cpu") {
            cpu += per_second(diagnostic) * frame;
        } else if pass.ends_with("/elapsed_gpu") {
            gpu += per_second(diagnostic) * frame;
        }
    }
    let size = windows.iter().next().map(|window| window.physical_size());
    info!(
        "a frame after it at {size:?}: {:.3} ms, main {:.3} ms, render {:.3} ms, passes {cpu:.3} ms cpu {gpu:.3} ms gpu, rays {rays:.3} ms gpu",
        frame * 1000.0,
        costs.main * 1000.0 / costs.frames as f32,
        (RENDER_NANOS.load(std::sync::atomic::Ordering::Relaxed) - costs.render) as f64
            / 1e6
            / costs.frames as f64
    );
    *after = 0;
    exit.write(AppExit::Success);
}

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
    solari: Res<Solari>,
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
        // the pipelines of the rays take seconds to build
        None if measure.frames > 300
            || !baking && measure.frames > 60 && !solari.0
            || solari.0 && measure.seconds > 8.0 =>
        {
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
