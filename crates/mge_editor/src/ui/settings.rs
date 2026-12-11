//! Window of its own with the preferences of the editor, laid out like the asset browser.

use bevy::{gizmos::transform_gizmo::TransformGizmoSettings, prelude::*};
use bevy_egui::{
    EguiContext,
    egui::{self, Rect, Sense, pos2, vec2},
};

use mge_runtime::{
    AmbientOcclusion, AntiAliasing, DepthOfFieldQuality, DrawCalls, GraphicsPreset, ShadowFiltering,
};

use crate::{
    browse::{Fuzzy, Sort},
    keys::{self, Captured, Command},
    settings::Settings,
    state::{Editor, SettingsView},
    theme::{self, icon},
};

use super::{
    assets::part,
    windows::{self, Canvas, Kind, Pass},
};

const SIDE: f32 = 216.0;
/// Sidebar with icons only.
const SIDE_COMPACT: f32 = 52.0;
/// Below this window width the sidebar only shows icons.
const COMPACT: f32 = 640.0;
const FOOTER: f32 = 44.0;
/// Widest the column of settings gets.
const MAX_COLUMN: f32 = 760.0;
/// Below this width a control goes under its text.
const WIDE_ROW: f32 = 480.0;
const SEARCH_WIDTH: f32 = 260.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Mouse,
    Camera,
    Viewport,
    Graphics,
    Snapping,
    Saving,
    Assets,
    Audio,
    Keys,
    Agents,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::Mouse,
        Category::Camera,
        Category::Viewport,
        Category::Graphics,
        Category::Snapping,
        Category::Saving,
        Category::Assets,
        Category::Audio,
        Category::Keys,
        Category::Agents,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Mouse => "Mouse",
            Category::Camera => "Camera",
            Category::Viewport => "Viewport",
            Category::Graphics => "Graphics",
            Category::Snapping => "Snapping",
            Category::Saving => "Saving",
            Category::Assets => "Asset Browser",
            Category::Audio => "Audio",
            Category::Keys => "Keys",
            Category::Agents => "Agents",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Category::Mouse => "How the mouse moves the camera.",
            Category::Camera => "The camera of the viewport.",
            Category::Viewport => "What the viewport shows on top of the map.",
            Category::Graphics => "How the viewport is drawn. A game sets its own options.",
            Category::Snapping => "Steps the gizmo snaps to.",
            Category::Saving => "When the project is saved.",
            Category::Assets => "How the asset browser lists files.",
            Category::Audio => "What the editor plays. A game has its own volumes.",
            Category::Keys => "The keys of the commands. A letter is the one printed on the key.",
            Category::Agents => "Lets programs on this computer work in the editor.",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Category::Mouse => icon::MOUSE,
            Category::Camera => icon::VIDEO_CAMERA,
            Category::Viewport => icon::MONITOR,
            Category::Graphics => icon::SLIDERS_HORIZONTAL,
            Category::Snapping => icon::MAGNET,
            Category::Saving => icon::FLOPPY_DISK,
            Category::Assets => icon::FOLDER_SIMPLE,
            Category::Audio => icon::SPEAKER_HIGH,
            Category::Keys => icon::KEYBOARD,
            Category::Agents => icon::ROBOT,
        }
    }
}

/// One setting: how it is found, shown and reset.
struct Entry {
    category: Category,
    /// Caption the setting is grouped under inside its category, may be empty.
    group: &'static str,
    label: &'static str,
    help: &'static str,
    /// Extra words the search knows it by.
    keywords: &'static str,
    /// Only shows on assets loaded after the change.
    reload: bool,
    /// Why the setting does nothing right now.
    blocked: fn(&Settings) -> Option<&'static str>,
    show: fn(&mut egui::Ui, &mut Settings),
    same: fn(&Settings, &Settings) -> bool,
    reset: fn(&mut Settings, &Settings),
}

macro_rules! entry {
    ($category:ident, $($field:ident).+, $label:literal, $help:literal, $keywords:literal, $show:expr) => {
        Entry {
            category: Category::$category,
            group: "",
            label: $label,
            help: $help,
            keywords: $keywords,
            reload: false,
            blocked: |_| None,
            show: $show,
            same: |a, b| a.$($field).+ == b.$($field).+,
            reset: |s, defaults| s.$($field).+ = defaults.$($field).+.clone(),
        }
    };
}

/// A graphics setting with its group.
macro_rules! graphics {
    ($group:literal, $($field:ident).+, $label:literal, $help:literal, $keywords:literal, $show:expr) => {
        Entry {
            group: $group,
            ..entry!(Graphics, graphics.$($field).+, $label, $help, $keywords, $show)
        }
    };
}

/// The keys of a command.
macro_rules! key {
    ($group:literal, $command:ident, $help:literal, $keywords:literal) => {
        Entry {
            category: Category::Keys,
            group: $group,
            label: Command::$command.label(),
            help: $help,
            keywords: $keywords,
            reload: false,
            blocked: |_| None,
            show: |ui, s| keys_of(ui, s, Command::$command),
            same: |a, b| a.keys.chords(Command::$command) == b.keys.chords(Command::$command),
            reset: |s, defaults| {
                s.keys
                    .set(Command::$command, defaults.keys.chords(Command::$command))
            },
        }
    };
}

fn shadows_off(s: &Settings) -> Option<&'static str> {
    (!s.graphics.shadows.enabled).then_some("Shadows are off.")
}

