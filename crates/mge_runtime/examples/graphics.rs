//! The graphics options of a game: presets, single values, a saved file.
//!
//! Run `cargo run -p mge_runtime --example write_demo_world` once to
//! regenerate the world files.
//!
//! 1 to 4: preset low to ultra, v: vsync, a: next anti-aliasing,
//! s: shadows, o: ambient occlusion, f: borderless fullscreen,
//! l: frame limit, enter: save
//!
//! The options are kept in `graphics.ron` next to where the example runs and
//! read again at the next start. A world can be passed as argument, as a
//! path below `assets`.

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use mge_runtime::prelude::*;

const FILE: &str = "graphics.ron";

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(mge_runtime::render_plugin()),
            FrameTimeDiagnosticsPlugin::default(),
            MgePlugin {
                // what the player picked last time, the defaults without a file
                graphics: GraphicsSettings::load_or_default(FILE),
                ..default()
            },
        ))
        .add_systems(Startup, setup)
        .add_systems(Update, (options, show))
        .run();
}

#[derive(Component)]
struct Readout;

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    let world = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "demo_world/demo.world.ron".into());
    commands.insert_resource(ActiveWorld(server.load(world)));
    commands.spawn_map("level");
    // every 3d camera follows the options, `NoGraphicsSettings` keeps one out
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 10.0, 24.0).looking_at(Vec3::Y, Vec3::Y),
    ));
    commands.spawn((
        Readout,
        Text::default(),
        TextFont::from_font_size(15.0),
        Node {
            position_type: PositionType::Absolute,
            top: px(12),
            left: px(12),
            ..default()
        },
    ));
}

/// An options menu does nothing else: it changes the resource.
fn options(keys: Res<ButtonInput<KeyCode>>, mut graphics: ResMut<GraphicsSettings>) {
    let presets = [
        (KeyCode::Digit1, GraphicsPreset::Low),
        (KeyCode::Digit2, GraphicsPreset::Medium),
        (KeyCode::Digit3, GraphicsPreset::High),
        (KeyCode::Digit4, GraphicsPreset::Ultra),
    ];
    for (key, preset) in presets {
        if keys.just_pressed(key) {
            // leaves the display as the player set it
            graphics.apply_preset(preset);
        }
    }
    if keys.just_pressed(KeyCode::KeyV) {
        graphics.display.vsync = match graphics.display.vsync {
            Vsync::Off => Vsync::On,
            _ => Vsync::Off,
        };
    }
    if keys.just_pressed(KeyCode::KeyA) {
        graphics.anti_aliasing = match graphics.anti_aliasing {
            AntiAliasing::Off => AntiAliasing::Fxaa,
            AntiAliasing::Fxaa => AntiAliasing::Msaa2,
            AntiAliasing::Msaa2 => AntiAliasing::Msaa4,
            AntiAliasing::Msaa4 => AntiAliasing::Msaa8,
            AntiAliasing::Msaa8 => AntiAliasing::Taa,
            AntiAliasing::Taa => AntiAliasing::Off,
        };
    }
    if keys.just_pressed(KeyCode::KeyS) {
        graphics.shadows.enabled = !graphics.shadows.enabled;
    }
    if keys.just_pressed(KeyCode::KeyO) {
        // not drawn with msaa, `clamped` tells what is used
        graphics.effects.ambient_occlusion = match graphics.effects.ambient_occlusion {
            AmbientOcclusion::Off => AmbientOcclusion::Medium,
            _ => AmbientOcclusion::Off,
        };
    }
    if keys.just_pressed(KeyCode::KeyF) {
        graphics.display.mode = match graphics.display.mode {
            DisplayMode::Windowed => DisplayMode::Borderless,
            _ => DisplayMode::Windowed,
        };
    }
    if keys.just_pressed(KeyCode::KeyL) {
        graphics.display.frame_limit = match graphics.display.frame_limit {
            None => Some(60.0),
            Some(_) => None,
        };
    }
    if keys.just_pressed(KeyCode::Enter)
        && let Err(error) = graphics.save(FILE)
    {
        warn!("{error}");
    }
}

fn show(
    graphics: Res<GraphicsSettings>,
    diagnostics: Res<DiagnosticsStore>,
    mut text: Single<&mut Text, With<Readout>>,
) {
    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|fps| fps.smoothed())
        .unwrap_or(0.0);
    // what is drawn, with everything that does not go together resolved
    let used = graphics.clone().clamped();
    let preset = used
        .matching_preset()
        .map_or("Custom", GraphicsPreset::label);
    text.0 = format!(
        "{fps:.0} fps\n\
         preset {preset} (1-4)\n\
         vsync {:?} (v)\n\
         anti-aliasing {:?} (a)\n\
         shadows {} (s)\n\
         ambient occlusion {:?} (o)\n\
         window {:?} (f)\n\
         frame limit {:?} (l)\n\
         enter saves {FILE}",
        used.display.vsync,
        used.anti_aliasing,
        if used.shadows.enabled { "on" } else { "off" },
        used.effects.ambient_occlusion,
        used.display.mode,
        used.display.frame_limit,
    );
}
