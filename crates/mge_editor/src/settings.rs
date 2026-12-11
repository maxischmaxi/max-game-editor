//! Preferences of the editor, kept in the config folder of the user.

use std::path::{Path, PathBuf};

use bevy::{
    input::ButtonInput,
    prelude::*,
    window::{PresentMode, PrimaryWindow},
};
use serde::{Deserialize, Serialize};

use mge_runtime::{AntiAliasing, DrawCalls, GraphicsSettings, ShadowSettings};

use crate::{recent::Recent, state::Editor};

/// Missing fields take their default, so old files keep loading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Factor on turning the camera with the mouse.
    pub look_sensitivity: f32,
    pub invert_y: bool,
    /// Factor on moving the camera with the middle button.
    pub pan_sensitivity: f32,
    /// Factor on what one step of the wheel does.
    pub wheel_sensitivity: f32,
    /// Flying speed a camera starts with, in world units per second.
    pub fly_speed: f32,
    /// Factor on the flying speed while shift is held.
    pub fast_factor: f32,
    /// Vertical field of view in degrees.
    pub field_of_view: f32,
    pub show_coordinates: bool,
    pub show_grid: bool,
    /// Kind of each marker written next to it.
    pub marker_labels: bool,
    /// How loud sounds are played from the asset browser and the inspector.
    pub preview_volume: f32,
    /// Sounds placed in the map play in the viewport.
    pub play_sounds: bool,
    pub vsync: bool,
    /// What the viewport is drawn with. The window is left to the editor.
    pub graphics: GraphicsSettings,
    pub snap_translate: f32,
    /// In degrees.
    pub snap_rotate: f32,
    pub snap_scale: f32,
    /// Minutes between automatic saves, zero turns them off.
    pub autosave_minutes: u32,
    /// Saves shortly after every change, so a running game follows.
    pub live_save: bool,
    /// The asset browser shows tiles instead of rows.
    pub assets_grid: bool,
    /// Edge of a tile in the asset browser.
    pub assets_tile: f32,
    pub assets_sort: crate::browse::Sort,
    pub assets_descending: bool,
    /// Lets agents and commands work in the open editor.
    pub mcp_enabled: bool,
    /// Port the server answers http on, zero takes any free one.
    pub mcp_port: u16,
    /// Folders of coding agents that are not found by themselves.
    pub agent_dirs: Vec<std::path::PathBuf>,
    /// Colors last set in color fields, newest first.
    pub recent_colors: Vec<mge_format::Rgba>,
    /// Colors saved by the user in the color picker.
    pub color_palette: Vec<mge_format::Rgba>,
    /// The keys of the commands, where they are not the ones from the start.
    pub keys: crate::keys::Keymap,
    /// The command that opens text files like shaders, `{file}` is the file.
    /// Empty takes `$VISUAL` or `$EDITOR`, then the opener of the system.
    pub text_editor: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            look_sensitivity: 0.4,
            invert_y: false,
            pan_sensitivity: 1.0,
            wheel_sensitivity: 1.0,
            fly_speed: 20.0,
            fast_factor: 4.0,
            field_of_view: 45.0,
            show_coordinates: true,
            show_grid: true,
            marker_labels: true,
            preview_volume: 0.8,
            play_sounds: false,
            vsync: true,
            graphics: Self::default_graphics(),
            snap_translate: 0.5,
            snap_rotate: 15.0,
            snap_scale: 0.1,
            autosave_minutes: 0,
            live_save: false,
            assets_grid: false,
            assets_tile: 96.0,
            assets_sort: crate::browse::Sort::Name,
            assets_descending: false,
            mcp_enabled: false,
            mcp_port: 0,
            agent_dirs: Vec::new(),
            recent_colors: Vec::new(),
            color_palette: Vec::new(),
            keys: default(),
            text_editor: String::new(),
        }
    }
}

impl Settings {
    /// File next to the list of recent projects.
    pub fn file() -> Option<PathBuf> {
        Recent::file().map(|file| file.with_file_name("settings.ron"))
    }

    pub fn load() -> Self {
        Self::file()
            .map(|file| Self::read(&file))
            .unwrap_or_default()
    }

    /// The high preset with shadows that reach as far as an editor needs.
    pub fn default_graphics() -> GraphicsSettings {
        GraphicsSettings {
            shadows: ShadowSettings {
                cascades: 3,
                distance: 100.0,
                local_lights: Some(4),
                ..default()
            },
            ..default()
        }
    }

