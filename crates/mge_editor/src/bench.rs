//! Benchmark runs of the editor, `mge_editor <project> [map] --bench <file>`.
//!
//! The options are those of `BenchConfig::from_args`. On top of the toggles
//! of the runtime there are `no_grid`, `no_colliders`, `no_sky_effects` and
//! `no_ui`. `settings` opens the settings window, `settings=<category>`
//! on a page, `settings_size=<w>x<h>` and `settings_search=<text>` set it
//! up. With `--screenshot` the window is saved next to that file. Nothing of
//! a run is written to the settings.
//!
//! `act=<name>` does the work of a user in every frame, in the scene
//! workspace unless said otherwise: `idle` nothing, `selected` has an entity
//! with detail levels selected, `move` drags its place, `patch` drags a value
//! of a light, `drag` makes an edit the map is spawned again for, `brush`
//! raises terrain in the terraform workspace, `timeline` has a clip open in
//! the animation workspace and `save` saves a changed map again and again.
//! Run these on a copy of a project, `save` writes it.

use std::f32::consts::TAU;

use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::window::WindowResolution;
use bevy::winit::WinitSettings;
use mge_format::{AssetRef, ComponentDef, EntityDef, MarkerDef};
use mge_runtime::bench::{BenchCamera, BenchConfig, BenchPlugin};
use mge_runtime::terrain::{Brush, BrushEdit, Rng, TerrainDraft, brush::apply};
use mge_runtime::{AntiAliasing, MapReady};

use crate::camera::{OrbitCamera, ViewportCamera};
use crate::state::Editor;
use crate::ui::{
    settings::Category,
    windows::{Extra, Kind},
};
use crate::workspace::Workspace;

/// Seconds the settings window is shown before its screenshot.
const SETTINGS_SHOT: f32 = 2.5;
/// Seconds a stroke of `act=brush` lasts, and between two saves of `act=save`.
const ACT_ROUND: f32 = 1.0;
/// Seconds between two steps of the brush, as in the terraform workspace.
const BRUSH_STEP: f32 = 1.0 / 30.0;
const BRUSH: Brush = Brush {
    radius: 8.0,
    strength: 1.0,
    hardness: 0.5,
};
/// How far from the focus of the view the brush circles.
const BRUSH_REACH: f32 = 12.0;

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
    match value(config, "act") {
        Some("brush") => editor.workspace = Workspace::Terraform,
        Some("timeline") => editor.workspace = Workspace::Animation,
        Some(_) => editor.workspace = Workspace::Scene,
        None => {}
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
    let config_paces = config.has("pace");
    // keeps measuring while another window has the focus
    app.insert_resource(WinitSettings::continuous())
        .add_plugins(BenchPlugin(config))
        .init_resource::<Shown>()
        .add_observer(|_: On<MapReady>, mut shown: ResMut<Shown>| shown.0 = true)
        .add_systems(PreUpdate, hold_view)
        .add_systems(Update, act.run_if(|shown: Res<Shown>| shown.0))
        .add_systems(PostUpdate, settings_shot);
    // `pace` lets the editor rest as it does without a bench
    if config_paces {
        crate::pace::plugin(app);
        app.world_mut()
            .resource_mut::<crate::pace::Pace>()
            .unfocused = true;
    }
}

/// Whether the map of the run was spawned once, `act=<name>` waits for it.
#[derive(Resource, Default)]
struct Shown(bool);

/// Where `act=<name>` stands.
#[derive(Default)]
struct Act {
    ready: bool,
    seconds: f32,
    frames: u32,
    /// Seconds since the last save or the start of the stroke.
    round: f32,
    rounds: u32,
    pending: f32,
    stroke: bool,
    rng: u64,
    /// The selected entity as the run found it.
    base: Option<EntityDef>,
}