const ENTRIES: &[Entry] = &[
    entry!(
        Mouse,
        look_sensitivity,
        "Look sensitivity",
        "How fast the camera turns while the right button is held.",
        "mouse rotate turn speed",
        |ui, s| factor(ui, &mut s.look_sensitivity)
    ),
    entry!(
        Mouse,
        invert_y,
        "Invert Y",
        "Moving the mouse up looks down.",
        "vertical flip look",
        |ui, s| toggle(ui, &mut s.invert_y)
    ),
    entry!(
        Mouse,
        pan_sensitivity,
        "Pan sensitivity",
        "How far the camera moves while dragging with the middle button.",
        "middle drag move",
        |ui, s| factor(ui, &mut s.pan_sensitivity)
    ),
    entry!(
        Mouse,
        wheel_sensitivity,
        "Wheel sensitivity",
        "What one step of the mouse wheel does.",
        "scroll zoom",
        |ui, s| factor(ui, &mut s.wheel_sensitivity)
    ),
    entry!(
        Camera,
        fly_speed,
        "Fly speed",
        "Speed a camera starts with, the wheel changes it while flying.",
        "move wasd velocity",
        |ui, s| {
            ui.add(
                theme::Slider::new(&mut s.fly_speed, 0.5..=500.0)
                    .logarithmic(true)
                    .suffix(" /s"),
            );
        }
    ),
    entry!(
        Camera,
        fast_factor,
        "Shift factor",
        "Flying speed is multiplied by this while shift is held.",
        "fast sprint boost",
        |ui, s| {
            ui.add(
                theme::Slider::new(&mut s.fast_factor, 1.0..=20.0)
                    .fixed_decimals(1)
                    .suffix("×"),
            );
        }
    ),
    entry!(
        Camera,
        field_of_view,
        "Field of view",
        "Vertical angle the camera sees.",
        "fov zoom angle",
        |ui, s| {
            ui.add(theme::Slider::new(&mut s.field_of_view, 20.0..=120.0).suffix("°"));
        }
    ),
    entry!(
        Viewport,
        show_coordinates,
        "Show coordinates",
        "Position readout in the corner of the viewport.",
        "position overlay hud",
        |ui, s| toggle(ui, &mut s.show_coordinates)
    ),
    entry!(
        Viewport,
        show_grid,
        "Show grid",
        "Ground grid in 3D maps.",
        "floor lines",
        |ui, s| toggle(ui, &mut s.show_grid)
    ),
    entry!(
        Viewport,
        marker_labels,
        "Marker labels",
        "Writes the kind of each marker next to it.",
        "names text spawn point",
        |ui, s| toggle(ui, &mut s.marker_labels)
    ),
    entry!(
        Viewport,
        vsync,
        "VSync",
        "Waits for the display: no tearing and less power, a little more latency.",
        "vertical sync tearing fps frame rate",
        |ui, s| toggle(ui, &mut s.vsync)
    ),
    Entry {
        group: "Quality",
        same: |a, b| a.graphics == b.graphics,
        reset: |s, defaults| s.graphics = defaults.graphics.clone(),
        ..entry!(
            Graphics,
            graphics,
            "Preset",
            "Sets every option below at once. None is marked while options differ from all of them.",
            "quality low medium high ultra performance",
            |ui, s| {
                let current = s.graphics.matching_preset();
                let at = GraphicsPreset::ALL
                    .iter()
                    .position(|preset| Some(*preset) == current);
                let labels = GraphicsPreset::ALL.map(GraphicsPreset::label);
                if let Some(picked) = segments(ui, "preset", at, &labels) {
                    s.graphics.apply_preset(GraphicsPreset::ALL[picked]);
                }
            }
        )
    },
    graphics!(
        "Anti-aliasing",
        anti_aliasing,
        "Anti-aliasing",
        "Smooths edges. MSAA draws more samples per pixel, FXAA and TAA work on the finished image.",
        "msaa fxaa taa multisampling edges jaggies quality performance",
        |ui, s| choice(
            ui,
            "anti-aliasing",
            &mut s.graphics.anti_aliasing,
            &[
                AntiAliasing::Off,
                AntiAliasing::Fxaa,
                AntiAliasing::Msaa2,
                AntiAliasing::Msaa4,
                AntiAliasing::Msaa8,
                AntiAliasing::Taa,
            ],
            |v| match v {
                AntiAliasing::Off => "Off",
                AntiAliasing::Fxaa => "FXAA",
                AntiAliasing::Msaa2 => "MSAA 2×",
                AntiAliasing::Msaa4 => "MSAA 4×",
                AntiAliasing::Msaa8 => "MSAA 8×",
                AntiAliasing::Taa => "TAA",
            }
            .to_owned()
        )
    ),
    graphics!(
        "Shadows",
        shadows.enabled,
        "Shadows",
        "Off keeps every light from casting shadows.",
        "shadow lights performance",
        |ui, s| toggle(ui, &mut s.graphics.shadows.enabled)
    ),
    Entry {
        blocked: shadows_off,
        ..graphics!(
            "Shadows",
            shadows.cascades,
            "Sun shadow cascades",
            "Every cascade draws the map once more, fewer is faster and coarser in the distance.",
            "shadows quality performance directional",
            |ui, s| {
                let at = s.graphics.shadows.cascades.checked_sub(1);
                if let Some(picked) = segments(ui, "cascades", at, &["1", "2", "3", "4"]) {
                    s.graphics.shadows.cascades = picked + 1;
                }
            }
        )
    },
    Entry {
        blocked: shadows_off,
        ..graphics!(
            "Shadows",
            shadows.distance,
            "Sun shadow distance",
            "How far from the camera the sun casts shadows, nearer makes them sharper.",
            "shadows range quality directional",
            |ui, s| {
                ui.add(
                    theme::Slider::new(&mut s.graphics.shadows.distance, 20.0..=500.0)
                        .fixed_decimals(0)
                        .suffix(" m"),
                );
            }
        )
    },
    Entry {
        blocked: shadows_off,
        ..graphics!(
            "Shadows",
            shadows.map_size,
            "Shadow resolution",
            "Edge of a shadow map of the sun and of spot lights.",
            "shadows quality memory vram performance",
            |ui, s| choice(
                ui,
                "shadow map",
                &mut s.graphics.shadows.map_size,
                &[512, 1024, 2048, 4096],
                |v| format!("{v} px")
            )
        )
    },
    Entry {
        blocked: shadows_off,
        ..graphics!(
            "Shadows",
            shadows.point_map_size,
            "Point light shadow resolution",
            "Edge of each of the six shadow maps of a point light.",
            "shadows quality memory vram performance omni",
            |ui, s| choice(
                ui,
                "point shadow map",
                &mut s.graphics.shadows.point_map_size,
                &[256, 512, 1024, 2048],
                |v| format!("{v} px")
            )
        )
    },
    Entry {
        blocked: shadows_off,
        ..graphics!(
            "Shadows",
            shadows.local_lights,
            "Lights with shadows",
            "Spot and point lights casting shadows at once, the nearest win. Every one draws the map again.",
            "shadows spot point lights budget performance",
            |ui, s| choice(
                ui,
                "local shadows",
                &mut s.graphics.shadows.local_lights,
                &[Some(0), Some(1), Some(2), Some(4), Some(8), None],
                |v| match v {
                    None => "All".to_owned(),
                    Some(0) => "None".to_owned(),
                    Some(v) => v.to_string(),
                }
            )
        )
    },
    Entry {
        blocked: shadows_off,
        ..graphics!(
            "Shadows",
            shadows.filtering,
            "Shadow edges",
            "How the edge of a shadow is softened. Temporal is grainy without TAA.",
            "shadows filtering soft hard pcf quality",
            |ui, s| choice(
                ui,
                "shadow filtering",
                &mut s.graphics.shadows.filtering,
                &[
                    ShadowFiltering::Fast,
                    ShadowFiltering::Smooth,
                    ShadowFiltering::Temporal,
                ],
                |v| match v {
                    ShadowFiltering::Fast => "Fast",
                    ShadowFiltering::Smooth => "Smooth",
                    ShadowFiltering::Temporal => "Temporal",
                }
                .to_owned()
            )
        )
    },
    Entry {
        reload: true,
        ..graphics!(
            "Textures",
            textures.anisotropy,
            "Texture filtering",
            "Anisotropic filtering of tiled textures, lower is faster on weak graphics cards.",
            "anisotropic quality performance",
            |ui, s| choice(
                ui,
                "anisotropy",
                &mut s.graphics.textures.anisotropy,
                &[1, 2, 4, 8, 16],
                |v| format!("{v}×")
            )
        )
    },
    Entry {
        reload: true,
        ..graphics!(
            "Textures",
            textures.terrain_size,
            "Terrain textures",
            "Largest edge of the terrain layer textures, smaller needs less graphics memory.",
            "resolution memory vram quality",
            |ui, s| choice(
                ui,
                "terrain textures",
                &mut s.graphics.textures.terrain_size,
                &[128, 256, 512, 1024],
                |v| format!("{v} px")
            )
        )
    },
    Entry {
        reload: true,
        ..graphics!(
            "Textures",
            textures.fast_materials,
            "Fast materials",
            "Blended materials dither and terrain drops weak layers.",
            "performance quality speed",
            |ui, s| toggle(ui, &mut s.graphics.textures.fast_materials)
        )
    },
    graphics!(
        "Detail",
        detail.bias,
        "Detail distance",
        "Scales how far away models switch to coarser levels, higher keeps detail for longer.",
        "lod level of detail bias quality performance",
        |ui, s| {
            ui.add(
                theme::Slider::new(&mut s.graphics.detail.bias, 0.25..=4.0)
                    .fixed_decimals(2)
                    .suffix("×"),
            );
        }
    ),
    graphics!(
        "Effects",
        effects.hdr,
        "HDR",
        "Draws with a wide range of brightness, what bloom and the sky glow build on.",
        "high dynamic range brightness",
        |ui, s| toggle(ui, &mut s.graphics.effects.hdr)
    ),
    Entry {
        blocked: |s| (!s.graphics.effects.hdr).then_some("Needs HDR."),
        ..graphics!(
            "Effects",
            effects.bloom,
            "Bloom",
            "Bright things glow.",
            "glow light",
            |ui, s| toggle(ui, &mut s.graphics.effects.bloom)
        )
    },
    graphics!(
        "Effects",
        effects.water_depth,
        "Water depth effects",
        "Water gets clear at the shore, dark where it is deep, and foam. Costs a depth pass.",
        "sea shore foam prepass",
        |ui, s| toggle(ui, &mut s.graphics.effects.water_depth)
    ),
    Entry {
        blocked: |s| (!s.graphics.effects.hdr).then_some("Needs HDR."),
        ..graphics!(
            "Effects",
            effects.auto_exposure,
            "Auto exposure",
            "The exposure follows the picture on maps that ask for it.",
            "eye adaptation brightness look",
            |ui, s| toggle(ui, &mut s.graphics.effects.auto_exposure)
        )
    },
    graphics!(
        "Effects",
        effects.color_grading,
        "Color grading",
        "The colors a map asks for: temperature, saturation, contrast.",
        "look colors saturation contrast",
        |ui, s| toggle(ui, &mut s.graphics.effects.color_grading)
    ),
    graphics!(
        "Effects",
        effects.volumetric_fog,
        "Light shafts",
        "The fog of a map that the sun shines through. One of the costlier effects.",
        "volumetric fog god rays look performance",
        |ui, s| toggle(ui, &mut s.graphics.effects.volumetric_fog)
    ),
    graphics!(
        "Effects",
        effects.environment_light,
        "Sky light",
        "The sky lights from all around and is mirrored by what is smooth, instead of one ambient color.",
        "environment map ibl reflections ambient sky",
        |ui, s| toggle(ui, &mut s.graphics.effects.environment_light)
    ),
    graphics!(
        "Effects",
        effects.reflection_probes,
        "Reflection probes",
        "The probes of a map take pictures of what is around them, which is mirrored and lights in their boxes.",
        "reflection probe environment map mirror cube room",
        |ui, s| toggle(ui, &mut s.graphics.effects.reflection_probes)
    ),
    graphics!(
        "Effects",
        effects.light_volumes,
        "Light volumes",
        "The light volumes of a map take in the light that bounces off walls and floors, which lights what is matte in their boxes. Not in the browser.",
        "light volume irradiance global illumination gi indirect bounce",
        |ui, s| toggle(ui, &mut s.graphics.effects.light_volumes)
    ),
    graphics!(
        "Effects",
        effects.live_light,
        "Live light volumes",
        "Light volumes set to live keep taking the light in, a point or two a frame: what moves and lamps that change light them a little later.",
        "light volume live realtime dynamic moving lamp gi bounce",
        |ui, s| choice(
            ui,
            "live_light",
            &mut s.graphics.effects.live_light,
            &[0, 1, 2, 4],
            |n| match n {
                0 => "Off".to_string(),
                1 => "1 point a frame".to_string(),
                n => format!("{n} points a frame"),
            }
        )
    ),
    graphics!(
        "Effects",
        effects.screen_reflections,
        "Screen reflections",
        "Smooth surfaces mirror what is on screen. Draws the scene deferred, so it turns multisampling off.",
        "ssr screen space reflections mirror deferred water floor",
        |ui, s| toggle(ui, &mut s.graphics.effects.screen_reflections)
    ),
    graphics!(
        "Effects",
        effects.fog,
        "Fog",
        "Fog and haze of the sky.",
        "haze atmosphere distance",
        |ui, s| toggle(ui, &mut s.graphics.effects.fog)
    ),
    graphics!(
        "Effects",
        effects.tonemapping,
        "Tonemapping",
        "The tonemapping a sky asks for, off keeps the default of the camera.",
        "colors exposure grading",
        |ui, s| toggle(ui, &mut s.graphics.effects.tonemapping)
    ),
    graphics!(
        "Effects",
        effects.depth_of_field,
        "Depth of field",
        "Blur outside the focus of a camera. Fast always uses the cheap blur.",
        "dof blur bokeh focus",
        |ui, s| choice(
            ui,
            "depth of field",
            &mut s.graphics.effects.depth_of_field,
            &[
                DepthOfFieldQuality::Off,
                DepthOfFieldQuality::Fast,
                DepthOfFieldQuality::Full,
            ],
            |v| match v {
                DepthOfFieldQuality::Off => "Off",
                DepthOfFieldQuality::Fast => "Fast",
                DepthOfFieldQuality::Full => "Full",
            }
            .to_owned()
        )
    ),
    Entry {
        blocked: |s| {
            s.graphics
                .anti_aliasing
                .is_msaa()
                .then_some("Not drawn with MSAA, pick another anti-aliasing.")
        },
        ..graphics!(
            "Effects",
            effects.ambient_occlusion,
            "Ambient occlusion",
            "Darkens creases and where things touch.",
            "ssao ao shading contact",
            |ui, s| choice(
                ui,
                "ambient occlusion",
                &mut s.graphics.effects.ambient_occlusion,
                &[
                    AmbientOcclusion::Off,
                    AmbientOcclusion::Low,
                    AmbientOcclusion::Medium,
                    AmbientOcclusion::High,
                    AmbientOcclusion::Ultra,
                ],
                |v| match v {
                    AmbientOcclusion::Off => "Off",
                    AmbientOcclusion::Low => "Low",
                    AmbientOcclusion::Medium => "Medium",
                    AmbientOcclusion::High => "High",
                    AmbientOcclusion::Ultra => "Ultra",
                }
                .to_owned()
            )
        )
    },
    graphics!(
        "Advanced",
        direct_drawing,
        "Draw calls",
        "Direct is faster in most maps. Indirect builds the draw calls on the graphics card. Culled does too and leaves out what is hidden behind other things, which pays in rooms and streets.",
        "direct indirect draw calls culling occlusion performance",
        |ui, s| {
            let calls = &mut s.graphics.direct_drawing;
            let current = match calls {
                DrawCalls::Direct => "Direct",
                DrawCalls::Indirect => "Indirect",
                DrawCalls::Culled => "Culled",
            };
            super::inspector::choice(ui, current, calls, || {
                vec![
                    ("Direct", DrawCalls::Direct),
                    ("Indirect", DrawCalls::Indirect),
                    ("Culled", DrawCalls::Culled),
                ]
            });
        }
    ),
    entry!(
        Snapping,
        snap_translate,
        "Move step",
        "Distance moves snap to while snapping is on.",
        "translate grid snap",
        |ui, s| step(ui, &mut s.snap_translate, 0.05, "")
    ),
    entry!(
        Snapping,
        snap_rotate,
        "Rotate step",
        "Angle rotations snap to while snapping is on.",
        "rotation angle snap",
        |ui, s| step(ui, &mut s.snap_rotate, 1.0, "°")
    ),
    entry!(
        Snapping,
        snap_scale,
        "Scale step",
        "Amount scaling snaps to while snapping is on.",
        "size snap",
        |ui, s| step(ui, &mut s.snap_scale, 0.01, "")
    ),
    entry!(
        Saving,
        autosave_minutes,
        "Autosave",
        "Saves the project every few minutes while it has unsaved changes.",
        "auto save backup interval minutes",
        |ui, s| {
            let mut on = s.autosave_minutes > 0;
            if theme::switch(ui, &mut on).changed() {
                s.autosave_minutes = if on { 5 } else { 0 };
            }
            if on {
                ui.add(
                    egui::DragValue::new(&mut s.autosave_minutes)
                        .range(1..=120)
                        .suffix(" min"),
                );
            }
        }
    ),
    entry!(
        Saving,
        live_save,
        "Live save",
        "Saves shortly after every change, so a running game shows it at once.",
        "hot reload game",
        |ui, s| toggle(ui, &mut s.live_save)
    ),
    entry!(
        Assets,
        assets_grid,
        "Tiles",
        "Shows assets as tiles with previews instead of rows.",
        "grid thumbnails previews view",
        |ui, s| toggle(ui, &mut s.assets_grid)
    ),
    entry!(
        Audio,
        preview_volume,
        "Preview volume",
        "How loud sounds are played from the asset browser and the inspector.",
        "sound loudness listen",
        |ui, s| {
            ui.add(theme::Slider::new(&mut s.preview_volume, 0.0..=1.0).fixed_decimals(2));
        }
    ),
    entry!(
        Audio,
        play_sounds,
        "Play placed sounds in the viewport",
        "Audio sources of the map are heard from the camera of the viewport.",
        "audio source spatial listen ambience",
        |ui, s| toggle(ui, &mut s.play_sounds)
    ),
    entry!(
        Assets,
        assets_tile,
        "Tile size",
        "Edge of a tile in the asset browser.",
        "thumbnail preview size",
        |ui, s| {
            ui.add(
                theme::Slider::new(&mut s.assets_tile, 64.0..=192.0)
                    .fixed_decimals(0)
                    .suffix(" px"),
            );
        }
    ),
    entry!(
        Assets,
        assets_sort,
        "Sort by",
        "Order of the assets in the browser.",
        "order sorting",
        |ui, s| choice(ui, "asset sort", &mut s.assets_sort, &Sort::ALL, |v| v
            .label()
            .to_owned())
    ),
    entry!(
        Assets,
        assets_descending,
        "Descending",
        "Reverses the order of the assets.",
        "reverse order sorting",
        |ui, s| toggle(ui, &mut s.assets_descending)
    ),
    entry!(
        Assets,
        text_editor,
        "Text editor",
        "The program that opens shaders and other text files, like `code --wait` or \
         `nvim`; `{file}` stands for the file, else it comes last. One that runs in a \
         terminal gets a terminal of its own. Empty takes $VISUAL or $EDITOR.",
        "open external program vim code shader edit terminal",
        |ui, s| {
            ui.add(
                egui::TextEdit::singleline(&mut s.text_editor)
                    .hint_text("$VISUAL / $EDITOR")
                    .desired_width(220.0),
            );
        }
    ),
    key!(
        "Editor",
        Undo,
        "Takes back the last change.",
        "shortcut hotkey keybinding back"
    ),
    key!(
        "Editor",
        Redo,
        "Does again what was taken back.",
        "shortcut hotkey keybinding again"
    ),
    key!(
        "Editor",
        Save,
        "Saves the project.",
        "shortcut hotkey keybinding write"
    ),
    key!(
        "Editor",
        Build,
        "Opens the build of the game.",
        "shortcut hotkey keybinding package export"
    ),
    key!(
        "Editor",
        Play,
        "Starts the game, or stops it.",
        "shortcut hotkey keybinding run start stop"
    ),
    key!(
        "Selection",
        Copy,
        "Copies what is selected, in the timeline the selected keys.",
        "shortcut hotkey keybinding clipboard"
    ),
    key!(
        "Selection",
        Paste,
        "Puts in what was copied.",
        "shortcut hotkey keybinding clipboard insert"
    ),
    key!(
        "Selection",
        Duplicate,
        "Copies what is selected next to itself.",
        "shortcut hotkey keybinding clone"
    ),
    key!(
        "Selection",
        SelectAll,
        "Selects all keys of the timeline.",
        "shortcut hotkey keybinding everything"
    ),
    key!(
        "Selection",
        Delete,
        "Removes what is selected.",
        "shortcut hotkey keybinding remove erase"
    ),
    key!(
        "Selection",
        Focus,
        "Moves the camera to what is selected.",
        "shortcut hotkey keybinding frame look at"
    ),
    key!(
        "Tools",
        Translate,
        "The gizmo moves.",
        "shortcut hotkey keybinding translate position gizmo"
    ),
    key!(
        "Tools",
        Rotate,
        "The gizmo turns.",
        "shortcut hotkey keybinding rotation gizmo"
    ),
    key!(
        "Tools",
        Scale,
        "The gizmo sizes.",
        "shortcut hotkey keybinding size gizmo"
    ),
    key!(
        "Tools",
        EditPath,
        "Edits the points of the selected path.",
        "shortcut hotkey keybinding spline points"
    ),
    key!(
        "Tools",
        BrushSmaller,
        "Shrinks the brush of the terrain.",
        "shortcut hotkey keybinding radius terraform"
    ),
    key!(
        "Tools",
        BrushLarger,
        "Grows the brush of the terrain.",
        "shortcut hotkey keybinding radius terraform"
    ),
    key!(
        "Tools",
        PlayClip,
        "Plays the open clip, or pauses it.",
        "shortcut hotkey keybinding animation pause"
    ),
    key!(
        "Tools",
        KeyBone,
        "Sets a key for the selected bone.",
        "shortcut hotkey keybinding animation keyframe"
    ),
    key!(
        "Tools",
        RemovePoint,
        "Removes the selected point of a path.",
        "shortcut hotkey keybinding spline delete"
    ),
    key!(
        "Camera",
        FlyForward,
        "Flies the camera ahead while held.",
        "shortcut hotkey keybinding move wasd"
    ),
    key!(
        "Camera",
        FlyBack,
        "Flies the camera back while held.",
        "shortcut hotkey keybinding move wasd"
    ),
    key!(
        "Camera",
        FlyLeft,
        "Flies the camera to the left while held.",
        "shortcut hotkey keybinding move wasd strafe"
    ),
    key!(
        "Camera",
        FlyRight,
        "Flies the camera to the right while held.",
        "shortcut hotkey keybinding move wasd strafe"
    ),
    key!(
        "Camera",
        FlyUp,
        "Flies the camera up while held.",
        "shortcut hotkey keybinding move rise"
    ),
    key!(
        "Camera",
        FlyDown,
        "Flies the camera down while held.",
        "shortcut hotkey keybinding move sink"
    ),
    key!(
        "Animation",
        PreviousFrame,
        "Moves the playhead a frame back.",
        "shortcut hotkey keybinding timeline step"
    ),
    key!(
        "Animation",
        NextFrame,
        "Moves the playhead a frame on.",
        "shortcut hotkey keybinding timeline step"
    ),
    key!(
        "Animation",
        PreviousKey,
        "Moves the playhead to the key before.",
        "shortcut hotkey keybinding timeline keyframe"
    ),
    key!(
        "Animation",
        NextKey,
        "Moves the playhead to the next key.",
        "shortcut hotkey keybinding timeline keyframe"
    ),
    key!(
        "Animation",
        ClipStart,
        "Moves the playhead to the start of the clip.",
        "shortcut hotkey keybinding timeline begin home"
    ),
    key!(
        "Animation",
        ClipEnd,
        "Moves the playhead to the end of the clip.",
        "shortcut hotkey keybinding timeline finish end"
    ),
    entry!(
        Agents,
        mcp_enabled,
        "Let agents in",
        "Serves the editor to agents and to the commands of mge_editor, over the model \
         context protocol. Only programs on this computer that know the token get in.",
        "mcp server claude ai model context protocol cli command remote",
        |ui, s| toggle(ui, &mut s.mcp_enabled)
    ),
    entry!(
        Agents,
        mcp_port,
        "Port",
        "Where the server answers over http. Zero takes any free port, a client started \
         with `mge_editor mcp` finds the editor either way.",
        "mcp http address endpoint",
        |ui, s| {
            ui.add(egui::DragValue::new(&mut s.mcp_port).speed(1.0));
        }
    ),
    Entry {
        category: Category::Agents,
        group: "",
        label: "Connection",
        help: "Copies what a client needs to its settings: the command that finds this \
               editor, or the address with the token. A new token locks out every client \
               that has the old one.",
        keywords: "mcp token secret url address config client copy",
        reload: false,
        blocked: |s| (!s.mcp_enabled).then_some("The server is off."),
        show: connection,
        same: |_, _| true,
        reset: |_, _| {},
    },
    Entry {
        category: Category::Agents,
        group: crate::agents::ui::GROUP,
        label: "Skill and server",
        help: "Gives the coding agents on this computer the skill that teaches them the \
               editor, and the server that lets them work in it. Agents not found by \
               themselves are added by their folder: settings of Claude Code, or a folder \
               named skills.",
        keywords: "agents skills claude codex gemini opencode copilot cursor windsurf install \
                   mcp server config folder",
        reload: false,
        blocked: |_| None,
        show: crate::agents::ui::buttons,
        same: |a, b| a.agent_dirs == b.agent_dirs,
        reset: |s, d| s.agent_dirs.clone_from(&d.agent_dirs),
    },
];

