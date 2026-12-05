//! Benchmark runs of the editor, `mge_editor <project> [map] --bench <file>`.
//!
//! The options are those of `BenchConfig::from_args`. On top of the toggles
//! of the runtime there are `no_grid`, `no_colliders`, `no_sky_effects` and
//! `no_ui`. `settings` opens the settings window, `settings=<category>`
//! on a page, `settings_size=<w>x<h>` and `settings_search=<text>` set it
//! up. With `--screenshot` the window is saved next to that file. Nothing of
//! a run is written to the settings.

use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::window::WindowResolution;
use bevy::winit::WinitSettings;
use mge_runtime::AntiAliasing;
use mge_runtime::bench::{BenchConfig, BenchPlugin};

use crate::camera::{OrbitCamera, ViewportCamera};
use crate::state::Editor;
use crate::ui::{
    settings::Category,
    windows::{Extra, Kind},
};

/// Seconds the settings window is shown before its screenshot.
const SETTINGS_SHOT: f32 = 2.5;

/// Applies what a run changes in the state of the editor.
pub fn prepare(editor: &mut Editor, config: &BenchConfig) {
    editor.settings.vsync = config.vsync;
    let graphics = &mut editor.settings.graphics;
    if config.has("msaa_off") {
        graphics.anti_aliasing = AntiAliasing::Off;
    } else if config.has("msaa_2") {
        graphics.anti_aliasing = AntiAliasing::Msaa2;
    }
    editor.settings.show_grid &= !config.has("no_grid");
    editor.show_colliders &= !config.has("no_colliders");
    editor.sky_effects &= !config.has("no_sky_effects");
    if let Some(hour) = config.hour {
        editor.sky_hour = hour.rem_euclid(24.0);
    }
    if let Some(page) = value(config, "settings") {
        editor.show_settings = true;
        editor.settings_view.category = Category::ALL
            .iter()
            .position(|category| category.label().eq_ignore_ascii_case(page));
        if let Some(query) = value(config, "settings_search") {
            editor.settings_view.query = query.to_owned();
        }
    }
}

/// Value of a toggle, empty for one without.
fn value<'a>(config: &'a BenchConfig, name: &str) -> Option<&'a str> {
    config.toggles.iter().find_map(|toggle| {
        let (key, value) = toggle.split_once('=').unwrap_or((toggle, ""));
        (key == name).then_some(value)
    })
}

pub fn plugin(app: &mut App, config: BenchConfig) {
    // keeps measuring while another window has the focus
    app.insert_resource(WinitSettings::continuous())
        .add_plugins(BenchPlugin(config))
        .add_systems(PreUpdate, hold_view)
        .add_systems(PostUpdate, settings_shot);
}

/// Sizes the settings window of a run and saves a picture of it.
fn settings_shot(
    mut commands: Commands,
    config: Res<BenchConfig>,
    time: Res<Time>,
    mut windows: Query<(Entity, &mut Window, Ref<Extra>)>,
    mut shown: Local<f32>,
    mut done: Local<bool>,
) {
    let settings = windows
        .iter_mut()
        .find(|(_, _, marker)| marker.0 == Kind::Settings);
    let Some((entity, mut window, marker)) = settings else {
        return;
    };
    if marker.is_added() {
        let size = value(&config, "settings_size")
            .and_then(|size| size.split_once('x'))
            .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)));
        if let Some((width, height)) = size {
            window.resolution = WindowResolution::new(width, height);
        }
        // a fixed size keeps tiling window managers from stretching it
        window.resizable = false;
    }
    *shown += time.delta_secs();
    let Some(path) = &config.screenshot else {
        return;
    };
    if *done || *shown < SETTINGS_SHOT {
        return;
    }
    *done = true;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let file = path.with_file_name(format!("{name}_settings.png"));
    commands
        .spawn(Screenshot::window(entity))
        .observe(save_to_disk(file));
}

/// Whether the panels are drawn in this run.
pub fn ui_shown(config: Option<Res<BenchConfig>>) -> bool {
    !config.is_some_and(|config| config.has("no_ui"))
}

fn hold_view(
    config: Res<BenchConfig>,
    mut editor: ResMut<Editor>,
    mut cameras: Query<&mut OrbitCamera, With<ViewportCamera>>,
) {
    // opening a map puts the clock back to where its day starts
    if let Some(hour) = config.hour.map(|hour| hour.rem_euclid(24.0))
        && editor.sky_hour != hour
    {
        editor.sky_hour = hour;
    }
    let Some(view) = config.view else {
        return;
    };
    for mut orbit in &mut cameras {
        let same = orbit.focus == view.focus
            && orbit.yaw == view.yaw
            && orbit.pitch == view.pitch
            && orbit.distance == view.distance;
        if !same {
            orbit.focus = view.focus;
            orbit.yaw = view.yaw;
            orbit.pitch = view.pitch;
            orbit.distance = view.distance;
        }
    }
}