/// Does what `act=<name>` stands for.
fn act(
    config: Res<BenchConfig>,
    time: Res<Time>,
    mut editor: ResMut<Editor>,
    mut draft: ResMut<TerrainDraft>,
    mut state: Local<Act>,
) {
    let Some(name) = value(&config, "act") else {
        return;
    };
    let editor = &mut *editor;
    let state = &mut *state;
    if !state.ready {
        state.ready = match name {
            "idle" | "brush" => true,
            // the files of the project are listed on a thread
            "timeline" => match editor.project.kinds.clips.first().cloned() {
                Some(clip) => {
                    editor.open_clip(&AssetRef::new(clip));
                    true
                }
                None => false,
            },
            _ => {
                let entities = &editor.map().def.entities;
                let has = |entity: &&EntityDef, wanted: fn(&ComponentDef) -> bool| {
                    entity.components.iter().any(wanted)
                };
                let found = if name == "patch" {
                    entities
                        .iter()
                        .find(|entity| has(entity, |part| matches!(part, ComponentDef::Light(_))))
                } else {
                    entities
                        .iter()
                        .find(|entity| has(entity, |part| matches!(part, ComponentDef::Lod(_))))
                        .or_else(|| {
                            entities.iter().find(|entity| {
                                has(entity, |part| matches!(part, ComponentDef::Model(_)))
                            })
                        })
                        .or_else(|| entities.first())
                };
                state.base = found.cloned();
                editor.select(state.base.as_ref().map(|entity| entity.id));
                state.base.is_some()
            }
        };
        if !state.ready {
            return;
        }
    }
    let step = time.delta_secs();
    state.seconds += step;
    state.round += step;
    state.frames += 1;
    let wave = (state.seconds * TAU).sin();
    let moved = |base: &EntityDef| {
        let mut entity = base.clone();
        entity.transform.translation.y += wave * 0.5;
        entity
    };
    match (name, &state.base) {
        ("move", Some(base)) => editor.set_entity(moved(base), true),
        ("patch", Some(base)) => {
            let mut entity = base.clone();
            for part in &mut entity.components {
                if let ComponentDef::Light(light) = part {
                    light.color.0[2] = 0.75 + wave * 0.25;
                }
            }
            editor.set_entity(entity, true);
        }
        ("drag", Some(base)) => {
            // one component more or less in every frame, nothing the spawned
            // entity can follow
            let mut entity = base.clone();
            if state.frames.is_multiple_of(2) {
                entity
                    .components
                    .push(ComponentDef::Marker(MarkerDef::default()));
            }
            editor.set_entity(entity, true);
        }
        ("save", Some(base)) if state.round >= ACT_ROUND => {
            state.round = 0.0;
            editor.set_entity(moved(base), true);
            editor.save_quietly();
        }
        ("brush", _) => {
            if !state.stroke {
                state.stroke = true;
                draft.0 = true;
                editor.begin_stroke();
            }
            state.pending += step;
            if state.pending >= BRUSH_STEP {
                let elapsed = std::mem::take(&mut state.pending).min(0.25);
                let focus = config.view.map_or(Vec2::ZERO, |view| view.focus.xz());
                let at = focus + Vec2::from_angle(state.seconds * 0.5) * BRUSH_REACH;
                // up and down in turns, so the land stays where it is
                let direction = if state.rounds.is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                };
                let mut rng = Rng(state.rng);
                let edit = BrushEdit::Raise { direction };
                apply(editor.field_mut(), edit, BRUSH, at, elapsed, &mut rng);
                state.rng = rng.0;
            }
            if state.round >= ACT_ROUND {
                state.round = 0.0;
                state.rounds += 1;
                state.stroke = false;
                draft.0 = false;
                editor.end_stroke();
            }
        }
        _ => {}
    }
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
    view: Res<BenchCamera>,
    mut editor: ResMut<Editor>,
    mut cameras: Query<&mut OrbitCamera, With<ViewportCamera>>,
) {
    // opening a map puts the clock back to where its day starts
    if let Some(hour) = config.hour.map(|hour| hour.rem_euclid(24.0))
        && editor.sky_hour != hour
    {
        editor.sky_hour = hour;
    }
    let Some(view) = view.0 else {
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