/// What a client is told, and where the server answers.
fn connection(ui: &mut egui::Ui, _: &mut Settings) {
    use crate::mcp;
    let status = mcp::status();
    if theme::icon_button(ui, icon::ARROWS_CLOCKWISE, "Make a new token").clicked() {
        mcp::discovery::renew_token();
    }
    if let Some(url) = &status.http_url
        && theme::icon_button(
            ui,
            icon::PLUGS_CONNECTED,
            "Copy the http client settings, with the token",
        )
        .clicked()
    {
        let config = serde_json::json!({"mcpServers": {crate::agents::SERVER: {
            "type": "http",
            "url": url,
            "headers": {"Authorization": format!("Bearer {}", mcp::discovery::token())},
        }}});
        ui.ctx()
            .copy_text(serde_json::to_string_pretty(&config).unwrap_or_default());
    }
    if theme::icon_button(
        ui,
        icon::COPY,
        "Copy the client settings that start `mge_editor mcp`",
    )
    .clicked()
    {
        let program = std::env::current_exe().unwrap_or_else(|_| "mge_editor".into());
        let config = serde_json::json!({"mcpServers": {crate::agents::SERVER: {
            "command": program,
            "args": ["mcp", "--project", status.project],
        }}});
        ui.ctx()
            .copy_text(serde_json::to_string_pretty(&config).unwrap_or_default());
    }
    let (text, color) = match (&status.error, &status.http_url) {
        (Some(error), _) => (error.clone(), theme::WARN),
        (None, Some(url)) => (
            url.trim_start_matches("http://").to_owned(),
            ui.visuals().text_color(),
        ),
        (None, None) => ("off".to_owned(), ui.visuals().weak_text_color()),
    };
    ui.add(egui::Label::new(egui::RichText::new(text).color(color).small()).truncate());
}