    /// An unreadable file counts as no settings.
    pub fn read(file: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(file) else {
            return Self::default();
        };
        let Ok(mut settings) = ron::from_str::<Self>(&text) else {
            return Self::default();
        };
        // lets the optional fields of the old layout be written bare
        let bare = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
        if let Ok(old) = bare.from_str::<Flat>(&text) {
            old.carry(&mut settings.graphics);
        }
        settings.clamped()
    }

    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(std::io::Error::other)?;
        crate::project::write_file(file, text.as_bytes())
    }

    /// Keeps hand edited values in the ranges the editor works with.
    pub fn clamped(mut self) -> Self {
        self.look_sensitivity = self.look_sensitivity.clamp(0.05, 3.0);
        self.pan_sensitivity = self.pan_sensitivity.clamp(0.05, 3.0);
        self.wheel_sensitivity = self.wheel_sensitivity.clamp(0.05, 3.0);
        self.fly_speed = self.fly_speed.clamp(0.5, 2000.0);
        self.fast_factor = self.fast_factor.clamp(1.0, 20.0);
        self.field_of_view = self.field_of_view.clamp(20.0, 120.0);
        self.graphics = self.graphics.clamped();
        self.snap_translate = self.snap_translate.clamp(0.001, 100.0);
        self.assets_tile = self.assets_tile.clamp(64.0, 192.0);
        self.snap_rotate = self.snap_rotate.clamp(0.1, 180.0);
        self.snap_scale = self.snap_scale.clamp(0.001, 10.0);
        self.autosave_minutes = self.autosave_minutes.min(120);
        self
    }
}

/// Graphics settings of files written before they were one group.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Flat {
    graphics: Option<serde::de::IgnoredAny>,
    anisotropy: Option<u16>,
    terrain_texture_size: Option<u32>,
    fast_materials: Option<bool>,
    msaa: Option<u8>,
    shadow_cascades: Option<u8>,
    shadow_distance: Option<f32>,
    shadow_map_size: Option<u32>,
    local_shadows: Option<u8>,
    direct_drawing: Option<bool>,
}

