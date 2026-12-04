//! Window of its own with the preferences of the editor, laid out like the asset browser.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    ecs::schedule::ScheduleLabel,
    gizmos::transform_gizmo::TransformGizmoSettings,
    prelude::*,
    window::{WindowCloseRequested, WindowRef, WindowResizeConstraints, WindowResolution},
};
use bevy_egui::{
    EguiContext, EguiSchedule,
    egui::{self, Rect, Sense, pos2, vec2},
};

use crate::{
    browse::{Fuzzy, Sort},
    settings::Settings,
    state::{Editor, SettingsView},
    theme::{self, icon},
};

use super::assets::part;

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
        Viewport,
        msaa,
        "Anti-aliasing",
        "Samples per pixel, fewer is faster on large viewports.",
        "msaa multisampling edges quality performance",
        false,
        |ui, s| choice(ui, "msaa", &mut s.msaa, &[1, 2, 4], |v| match v {
            1 => "Off".to_string(),
            v => format!("{v}×"),
        })
    ),
    entry!(
        Viewport,
        shadow_cascades,
        "Sun shadow cascades",
        "Every cascade draws the map once more, fewer is faster and coarser in the distance.",
        "shadows quality performance directional",
        false,
        |ui, s| choice(ui, "shadow cascades", &mut s.shadow_cascades, &[1, 2, 3, 4], |v| {
            v.to_string()
        })
    ),
    entry!(
        Viewport,
        shadow_distance,
        "Sun shadow distance",
        "How far from the camera the sun casts shadows, nearer makes them sharper.",
        "shadows range quality directional",
        false,
        |ui, s| {
            ui.add(theme::Slider::new(&mut s.shadow_distance, 20.0..=500.0).suffix(" m"));
        }
    ),
    entry!(
        Viewport,
        shadow_map_size,
        "Shadow resolution",
        "Edge of a shadow map of the sun and of spot lights.",
        "shadows quality memory vram performance",
        false,
        |ui, s| choice(
            ui,
            "shadow map",
            &mut s.shadow_map_size,
            &[512, 1024, 2048, 4096],
            |v| format!("{v} px")
        )
    ),
    entry!(
        Viewport,
        local_shadows,
        "Lights with shadows",
        "Spot and point lights casting shadows at once, the nearest win. Every one draws the map again.",
        "shadows spot point lights budget performance",
        false,
        |ui, s| choice(
            ui,
            "local shadows",
            &mut s.local_shadows,
            &[0, 1, 2, 4, 8],
            |v| match v {
                0 => "All".to_string(),
                v => v.to_string(),
            }
        )
    ),
    entry!(
        Viewport,
        direct_drawing,
        "Direct drawing",
        "Draws meshes without building the draw calls on the graphics card, which is faster in most maps.",
        "indirect draw calls culling occlusion performance",
        false,
        |ui, s| toggle(ui, &mut s.direct_drawing)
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
        .width(ui.available_width().min(200.0))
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

/// Egui pass of the settings window.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SettingsPass;

/// The operating system window the settings are shown in.
#[derive(Component)]
pub struct SettingsWindow;

#[derive(Component)]
struct SettingsCamera;

pub fn plugin(app: &mut App) {
    app.add_systems(Update, open_or_close)
        .add_systems(SettingsPass, ui);
}

/// Follows `show_settings` with a window of its own.
fn open_or_close(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    windows: Query<Entity, With<SettingsWindow>>,
    cameras: Query<Entity, With<SettingsCamera>>,
    mut closed: MessageReader<WindowCloseRequested>,
) {
    if closed.read().any(|close| windows.contains(close.window)) {
        editor.show_settings = false;
    }
    let open = windows.iter().next();
    match (editor.show_settings, open) {
        (true, None) => {
            let window = commands
                .spawn((
                    SettingsWindow,
                    Window {
                        title: "Settings".to_owned(),
                        // lets window managers pick it out, e.g. to float it
                        name: Some("mge-settings".to_owned()),
                        resolution: WindowResolution::new(900, 600),
                        resize_constraints: WindowResizeConstraints {
                            min_width: 380.0,
                            min_height: 300.0,
                            ..default()
                        },
                        ..default()
                    },
                ))
                .id();
            commands.spawn((
                SettingsCamera,
                Camera2d,
                RenderLayers::none(),
                Camera {
                    clear_color: ClearColorConfig::Custom(Color::srgb_u8(
                        theme::BG.r(),
                        theme::BG.g(),
                        theme::BG.b(),
                    )),
                    ..default()
                },
                RenderTarget::Window(WindowRef::Entity(window)),
                EguiSchedule::new(SettingsPass),
            ));
            editor.settings_view.focus_search = true;
        }
        (false, Some(window)) => {
            commands.entity(window).despawn();
            for camera in &cameras {
                commands.entity(camera).despawn();
            }
        }
        _ => {}
    }
}

fn ui(
    mut contexts: Query<(Entity, &mut EguiContext), With<SettingsCamera>>,
    mut editor: ResMut<Editor>,
    mut gizmo: ResMut<TransformGizmoSettings>,
    mut themed: Local<Option<Entity>>,
) {
    let Ok((camera, mut context)) = contexts.single_mut() else {
        return;
    };
    let ctx = context.get_mut().clone();
    // every new window brings a new context
    if *themed != Some(camera) {
        theme::apply(&ctx);
        *themed = Some(camera);
        // new fonts are only bound from the next pass on
        return;
    }
    let editor = &mut *editor;
    let before = editor.settings.clone();
    let mut root = egui::Ui::new(
        ctx.clone(),
        "settings root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    let mut close = false;
    egui::CentralPanel::default()
        .frame(theme::bar(theme::BG, egui::Margin::ZERO))
        .show(&mut root, |ui| {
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
    part(ui, footer_rect, |ui| opened = footer(ui, settings));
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
                let tip = format!("{} ({})", category.label(), count_of(category));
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
                .font(egui::FontId::new(16.0, theme::strong_family()))
                .color(theme::TEXT_STRONG),
        );
    });
    ui.add_space(14.0);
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
                "All",
                &total.to_string(),
                total == 0,
            )
            .clicked()
            {
                view.category = None;
            }
            ui.add_space(6.0);
            for (at, category) in Category::ALL.into_iter().enumerate() {
                let count = count_of(category);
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
                            ui.add_space(22.0);
                        }
                        group_title(ui, category);
                    }
                    first = false;
                    card(ui, |ui| {
                        for (at, shown) in rows.into_iter().enumerate() {
                            row(
                                ui,
                                &ENTRIES[shown.index],
                                &shown.hits,
                                at == 0,
                                settings,
                                &defaults,
                            );
                        }
                    });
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
        (1, true) => "1 setting".to_owned(),
        (n, true) => format!("{n} settings"),
        (1, false) => format!("1 match for “{query}”"),
        (n, false) => format!("{n} matches for “{query}”"),
    };
    let titles = |ui: &mut egui::Ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new(title)
                    .font(egui::FontId::new(20.0, theme::strong_family()))
                    .color(theme::TEXT_STRONG),
            );
            ui.label(
                egui::RichText::new(subtitle)
                    .size(12.0)
                    .color(theme::TEXT_WEAK),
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
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(category.icon())
                .font(theme::icon_font(14.0))
                .color(theme::TEXT_WEAK),
        );
        ui.label(
            egui::RichText::new(category.label())
                .font(egui::FontId::new(13.0, theme::strong_family()))
                .color(theme::TEXT),
        );
    });
    ui.add_space(8.0);
}