/// The keys of a command: a click waits for the next key and takes it.
fn keys_of(ui: &mut egui::Ui, s: &mut Settings, command: Command) {
    let waiting = egui::Id::new("settings waits for the key of");
    let waits = ui.data(|data| data.get_temp::<&'static str>(waiting)) == Some(command.name());
    if waits {
        match ui.input(keys::captured) {
            Some(Captured::Chord(chord)) => {
                s.keys.set(command, vec![chord]);
                ui.data_mut(|data| data.remove::<&'static str>(waiting));
            }
            Some(Captured::Cancelled) => ui.data_mut(|data| data.remove::<&'static str>(waiting)),
            None => {}
        }
    }
    let text = match s.keys.all_text(command) {
        _ if waits => "Press a key…".to_owned(),
        text if text.is_empty() => "No keys".to_owned(),
        text => text,
    };
    let button = egui::Button::new(text).selected(waits);
    let tip = "Click and press the keys of the command. Escape leaves them as they are.";
    if ui.add(button).on_hover_text(tip).clicked() {
        ui.data_mut(|data| match waits {
            true => data.remove::<&'static str>(waiting),
            false => {
                data.insert_temp(waiting, command.name());
            }
        });
    }
    if !s.keys.chords(command).is_empty()
        && theme::icon_button(ui, icon::X, "Take the keys from the command").clicked()
    {
        s.keys.set(command, Vec::new());
    }
    let shared: Vec<&str> = (s.keys.shared(command).into_iter())
        .map(Command::label)
        .collect();
    if !shared.is_empty() {
        ui.label(egui::RichText::new(icon::WARNING).color(theme::WARN))
            .on_hover_text(format!("Also the keys of: {}", shared.join(", ")));
    }
}

fn factor(ui: &mut egui::Ui, value: &mut f32) {
    ui.add(theme::Slider::new(value, 0.05..=3.0).fixed_decimals(2));
}

fn toggle(ui: &mut egui::Ui, value: &mut bool) {
    theme::switch(ui, value);
}

fn step(ui: &mut egui::Ui, value: &mut f32, speed: f64, suffix: &str) {
    ui.add(egui::DragValue::new(value).speed(speed).suffix(suffix));
}

fn choice<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    salt: &str,
    value: &mut T,
    options: &[T],
    text: impl Fn(T) -> String,
) {
    egui::ComboBox::from_id_salt(("settings", salt))
        .selected_text(text(*value))
        .width(ui.available_width().min(200.0))
        .show_ui(ui, |ui| {
            for &option in options {
                ui.selectable_value(value, option, text(option));
            }
        });
}

/// Row of text cells with one of them marked, as wide as there is room.
/// Returns the cell that was clicked.
fn segments(
    ui: &mut egui::Ui,
    salt: &str,
    current: Option<usize>,
    labels: &[&str],
) -> Option<usize> {
    let pad = 2.0;
    let width = ui.available_width().min(240.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, theme::CONTROL), Sense::hover());
    let id = ui.id().with(("segments", salt));
    let enabled = ui.is_enabled();
    let cell = vec2(
        (width - pad * 2.0) / labels.len() as f32,
        theme::CONTROL - pad * 2.0,
    );
    let cell_rect =
        |index: f32| Rect::from_min_size(rect.min + vec2(pad + cell.x * index, pad), cell);
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), theme::BG);
    if let Some(current) = current {
        let slide = ui
            .ctx()
            .animate_value_with_time(id.with("slide"), current as f32, 0.16);
        painter.rect_filled(
            cell_rect(slide),
            egui::CornerRadius::same(theme::RADIUS - 2),
            if enabled {
                theme::SURFACE_ACTIVE
            } else {
                theme::SURFACE
            },
        );
    }
    let mut clicked = None;
    for (index, label) in labels.iter().enumerate() {
        let item = cell_rect(index as f32);
        let response = ui.interact(item, id.with(index), Sense::click());
        if response.clicked() {
            clicked = Some(index);
        }
        let color = if !enabled {
            theme::TEXT_WEAK.gamma_multiply(0.6)
        } else if Some(index) == current {
            theme::TEXT_STRONG
        } else if response.hovered() {
            theme::TEXT
        } else {
            theme::TEXT_WEAK
        };
        ui.painter().text(
            item.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            egui::FontId::proportional(12.5),
            color,
        );
    }
    clicked
}