impl Flat {
    fn carry(self, graphics: &mut GraphicsSettings) {
        // a file with the group has nothing older to say
        if self.graphics.is_some() {
            return;
        }
        let textures = &mut graphics.textures;
        textures.anisotropy = self.anisotropy.unwrap_or(textures.anisotropy);
        textures.terrain_size = self.terrain_texture_size.unwrap_or(textures.terrain_size);
        textures.fast_materials = self.fast_materials.unwrap_or(textures.fast_materials);
        if let Some(samples) = self.msaa {
            graphics.anti_aliasing = match samples {
                0 | 1 => AntiAliasing::Off,
                2 | 3 => AntiAliasing::Msaa2,
                _ => AntiAliasing::Msaa4,
            };
        }
        let shadows = &mut graphics.shadows;
        if let Some(cascades) = self.shadow_cascades {
            shadows.cascades = cascades as usize;
        }
        shadows.distance = self.shadow_distance.unwrap_or(shadows.distance);
        if let Some(size) = self.shadow_map_size {
            shadows.map_size = size as usize;
        }
        if let Some(lights) = self.local_shadows {
            shadows.local_lights = (lights > 0).then_some(lights as usize);
        }
        if let Some(direct) = self.direct_drawing {
            graphics.direct_drawing = match direct {
                true => DrawCalls::Direct,
                false => DrawCalls::Indirect,
            };
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (persist, present_mode, graphics, autosave, live_save),
    );
}

/// Graphics settings apply while the editor runs.
fn graphics(
    editor: Res<Editor>,
    bench: Option<Res<mge_runtime::bench::BenchConfig>>,
    mut settings: ResMut<GraphicsSettings>,
) {
    // a benchmark sets them with its own switches
    if bench.is_some() {
        return;
    }
    if *settings != editor.settings.graphics {
        *settings = editor.settings.graphics.clone();
    }
}

/// Writes changed settings once the mouse is let go, not on every step of a drag.
fn persist(
    editor: Res<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut saved: Local<Option<Settings>>,
    bench: Option<Res<mge_runtime::bench::BenchConfig>>,
) {
    // a benchmark changes settings only for its run
    if bench.is_some() {
        return;
    }
    let saved = saved.get_or_insert_with(|| editor.settings.clone());
    if *saved == editor.settings || mouse.pressed(MouseButton::Left) {
        return;
    }
    *saved = editor.settings.clone();
    if let Some(file) = Settings::file()
        && let Err(error) = editor.settings.write(&file)
    {
        warn!("could not write {}: {error}", file.display());
    }
}

fn present_mode(editor: Res<Editor>, mut window: Single<&mut Window, With<PrimaryWindow>>) {
    let mode = if editor.settings.vsync {
        PresentMode::AutoVsync
    } else {
        PresentMode::AutoNoVsync
    };
    if window.present_mode != mode {
        window.present_mode = mode;
    }
}

fn autosave(mut editor: ResMut<Editor>, time: Res<Time>, mut waited: Local<f32>) {
    let minutes = editor.settings.autosave_minutes;
    if minutes == 0 || !editor.project.is_dirty() {
        *waited = 0.0;
        return;
    }
    *waited += time.delta_secs();
    // never in the middle of a stroke or a drag
    if *waited >= minutes as f32 * 60.0 && editor.keyboard_free {
        *waited = 0.0;
        editor.save();
        // the status is written when the save is through
        if editor.project.saving() {
            editor.autosaved = true;
        } else {
            editor.status = "saved automatically".to_owned();
        }
    }
}

/// Saves shortly after a change, so a running game shows it at once.
fn live_save(
    mut editor: ResMut<Editor>,
    time: Res<Time>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut waited: Local<f32>,
    mut acted: Local<bool>,
) {
    const PAUSE: f32 = 0.4;
    let held = mouse.get_pressed().next().is_some() || keys.get_pressed().next().is_some();
    *acted |= held;
    // never in the middle of a stroke, a drag or a word
    let busy = held || !editor.keyboard_free || editor.project.saving();
    if !editor.settings.live_save || busy || !editor.project.is_dirty() {
        *waited = 0.0;
        return;
    }
    *waited += time.delta_secs();
    // what a save could not write is only tried again after the user did something
    if *waited >= PAUSE && *acted {
        *waited = 0.0;
        *acted = false;
        editor.save_quietly();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_labels_are_on_by_default() {
        assert!(Settings::default().marker_labels);
    }

    #[test]
    fn live_save_is_off_by_default() {
        assert!(!Settings::default().live_save);
    }

    #[test]
    fn old_settings_load_without_live_save() {
        let dir = std::env::temp_dir().join(format!("mge_live_save_{}", std::process::id()));
        let file = dir.join("settings.ron");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, "(autosave_minutes: 5)").unwrap();
        let read = Settings::read(&file);
        assert_eq!(read.autosave_minutes, 5);
        assert!(!read.live_save);
        let on = Settings {
            live_save: true,
            ..Default::default()
        };
        on.write(&file).unwrap();
        assert!(Settings::read(&file).live_save);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_survive_a_round_trip_and_bad_files() {
        let dir = std::env::temp_dir().join(format!("mge_settings_{}", std::process::id()));
        let file = dir.join("settings.ron");
        let settings = Settings {
            look_sensitivity: 0.2,
            invert_y: true,
            autosave_minutes: 5,
            ..Default::default()
        };
        settings.write(&file).unwrap();
        assert_eq!(Settings::read(&file), settings);

        // unknown or missing fields and out of range values do no harm
        std::fs::write(&file, "(look_sensitivity: 99.0)").unwrap();
        let read = Settings::read(&file);
        assert_eq!(read.look_sensitivity, 3.0);
        assert_eq!(read.fly_speed, Settings::default().fly_speed);
        std::fs::write(&file, "not ron").unwrap();
        assert_eq!(Settings::read(&file), Settings::default());

        // graphics settings of older files are carried over
        std::fs::write(
            &file,
            "(msaa: 2, shadow_cascades: 2, local_shadows: 0, anisotropy: 4)",
        )
        .unwrap();
        let graphics = Settings::read(&file).graphics;
        assert_eq!(graphics.anti_aliasing, AntiAliasing::Msaa2);
        assert_eq!(graphics.shadows.cascades, 2);
        assert_eq!(graphics.shadows.local_lights, None);
        assert_eq!(graphics.shadows.distance, 100.0);
        assert_eq!(graphics.textures.anisotropy, 4);
        // but do not win over the group once it is there
        std::fs::write(&file, "(msaa: 2, graphics: (anti_aliasing: Taa))").unwrap();
        assert_eq!(
            Settings::read(&file).graphics.anti_aliasing,
            AntiAliasing::Taa
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
