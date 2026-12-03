//! Window with the preferences of the editor, laid out like the asset browser.

use bevy::gizmos::transform_gizmo::TransformGizmoSettings;
use bevy_egui::egui::{self, Rect, Sense, pos2, vec2};

use crate::{
    browse::{Fuzzy, Sort},
    settings::Settings,
    state::{Editor, SettingsView},
    theme::{self, icon},
};

use super::assets::part;

const SIDE: f32 = 170.0;
const ROW: f32 = theme::CONTROL;
const CONTROL_WIDTH: f32 = 180.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    Mouse,
    Camera,
    Viewport,
    Snapping,
    Saving,
    Assets,
}

impl Category {
    const ALL: [Category; 6] = [
        Category::Mouse,
        Category::Camera,
        Category::Viewport,
        Category::Snapping,
        Category::Saving,
        Category::Assets,
    ];

    fn label(self) -> &'static str {
        match self {
            Category::Mouse => "Mouse",
            Category::Camera => "Camera",
            Category::Viewport => "Viewport",
            Category::Snapping => "Snapping",
            Category::Saving => "Saving",
            Category::Assets => "Asset Browser",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Category::Mouse => icon::MOUSE,
            Category::Camera => icon::VIDEO_CAMERA,
            Category::Viewport => icon::MONITOR,
            Category::Snapping => icon::MAGNET,
            Category::Saving => icon::FLOPPY_DISK,
            Category::Assets => icon::FOLDER_SIMPLE,
        }
    }
}

/// One setting: how it is found, shown and reset.
struct Entry {
    category: Category,
    label: &'static str,
    help: &'static str,
    /// Extra words the search knows it by.
    keywords: &'static str,
    /// Only read when the editor starts.
    restart: bool,
    show: fn(&mut egui::Ui, &mut Settings),
    same: fn(&Settings, &Settings) -> bool,
    reset: fn(&mut Settings, &Settings),
}

macro_rules! entry {
    ($category:ident, $field:ident, $label:literal, $help:literal, $keywords:literal, $restart:literal, $show:expr) => {
        Entry {
            category: Category::$category,
            label: $label,
            help: $help,
            keywords: $keywords,
            restart: $restart,
            show: $show,
            same: |a, b| a.$field == b.$field,
            reset: |s, defaults| s.$field = defaults.$field.clone(),
        }
    };
}

const ENTRIES: &[Entry] = &[
    entry!(
        Mouse,
        look_sensitivity,
        "Look sensitivity",
        "How fast the camera turns while the right button is held.",
        "mouse rotate turn speed",
        false,
        |ui, s| factor(ui, &mut s.look_sensitivity)
    ),
    entry!(
        Mouse,
        invert_y,
        "Invert Y",
        "Moving the mouse up looks down.",
        "vertical flip look",
        false,
        |ui, s| toggle(ui, &mut s.invert_y)
    ),
    entry!(
        Mouse,
        pan_sensitivity,
        "Pan sensitivity",
        "How far the camera moves while dragging with the middle button.",
        "middle drag move",
        false,
        |ui, s| factor(ui, &mut s.pan_sensitivity)
    ),
    entry!(
        Mouse,
        wheel_sensitivity,
        "Wheel sensitivity",
        "What one step of the mouse wheel does.",
        "scroll zoom",
        false,
        |ui, s| factor(ui, &mut s.wheel_sensitivity)
    ),
    entry!(
        Camera,
        fly_speed,
        "Fly speed",
        "Speed a camera starts with, the wheel changes it while flying.",
        "move wasd velocity",
        false,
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
        false,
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
        false,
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
        false,
        |ui, s| toggle(ui, &mut s.show_coordinates)
    ),
    entry!(
        Viewport,
        show_grid,
        "Show grid",
        "Ground grid in 3D maps.",
        "floor lines",
        false,
        |ui, s| toggle(ui, &mut s.show_grid)
    ),
    entry!(
        Viewport,
        vsync,
        "VSync",
        "Waits for the display: no tearing and less power, a little more latency.",
        "vertical sync tearing fps frame rate",
        false,
        |ui, s| toggle(ui, &mut s.vsync)
    ),
    entry!(
        Viewport,
        anisotropy,
        "Texture filtering",
        "Anisotropic filtering of tiled textures, lower is faster on weak graphics cards.",
        "anisotropic quality performance",
        true,
        |ui, s| choice(
            ui,
            "anisotropy",
            &mut s.anisotropy,
            &[1, 2, 4, 8, 16],
            |v| format!("{v}×")
        )
    ),
    entry!(
        Viewport,
        terrain_texture_size,
        "Terrain textures",
        "Largest edge of the terrain layer textures, smaller needs less graphics memory.",
        "resolution memory vram quality",
        true,
        |ui, s| choice(
            ui,
            "terrain textures",
            &mut s.terrain_texture_size,
            &[128, 256, 512, 1024],
            |v| format!("{v} px")
        )
    ),
    entry!(
        Viewport,
        fast_materials,
        "Fast materials",
        "Blended materials dither and terrain drops weak layers.",
        "performance quality speed",
        true,
        |ui, s| toggle(ui, &mut s.fast_materials)
    ),
    entry!(
        Snapping,
        snap_translate,
        "Move step",
        "Distance moves snap to while snapping is on.",
        "translate grid snap",
        false,
        |ui, s| step(ui, &mut s.snap_translate, 0.05, "")
    ),
    entry!(
        Snapping,
        snap_rotate,
        "Rotate step",
        "Angle rotations snap to while snapping is on.",
        "rotation angle snap",
        false,
        |ui, s| step(ui, &mut s.snap_rotate, 1.0, "°")
    ),
    entry!(
        Snapping,
        snap_scale,
        "Scale step",
        "Amount scaling snaps to while snapping is on.",
        "size snap",
        false,
        |ui, s| step(ui, &mut s.snap_scale, 0.01, "")
    ),
    entry!(
        Saving,
        autosave_minutes,
        "Autosave",
        "Saves the project every few minutes while it has unsaved changes.",
        "auto save backup interval minutes",
        false,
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
        Assets,
        assets_grid,
        "Tiles",
        "Shows assets as tiles with previews instead of rows.",
        "grid thumbnails previews view",
        false,
        |ui, s| toggle(ui, &mut s.assets_grid)
    ),
    entry!(
        Assets,
        assets_tile,
        "Tile size",
        "Edge of a tile in the asset browser.",
        "thumbnail preview size",
        false,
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
        false,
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
        false,
        |ui, s| toggle(ui, &mut s.assets_descending)
    ),
];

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
        .width(120.0)
        .show_ui(ui, |ui| {
            for &option in options {
                ui.selectable_value(value, option, text(option));
            }
        });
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
            let all = format!(
                "{} {} {} {}",
                entry.label,
                entry.category.label(),
                entry.keywords,
                entry.help
            );
            fuzzy.score(&all).map(|_| Shown {
                index,
                hits: Vec::new(),
            })
        })
        .collect()
}