/// An entry the search let through, with the letters of its label that were hit.
struct Shown {
    index: usize,
    hits: Vec<usize>,
}

/// Entries matching the query, in the order of the list.
fn search(query: &str) -> Vec<Shown> {
    let mut fuzzy = Fuzzy::new(query);
    if fuzzy.is_empty() {
        return (0..ENTRIES.len())
            .map(|index| Shown {
                index,
                hits: Vec::new(),
            })
            .collect();
    }
    ENTRIES
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            if fuzzy.score(entry.label).is_some() {
                let hits = fuzzy.hits(entry.label);
                return Some(Shown { index, hits });
            }
            // the long texts only count where they hold every word, letters
            // scattered over a description would let nearly all through
            let all = format!(
                "{} {} {} {} {}",
                entry.label,
                entry.category.label(),
                entry.group,
                entry.keywords,
                entry.help
            )
            .to_lowercase();
            let words = query.to_lowercase();
            words
                .split_whitespace()
                .all(|word| all.contains(word))
                .then(|| Shown {
                    index,
                    hits: Vec::new(),
                })
        })
        .collect()
}

pub fn plugin(app: &mut App) {
    app.add_systems(Pass(Kind::Settings), ui);
}

fn ui(
    mut canvases: Query<(&mut Canvas, &mut EguiContext)>,
    mut editor: ResMut<Editor>,
    mut gizmo: ResMut<TransformGizmoSettings>,
) {
    let editor = &mut *editor;
    let before = editor.settings.clone();
    let mut close = false;
    windows::show(Kind::Settings, &mut canvases, 0, |ui| {
        close = body(ui, &mut editor.settings, &mut editor.settings_view);
    });
    if close {
        editor.show_settings = false;
    }

    if editor.settings != before {
        editor.settings = editor.settings.clone().clamped();
        // snapping that is on follows the new steps
        if gizmo.snap_translate.is_some() {
            super::set_snap(&mut gizmo, &editor.settings, true);
        }
    }
}

