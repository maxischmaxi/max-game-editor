//! Screen reflections: a smooth floor mirrors the boxes standing on it.
//!
//! r switches the reflections on and off. They draw the scene deferred, so
//! the example uses temporal anti-aliasing instead of msaa.
//!
//! `--shot file.png` saves a picture after a few frames and quits, with
//! `--off` the reflections stay off for it.

use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::shader::Shader;
use mge_runtime::prelude::*;
use mge_runtime::shader_material::{MgeShaderExt, MgeShaderMaterial, TEMPLATE_SHADER};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|arg| arg == "--shot")
        .and_then(|at| args.get(at + 1).cloned());
    let mut graphics = GraphicsSettings {
        anti_aliasing: AntiAliasing::Taa,
        ..default()
    };
    graphics.effects.screen_reflections = !args.iter().any(|arg| arg == "--off");
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            MgePlugin {
                graphics,
                ..default()
            },
        ))
        .insert_resource(Shot(shot))
        .add_systems(Startup, setup)
        .add_systems(Update, (toggle, take))
        .run();
}

#[derive(Resource)]
struct Shot(Option<String>);

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut custom: ResMut<Assets<MgeShaderMaterial>>,
    mut shaders: ResMut<Assets<Shader>>,
    mut water: ResMut<Assets<mge_runtime::water::WaterMaterial>>,
) {
    // a pool in front, water is blended and mirrors from the transmissive pass
    let look = mge_runtime::format::WaterLook {
        roughness: 0.05,
        wave_strength: 0.08,
        ..default()
    };
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(9.0, 3.0))),
        MeshMaterial3d(water.add(mge_runtime::water::material(&look, None, false))),
        Transform::from_xyz(0.5, 0.05, 4.5),
    ));
    // a material of the engine with its own shader, drawn deferred as well
    let template = shaders.add(Shader::from_wesl(
        TEMPLATE_SHADER,
        "reflections/template.wesl",
    ));
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(0.8).mesh().uv(48, 24))),
        MeshMaterial3d(custom.add(MgeShaderMaterial {
            base: StandardMaterial {
                perceptual_roughness: 0.3,
                ..default()
            },
            extension: MgeShaderExt::new(template, [Vec4::new(0.8, 0.2, 0.9, 1.0)], []),
        })),
        Transform::from_xyz(-1.5, 0.8, 2.0),
    ));
    // a pane of glass, blended like the water, mirrors as glass of the engine
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(3.0, 2.0, 0.05))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(0.7, 0.85, 0.9, 0.2),
            perceptual_roughness: 0.05,
            alpha_mode: AlphaMode::Blend,
            ..default()
        })),
        Transform::from_xyz(1.6, 1.0, 2.4).with_rotation(Quat::from_rotation_y(-1.25)),
    ));
    commands.spawn((
        Camera3d::default(),
        mge_runtime::water::WantsDepthPrepass,
        Transform::from_xyz(0.0, 2.5, 9.0).looking_at(Vec3::new(0.0, 0.5, 0.0), Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 8000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    // dark and smooth, what it mirrors stands out
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(30.0, 30.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.05, 0.05, 0.06),
            perceptual_roughness: 0.05,
            metallic: 0.0,
            reflectance: 1.0,
            ..default()
        })),
    ));
    let cube = meshes.add(Cuboid::from_length(1.0));
    let colors = [
        Color::srgb(0.9, 0.15, 0.1),
        Color::srgb(0.1, 0.7, 0.2),
        Color::srgb(0.15, 0.3, 0.9),
        Color::srgb(0.95, 0.8, 0.1),
    ];
    for (index, color) in colors.into_iter().enumerate() {
        let x = index as f32 * 1.8 - 2.7;
        commands.spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                perceptual_roughness: 0.6,
                ..default()
            })),
            Transform::from_xyz(x, 0.5 + index as f32 * 0.25, -1.0)
                .with_scale(Vec3::splat(1.0 + index as f32 * 0.5)),
        ));
    }
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut graphics: ResMut<GraphicsSettings>) {
    if keys.just_pressed(KeyCode::KeyR) {
        let on = &mut graphics.effects.screen_reflections;
        *on = !*on;
        info!("screen reflections {}", if *on { "on" } else { "off" });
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