pub fn window(ctx: &egui::Context, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    if !editor.show_settings {
        return;
    }
    let before = editor.settings.clone();
    let mut open = true;
    let mut close = false;
    egui::Window::new("Settings")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([720.0, 500.0])
        .min_size([460.0, 300.0])
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            close = body(ui, &mut editor.settings, &mut editor.settings_view);
        });
    editor.show_settings = open && !close;

    if editor.settings != before {
        editor.settings = editor.settings.clone().clamped();
        // snapping that is on follows the new steps
        if gizmo.snap_translate.is_some() {
            super::set_snap(gizmo, &editor.settings, true);
        }
    }
}

/// Returns whether the window asked to be closed.
fn body(ui: &mut egui::Ui, settings: &mut Settings, view: &mut SettingsView) -> bool {
    let close = toolbar(ui, view);
    ui.add_space(6.0);

    let shown = search(&view.query);
    let mut rest = ui.available_rect_before_wrap();
    if !rest.height().is_finite() {
        rest.set_height(440.0);
    }
    let footer_rect = Rect::from_min_max(pos2(rest.left(), rest.bottom() - ROW), rest.max);
    let body = Rect::from_min_max(rest.min, pos2(rest.right(), footer_rect.top() - 6.0));
    let side = body.with_max_x(body.left() + SIDE);
    let main = body.with_min_x(side.right() + 9.0);

    part(ui, side, |ui| sidebar(ui, view, &shown));
    ui.painter()
        .vline(side.right() + 4.0, body.y_range(), (1.0, theme::BORDER));
    part(ui, main, |ui| content(ui, settings, view, &shown));
    ui.painter().hline(
        rest.x_range(),
        footer_rect.top() - 3.0,
        (1.0, theme::BORDER),
    );
    let mut opened = None;
    part(ui, footer_rect, |ui| opened = footer(ui, settings));
    ui.allocate_rect(rest, Sense::hover());
    if let Some(folder) = opened
        && let Err(error) = open_folder(&folder)
    {
        bevy::log::warn!("could not open {}: {error}", folder.display());
    }
    close
}

/// Search field. Returns whether escape on an empty search closes the window.
fn toolbar(ui: &mut egui::Ui, view: &mut SettingsView) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let find = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F);
        if ui.input_mut(|input| input.consume_shortcut(&find)) {
            view.focus_search = true;
        }
        let was_empty = view.query.is_empty();
        let field = ui.add(
            egui::TextEdit::singleline(&mut view.query)
                .desired_width((ui.available_width() - theme::CONTROL - 4.0).min(360.0))
                .hint_text(theme::with_icon(
                    icon::MAGNIFYING_GLASS,
                    "Search settings",
                    theme::TEXT_WEAK,
                )),
        );
        if std::mem::take(&mut view.focus_search) {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            if was_empty {
                close = true;
            } else {
                view.query.clear();
                view.focus_search = true;
            }
        }
        if !view.query.is_empty() && theme::icon_button(ui, icon::X, "Clear the search").clicked() {
            view.query.clear();
            view.focus_search = true;
        }
    });
    close
}