/// Returns whether the window asked to be closed.
fn body(ui: &mut egui::Ui, settings: &mut Settings, view: &mut SettingsView) -> bool {
    let full = ui.max_rect();
    let shown = search(&view.query);
    let compact = full.width() < COMPACT;
    let side = full.with_max_x(full.left() + if compact { SIDE_COMPACT } else { SIDE });
    let main = full.with_min_x(side.right() + 1.0);
    let footer_rect = main.with_min_y(main.bottom() - FOOTER);
    let page_rect = main.with_max_y(footer_rect.top());

    let painter = ui.painter();
    painter.rect_filled(side, 0.0, theme::PANEL);
    painter.vline(side.right() + 0.5, full.y_range(), (1.0, theme::BORDER));
    painter.hline(
        main.x_range(),
        footer_rect.top() + 0.5,
        (1.0, theme::BORDER),
    );

    let margin = if compact {
        vec2(8.0, 14.0)
    } else {
        vec2(12.0, 16.0)
    };
    part(ui, side.shrink2(margin), |ui| {
        sidebar(ui, view, &shown, compact);
    });
    let mut close = false;
    part(ui, page_rect, |ui| close = page(ui, settings, view, &shown));
    let mut opened = None;
    part(ui, footer_rect, |ui| opened = footer(ui, settings, view));
    ui.allocate_rect(full, Sense::hover());
    if let Some(folder) = opened
        && let Err(error) = open_folder(&folder)
    {
        bevy::log::warn!("could not open {}: {error}", folder.display());
    }
    close
}

/// Places the content in a centered column of readable width.
fn column(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    let pad = if width < 560.0 { 16.0 } else { 32.0 };
    let inner = (width - pad * 2.0).clamp(0.0, MAX_COLUMN);
    let offset = ((width - inner) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(offset);
        ui.vertical(|ui| {
            ui.set_width(inner);
            add(ui);
        });
    });
}

fn sidebar(ui: &mut egui::Ui, view: &mut SettingsView, shown: &[Shown], compact: bool) {
    let total = shown.len();
    let searching = !view.query.trim().is_empty();
    // a count says how many matches there are, without a search it is noise
    let note = |count: usize| {
        if searching {
            count.to_string()
        } else {
            String::new()
        }
    };
    let count_of = |category: Category| {
        shown
            .iter()
            .filter(|shown| ENTRIES[shown.index].category == category)
            .count()
    };
    if compact {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut on = view.category.is_none();
            if theme::icon_toggle(ui, &mut on, icon::STACK, "All settings").clicked() {
                view.category = None;
            }
            ui.add_space(4.0);
            for (at, category) in Category::ALL.into_iter().enumerate() {
                let mut on = view.category == Some(at);
                let tip = if searching {
                    format!("{} ({})", category.label(), count_of(category))
                } else {
                    category.label().to_owned()
                };
                if theme::icon_toggle(ui, &mut on, category.icon(), &tip).clicked() {
                    view.category = Some(at);
                }
            }
        });
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("Settings")
                .font(egui::FontId::new(13.0, theme::strong_family()))
                .color(theme::TEXT_WEAK),
        );
    });
    ui.add_space(10.0);
    egui::ScrollArea::vertical()
        .id_salt("settings side")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if theme::list_row_detail(
                ui,
                view.category.is_none(),
                0,
                icon::STACK,
                "All Settings",
                &note(total),
                total == 0,
            )
            .clicked()
            {
                view.category = None;
            }
            ui.add_space(6.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().hline(
                line.x_range(),
                line.center().y,
                egui::Stroke::new(1.0, theme::BORDER),
            );
            ui.add_space(6.0);
            for (at, category) in Category::ALL.into_iter().enumerate() {
                let count = count_of(category);
                let row = theme::list_row_detail(
                    ui,
                    view.category == Some(at),
                    0,
                    category.icon(),
                    category.label(),
                    &note(count),
                    count == 0,
                );
                if row.clicked() {
                    view.category = Some(at);
                }
            }
        });
}

/// Title, search and the settings of the chosen category. Returns whether
/// escape on an empty search closes the window.
fn page(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    view: &mut SettingsView,
    shown: &[Shown],
) -> bool {
    let wanted = view.category.and_then(|at| Category::ALL.get(at).copied());
    let visible: Vec<&Shown> = shown
        .iter()
        .filter(|shown| wanted.is_none_or(|wanted| ENTRIES[shown.index].category == wanted))
        .collect();
    let mut close = false;
    ui.add_space(22.0);
    column(ui, |ui| close = header(ui, view, wanted, visible.len()));
    ui.add_space(14.0);

    let defaults = Settings::default();
    egui::ScrollArea::vertical()
        .id_salt(("settings content", view.category))
        .auto_shrink(false)
        .show(ui, |ui| {
            column(ui, |ui| {
                if visible.is_empty() {
                    empty(ui, view);
                    return;
                }
                let mut first = true;
                for category in Category::ALL {
                    let rows: Vec<&&Shown> = visible
                        .iter()
                        .filter(|shown| ENTRIES[shown.index].category == category)
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    // the title already names a single category
                    if wanted.is_none() {
                        if !first {
                            ui.add_space(26.0);
                        }
                        group_title(ui, category);
                    }
                    let mut at = 0;
                    while at < rows.len() {
                        let group = ENTRIES[rows[at].index].group;
                        let end = rows[at..]
                            .iter()
                            .position(|shown| ENTRIES[shown.index].group != group)
                            .map_or(rows.len(), |more| at + more);
                        if !group.is_empty() {
                            if at > 0 || wanted.is_some() && !first {
                                ui.add_space(18.0);
                            }
                            caption(ui, group);
                        }
                        first = false;
                        card(ui, |ui| {
                            for (line, shown) in rows[at..end].iter().enumerate() {
                                row(
                                    ui,
                                    &ENTRIES[shown.index],
                                    &shown.hits,
                                    line == 0,
                                    settings,
                                    &defaults,
                                );
                            }
                            if group == crate::agents::ui::GROUP {
                                crate::agents::ui::list(ui, settings);
                            }
                        });
                        at = end;
                    }
                }
                ui.add_space(24.0);
            });
        });
    close
}

