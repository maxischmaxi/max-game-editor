//! Preferences of the editor, kept in the config folder of the user.

use std::path::{Path, PathBuf};

use bevy::{
    input::ButtonInput,
    prelude::*,
    window::{PresentMode, PrimaryWindow},
};
use serde::{Deserialize, Serialize};

use mge_runtime::RenderSettings;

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
    pub vsync: bool,
    /// Anisotropic filtering of tiled textures, 1 to 16. Read when the editor starts.
    pub anisotropy: u16,
    /// Largest edge of the terrain layer textures.
    pub terrain_texture_size: u32,
    /// Fewer texture reads for blended materials and terrain.
    pub fast_materials: bool,
    /// Samples per pixel of the viewport: 1, 2 or 4.
    pub msaa: u8,
    /// Cascades of the sun shadow, 1 to 4.
    pub shadow_cascades: u8,
    /// How far from the camera the sun still casts shadows.
    pub shadow_distance: f32,
    /// Edge of a shadow map of the sun and of spot lights.
    pub shadow_map_size: u32,
    /// Spot and point lights casting shadows at once, 0 for all of them.
    pub local_shadows: u8,
    /// Draws meshes without the culling on the graphics card.
    pub direct_drawing: bool,
    pub snap_translate: f32,
    /// In degrees.
    pub snap_rotate: f32,
    pub snap_scale: f32,
    /// Minutes between automatic saves, zero turns them off.
    pub autosave_minutes: u32,
    /// The asset browser shows tiles instead of rows.
    pub assets_grid: bool,
    /// Edge of a tile in the asset browser.
    pub assets_tile: f32,
    pub assets_sort: crate::browse::Sort,
    pub assets_descending: bool,
    /// Colors last set in color fields, newest first.
    pub recent_colors: Vec<mge_format::Rgba>,
    /// Colors saved by the user in the color picker.
    pub color_palette: Vec<mge_format::Rgba>,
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
            vsync: true,
            anisotropy: 16,
            terrain_texture_size: 1024,
            fast_materials: false,
            msaa: 4,
            shadow_cascades: 3,
            shadow_distance: 100.0,
            shadow_map_size: 2048,
            local_shadows: 4,
            direct_drawing: true,
            snap_translate: 0.5,
            snap_rotate: 15.0,
            snap_scale: 0.1,
            autosave_minutes: 0,
            assets_grid: false,
            assets_tile: 96.0,
            assets_sort: crate::browse::Sort::Name,
            assets_descending: false,
            recent_colors: Vec::new(),
            color_palette: Vec::new(),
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

    /// An unreadable file counts as no settings.
    pub fn read(file: &Path) -> Self {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| ron::from_str::<Self>(&text).ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(std::io::Error::other)?;
        std::fs::write(file, text)
    }

    /// Keeps hand edited values in the ranges the editor works with.
    pub fn clamped(mut self) -> Self {
        self.look_sensitivity = self.look_sensitivity.clamp(0.05, 3.0);
        self.pan_sensitivity = self.pan_sensitivity.clamp(0.05, 3.0);
        self.wheel_sensitivity = self.wheel_sensitivity.clamp(0.05, 3.0);
        self.fly_speed = self.fly_speed.clamp(0.5, 2000.0);
        self.fast_factor = self.fast_factor.clamp(1.0, 20.0);
        self.field_of_view = self.field_of_view.clamp(20.0, 120.0);
        self.anisotropy = self.anisotropy.clamp(1, 16).next_power_of_two();
        self.terrain_texture_size = self
            .terrain_texture_size
            .clamp(128, 1024)
            .next_power_of_two();
        self.msaa = match self.msaa {
            0 | 1 => 1,
            2 | 3 => 2,
            _ => 4,
        };
        self.shadow_cascades = self.shadow_cascades.clamp(1, 4);
        self.shadow_distance = self.shadow_distance.clamp(10.0, 1000.0);
        self.shadow_map_size = self.shadow_map_size.clamp(512, 4096).next_power_of_two();
        self.local_shadows = self.local_shadows.min(16);
        self.snap_translate = self.snap_translate.clamp(0.001, 100.0);
        self.assets_tile = self.assets_tile.clamp(64.0, 192.0);
        self.snap_rotate = self.snap_rotate.clamp(0.1, 180.0);
        self.snap_scale = self.snap_scale.clamp(0.001, 10.0);
        self.autosave_minutes = self.autosave_minutes.min(120);
        self
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (persist, present_mode, render, autosave));
}

impl Settings {
    /// What the runtime renders with in the viewport.
    pub fn render(&self) -> RenderSettings {
        RenderSettings {
            shadow_cascades: self.shadow_cascades as usize,
            shadow_distance: self.shadow_distance,
            shadow_map_size: self.shadow_map_size as usize,
            local_shadows: (self.local_shadows > 0).then_some(self.local_shadows as usize),
            direct_drawing: self.direct_drawing,
            ..default()
        }
    }

    pub fn msaa(&self) -> Msaa {
        match self.msaa {
            1 => Msaa::Off,
            2 => Msaa::Sample2,
            _ => Msaa::Sample4,
        }
    }
}

/// Render settings apply while the editor runs.
fn render(
    editor: Res<Editor>,
    bench: Option<Res<mge_runtime::bench::BenchConfig>>,
    mut settings: ResMut<RenderSettings>,
    mut applied: Local<Option<RenderSettings>>,
) {
    // a benchmark sets them with its own switches
    if bench.is_some() {
        return;
    }
    let wanted = editor.settings.render();
    if applied.as_ref() != Some(&wanted) {
        *settings = wanted.clone();
        *applied = Some(wanted);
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
        editor.status = "saved automatically".to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let _ = std::fs::remove_dir_all(dir);
    }
}