fn sidebar(ui: &mut egui::Ui, view: &mut SettingsView, shown: &[Shown]) {
    egui::ScrollArea::vertical()
        .id_salt("settings side")
        .auto_shrink(false)
        .show(ui, |ui| {
            let total = shown.len();
            if theme::list_row_detail(
                ui,
                view.category.is_none(),
                0,
                icon::STACK,
                "All",
                &total.to_string(),
                total == 0,
            )
            .clicked()
            {
                view.category = None;
            }
            for (at, category) in Category::ALL.into_iter().enumerate() {
                let count = shown
                    .iter()
                    .filter(|shown| ENTRIES[shown.index].category == category)
                    .count();
                let row = theme::list_row_detail(
                    ui,
                    view.category == Some(at),
                    0,
                    category.icon(),
                    category.label(),
                    &count.to_string(),
                    count == 0,
                );
                if row.clicked() {
                    view.category = Some(at);
                }
            }
        });
}

fn content(ui: &mut egui::Ui, settings: &mut Settings, view: &mut SettingsView, shown: &[Shown]) {
    let defaults = Settings::default();
    let wanted = view.category.and_then(|at| Category::ALL.get(at).copied());
    egui::ScrollArea::vertical()
        .id_salt("settings content")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            let mut any = false;
            for category in Category::ALL {
                if wanted.is_some_and(|wanted| wanted != category) {
                    continue;
                }
                let mut rows = shown
                    .iter()
                    .filter(|shown| ENTRIES[shown.index].category == category)
                    .peekable();
                if rows.peek().is_none() {
                    continue;
                }
                any = true;
                theme::section(ui, category.label());
                for shown in rows {
                    row(ui, &ENTRIES[shown.index], &shown.hits, settings, &defaults);
                }
                ui.add_space(6.0);
            }
            if !any {
                empty(ui, view);
            }
        });
}

fn row(ui: &mut egui::Ui, entry: &Entry, hits: &[usize], s: &mut Settings, defaults: &Settings) {
    let width = ui.available_width();
    let label_width = (width - CONTROL_WIDTH - theme::CONTROL - 16.0).clamp(140.0, 340.0);
    let modified = !(entry.same)(s, defaults);
    let inner = ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(label_width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(label_width);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let color = if modified {
                        theme::TEXT_STRONG
                    } else {
                        theme::TEXT
                    };
                    ui.label(theme::highlighted(entry.label, hits, color, 13.0));
                    if entry.restart {
                        ui.label(
                            egui::RichText::new(icon::ARROWS_CLOCKWISE)
                                .font(theme::icon_font(12.0))
                                .color(theme::WARN),
                        )
                        .on_hover_text("Takes effect after a restart of the editor");
                    }
                });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(entry.help)
                            .size(11.5)
                            .color(theme::TEXT_WEAK),
                    )
                    .wrap(),
                );
            },
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = CONTROL_WIDTH - 60.0;
            (entry.show)(ui, s);
            if modified
                && theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Reset to default")
                    .clicked()
            {
                (entry.reset)(s, defaults);
            }
        });
    });
    // a modified setting is marked at its left edge
    if modified {
        let rect = inner.response.rect;
        ui.painter().vline(
            rect.left() - 5.0,
            rect.y_range().shrink(4.0),
            (2.0, theme::ACCENT),
        );
    }
    ui.add_space(8.0);
}

fn empty(ui: &mut egui::Ui, view: &mut SettingsView) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(icon::MAGNIFYING_GLASS)
                .font(theme::icon_font(28.0))
                .color(theme::TEXT_WEAK),
        );
        ui.add_space(6.0);
        ui.label(theme::strong(format!(
            "No settings match “{}”",
            view.query.trim()
        )));
        if view.category.is_some() {
            ui.add_space(4.0);
            if ui.button("Search all categories").clicked() {
                view.category = None;
            }
        }
    });
}

/// File path and reset. Returns a folder to open.
fn footer(ui: &mut egui::Ui, settings: &mut Settings) -> Option<std::path::PathBuf> {
    let mut opened = None;
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if let Some(file) = Settings::file() {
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
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let changed = *settings != Settings::default();
            let reset = ui.add_enabled_ui(changed, |ui| {
                ui.button(theme::with_icon(
                    icon::ARROW_COUNTER_CLOCKWISE,
                    "Reset All",
                    theme::TEXT,
                ))
            });
            if reset
                .inner
                .on_hover_text("Puts every setting back to its default")
                .clicked()
            {
                *settings = Settings::default();
            }
        });
    });
    opened
}

fn open_folder(folder: &std::path::Path) -> std::io::Result<()> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(folder)
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