fn header(
    ui: &mut egui::Ui,
    view: &mut SettingsView,
    wanted: Option<Category>,
    count: usize,
) -> bool {
    let title = wanted.map_or("All Settings", Category::label);
    let query = view.query.trim().to_owned();
    let subtitle = match (count, query.is_empty()) {
        (_, true) => wanted
            .map_or(
                "Preferences of the editor, saved as they change.",
                Category::about,
            )
            .to_owned(),
        (1, false) => format!("1 match for “{query}”"),
        (n, false) => format!("{n} matches for “{query}”"),
    };
    let titles = |ui: &mut egui::Ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new(title)
                    .font(egui::FontId::new(18.0, theme::strong_family()))
                    .color(theme::TEXT_STRONG),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(subtitle)
                        .size(12.0)
                        .color(theme::TEXT_WEAK),
                )
                .truncate(),
            );
        });
    };
    let mut close = false;
    if ui.available_width() < 520.0 {
        titles(ui);
        ui.add_space(12.0);
        close = search_field(ui, view, ui.available_width());
    } else {
        ui.horizontal(|ui| {
            titles(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = search_field(ui, view, SEARCH_WIDTH);
            });
        });
    }
    close
}

/// Returns whether escape on an empty search closes the window.
fn search_field(ui: &mut egui::Ui, view: &mut SettingsView, width: f32) -> bool {
    let find = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F);
    if ui.input_mut(|input| input.consume_shortcut(&find)) {
        view.focus_search = true;
    }
    let was_empty = view.query.is_empty();
    let id = egui::Id::new("settings search");
    // the cursor is unbounded in a right to left layout, so reserve first
    let (slot, _) = ui.allocate_exact_size(vec2(width, theme::CONTROL + 4.0), Sense::hover());
    let field = ui.put(
        slot,
        egui::TextEdit::singleline(&mut view.query)
            .id(id)
            .margin(vec2(30.0, 6.0))
            .vertical_align(egui::Align::Center)
            .hint_text("Search settings"),
    );
    // the magnifier sits inside the field, the clear button at its end
    ui.painter().text(
        pos2(field.rect.left() + 15.0, field.rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon::MAGNIFYING_GLASS,
        theme::icon_font(14.0),
        if field.has_focus() {
            theme::ACCENT_HOVER
        } else {
            theme::TEXT_WEAK
        },
    );
    if !view.query.is_empty() {
        let at = Rect::from_center_size(
            pos2(
                field.rect.right() - theme::CONTROL / 2.0 - 2.0,
                field.rect.center().y,
            ),
            vec2(theme::CONTROL, theme::CONTROL),
        );
        let clear = ui
            .scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                theme::icon_button(ui, icon::X, "Clear the search")
            })
            .inner;
        if clear.clicked() {
            view.query.clear();
            view.focus_search = true;
        }
    }
    if std::mem::take(&mut view.focus_search) {
        field.request_focus();
    }
    let mut close = false;
    if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        if was_empty {
            close = true;
        } else {
            view.query.clear();
            view.focus_search = true;
        }
    }
    close
}

fn group_title(ui: &mut egui::Ui, category: Category) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(
            egui::RichText::new(category.icon())
                .font(theme::icon_font(15.0))
                .color(theme::ACCENT_HOVER),
        );
        ui.label(
            egui::RichText::new(category.label())
                .font(egui::FontId::new(14.0, theme::strong_family()))
                .color(theme::TEXT_STRONG),
        );
    });
    ui.add_space(10.0);
}

/// Quiet line above the card of a group.
fn caption(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(text)
                .font(egui::FontId::new(12.0, theme::strong_family()))
                .color(theme::TEXT_WEAK),
        );
    });
    ui.add_space(6.0);
}

/// Rounded box around the rows of one group.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::PANEL)
        .corner_radius(theme::RADIUS + 2)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

/// One setting: name and description left, its control in a column on the
/// right. Narrow windows put the control below the text.
fn row(
    ui: &mut egui::Ui,
    entry: &Entry,
    hits: &[usize],
    first: bool,
    s: &mut Settings,
    defaults: &Settings,
) {
    let modified = !(entry.same)(s, defaults);
    let blocked = (entry.blocked)(s);
    let full = ui.available_rect_before_wrap();
    let wide = full.width() >= WIDE_ROW;
    let pad = vec2(16.0, 11.0);
    let left = full.left() + pad.x;
    let right = full.right() - pad.x;
    let top = full.top() + pad.y;
    let control_width = (full.width() * 0.4).clamp(170.0, 260.0);
    let reset = theme::CONTROL;
    let text_right = if wide {
        right - reset - 8.0 - control_width - 16.0
    } else {
        right
    };
    // painted below the row once its size is known
    let background = ui.painter().add(egui::Shape::Noop);

    let text = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(left, top),
                    pos2(text_right.max(left + 60.0), full.bottom().max(top + 400.0)),
                ))
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| describe(ui, entry, hits, modified, blocked),
        )
        .response
        .rect;
    // the control sits flush right, its reset button just left of it
    let control = if wide {
        let height = text.height().max(theme::CONTROL);
        Rect::from_min_size(
            pos2(right - reset - 8.0 - control_width, top),
            vec2(reset + 8.0 + control_width, height),
        )
    } else {
        Rect::from_min_max(
            pos2(left, text.bottom() + 10.0),
            pos2(right, text.bottom() + 10.0 + theme::CONTROL),
        )
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(control)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().slider_width =
                (control.width() - reset - 8.0 - 70.0).clamp(60.0, 200.0);
            ui.add_enabled_ui(blocked.is_none(), |ui| {
                ui.set_max_width(control.width() - reset - 8.0);
                (entry.show)(ui, s);
            });
            if modified
                && theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Reset to default")
                    .clicked()
            {
                (entry.reset)(s, defaults);
            }
        },
    );

    let rect = Rect::from_min_max(
        full.min,
        pos2(full.right(), text.bottom().max(control.bottom()) + pad.y),
    );
    if !first {
        ui.painter()
            .hline(left..=right, rect.top(), (1.0, theme::BORDER));
    }
    if ui.rect_contains_pointer(rect) {
        ui.painter().set(
            background,
            egui::Shape::rect_filled(
                rect.shrink(3.0),
                egui::CornerRadius::same(theme::RADIUS),
                theme::SURFACE.gamma_multiply(0.45),
            ),
        );
    }
    ui.advance_cursor_after_rect(rect);
}