/// Rounded box around the rows of one category.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke((1.0, theme::BORDER))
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
    let full = ui.available_rect_before_wrap();
    let wide = full.width() >= WIDE_ROW;
    let pad = vec2(16.0, 12.0);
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
            |ui| describe(ui, entry, hits, modified),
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
            ui.scope(|ui| {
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
                theme::SURFACE.gamma_multiply(0.5),
            ),
        );
    }
    ui.advance_cursor_after_rect(rect);
}

/// Name with its badges and the description below.
fn describe(ui: &mut egui::Ui, entry: &Entry, hits: &[usize], modified: bool) {
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let color = if modified {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        };
        ui.label(theme::highlighted(entry.label, hits, color, 13.5));
        if modified {
            let (dot, response) = ui.allocate_exact_size(vec2(6.0, 14.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, theme::ACCENT);
            response.on_hover_text("Changed from the default");
        }
        if entry.restart {
            egui::Frame::new()
                .fill(theme::WARN.gamma_multiply(0.14))
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(6, 1))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Restart").size(10.5).color(theme::WARN));
                })
                .response
                .on_hover_text("Takes effect after a restart of the editor");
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
fn footer(ui: &mut egui::Ui, settings: &mut Settings) -> Option<std::path::PathBuf> {
    let mut opened = None;
    let rect = ui.max_rect().shrink2(vec2(16.0, 0.0));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let changed = *settings != Settings::default();
            // the reset comes first so a narrow window cuts the path instead
            let reset_width = 110.0;
            let path_width = (ui.available_width() - reset_width - 12.0).max(0.0);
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
                    *settings = Settings::default();
                }
            });
        },
    );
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
                    let mut view = SettingsView {
                        query: query.into(),
                        category,
                        focus_search: false,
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