/// Name with its badges and the description below.
fn describe(
    ui: &mut egui::Ui,
    entry: &Entry,
    hits: &[usize],
    modified: bool,
    blocked: Option<&str>,
) {
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let color = if blocked.is_some() {
            theme::TEXT_WEAK
        } else if modified {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        };
        ui.label(theme::highlighted(entry.label, hits, color, 13.0));
        if modified {
            let (dot, response) = ui.allocate_exact_size(vec2(6.0, 14.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, theme::ACCENT);
            response.on_hover_text("Changed from the default");
        }
        if entry.reload {
            egui::Frame::new()
                .fill(theme::WARN.gamma_multiply(0.14))
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(6, 1))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Reload").size(10.5).color(theme::WARN));
                })
                .response
                .on_hover_text(
                    "Shows on what is loaded from now on, reopen the project to see it everywhere",
                );
        }
    });
    ui.add(
        egui::Label::new(
            egui::RichText::new(entry.help)
                .size(12.0)
                .color(theme::TEXT_WEAK),
        )
        .wrap(),
    );
    if let Some(reason) = blocked {
        ui.add(
            egui::Label::new(theme::with_icon(
                icon::INFO,
                reason,
                theme::WARN.gamma_multiply(0.85),
            ))
            .wrap(),
        );
    }
}

fn empty(ui: &mut egui::Ui, view: &mut SettingsView) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(icon::MAGNIFYING_GLASS)
                .font(theme::icon_font(32.0))
                .color(theme::TEXT_WEAK),
        );
        ui.add_space(10.0);
        ui.label(theme::strong("No settings found"));
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("Try other words, or search every category.")
                .size(12.0)
                .color(theme::TEXT_WEAK),
        );
        if view.category.is_some() {
            ui.add_space(12.0);
            if ui.button("Search All Categories").clicked() {
                view.category = None;
            }
        }
    });
}

/// File path and reset. Returns a folder to open.
fn footer(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    view: &mut SettingsView,
) -> Option<std::path::PathBuf> {
    let mut opened = None;
    let rect = ui.max_rect().shrink2(vec2(16.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let changed = *settings != Settings::default();
            view.confirm_reset &= changed;
            // the buttons come first so a narrow window cuts the path instead
            let buttons = if view.confirm_reset { 300.0 } else { 110.0 };
            let path_width = (ui.available_width() - buttons - 12.0).max(0.0);
            ui.allocate_ui_with_layout(
                vec2(path_width, theme::CONTROL),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let Some(file) = Settings::file() else {
                        return;
                    };
                    if theme::icon_button(
                        ui,
                        icon::FOLDER_OPEN,
                        "Open the folder of the settings file",
                    )
                    .clicked()
                    {
                        opened = file.parent().map(|folder| folder.to_owned());
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(file.display().to_string())
                                .size(11.5)
                                .color(theme::TEXT_WEAK),
                        )
                        .truncate(),
                    )
                    .on_hover_text("Changes are saved automatically");
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if view.confirm_reset {
                    if theme::danger_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Reset").clicked() {
                        *settings = Settings::default();
                        view.confirm_reset = false;
                    }
                    if ui.button("Cancel").clicked()
                        || ui.input(|input| input.key_pressed(egui::Key::Escape))
                    {
                        view.confirm_reset = false;
                    }
                    ui.label(
                        egui::RichText::new("Reset every setting?")
                            .size(12.0)
                            .color(theme::TEXT),
                    );
                    return;
                }
                let reset = ui.add_enabled(
                    changed,
                    egui::Button::new(theme::with_icon(
                        icon::ARROW_COUNTER_CLOCKWISE,
                        "Reset All",
                        theme::TEXT,
                    )),
                );
                if reset
                    .on_hover_text("Puts every setting back to its default")
                    .clicked()
                {
                    view.confirm_reset = true;
                }
            });
        },
    );
    opened
}

fn open_folder(folder: &std::path::Path) -> std::io::Result<()> {
    crate::opener::reveal(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lays the window out headless at several sizes and searches.
    #[test]
    fn body_lays_out_at_any_size() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        for (width, height) in [(900.0, 600.0), (600.0, 400.0), (380.0, 300.0)] {
            for query in ["", "zoom", "nothing like this"] {
                for category in [None, Some(0)] {
                    let mut settings = Settings {
                        fly_speed: 2.0,
                        ..Settings::default()
                    };
                    // rows that are blocked lay out as well
                    settings.graphics.shadows.enabled = false;
                    settings.graphics.effects.hdr = false;
                    let mut view = SettingsView {
                        query: query.into(),
                        category,
                        ..Default::default()
                    };
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, height))),
                        ..Default::default()
                    };
                    for _ in 0..2 {
                        ctx.run_ui(input.clone(), |ui| {
                            body(ui, &mut settings, &mut view);
                        })
                        .textures_delta
                        .clear();
                    }
                }
            }
        }
    }

    #[test]
    fn entries_reset_to_their_defaults() {
        let defaults = Settings::default();
        let mut changed = Settings {
            look_sensitivity: 2.0,
            invert_y: true,
            autosave_minutes: 10,
            assets_sort: Sort::Size,
            ..Default::default()
        };
        changed.graphics.apply_preset(GraphicsPreset::Low);
        for entry in ENTRIES {
            assert!((entry.same)(&defaults, &defaults), "{}", entry.label);
            (entry.reset)(&mut changed, &defaults);
        }
        assert_eq!(changed, defaults);
    }

    #[test]
    fn search_finds_settings_by_label_and_keyword() {
        let labels = |query| -> Vec<&str> {
            search(query)
                .into_iter()
                .map(|shown| ENTRIES[shown.index].label)
                .collect()
        };
        assert!(labels("fov").contains(&"Field of view"));
        assert!(labels("look sens").contains(&"Look sensitivity"));
        assert!(labels("autosave").contains(&"Autosave"));
        assert!(labels("tearing").contains(&"VSync"));
        assert!(labels("msaa").contains(&"Anti-aliasing"));
        assert!(labels("ultra").contains(&"Preset"));
        assert!(labels("xyzzy").is_empty());
        assert_eq!(labels("").len(), ENTRIES.len());
        // letters hit in the label are marked
        let shown = search("fly");
        let fly = shown
            .iter()
            .find(|shown| ENTRIES[shown.index].label == "Fly speed")
            .unwrap();
        assert_eq!(fly.hits, vec![0, 1, 2]);
    }

    #[test]
    fn graphics_rows_follow_presets_and_what_blocks_them() {
        let find = |label: &str| ENTRIES.iter().find(|entry| entry.label == label).unwrap();
        let mut settings = Settings::default();
        assert_eq!((find("Bloom").blocked)(&settings), None);
        settings.graphics.apply_preset(GraphicsPreset::Low);
        assert!((find("Bloom").blocked)(&settings).is_some());
        assert_eq!((find("Ambient occlusion").blocked)(&settings), None);
        assert!((find("Auto exposure").blocked)(&settings).is_some());
        assert_eq!((find("Light shafts").blocked)(&settings), None);
        settings.graphics.shadows.enabled = false;
        assert!((find("Shadow resolution").blocked)(&settings).is_some());
        // every graphics setting sits in a group, groups are not torn apart
        let groups: Vec<&str> = ENTRIES
            .iter()
            .filter(|entry| entry.category == Category::Graphics)
            .map(|entry| entry.group)
            .collect();
        assert!(groups.iter().all(|group| !group.is_empty()));
        let mut seen = groups.clone();
        seen.dedup();
        let mut unique = seen.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(seen.len(), unique.len());
    }
}
