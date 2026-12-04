//! Editor interface: toolbar, docked tabs and shortcuts.

mod anim;
mod anim_graph;
mod assets;
mod collider;
mod color;
mod curves;
mod hierarchy;
mod import;
mod inspector;
mod lod;
mod material;
pub mod settings;
mod sky;
mod terraform;
mod timeline;
mod viewport;

use bevy::{
    gizmos::transform_gizmo::{TransformGizmoMode, TransformGizmoSettings, TransformGizmoSpace},
    input::keyboard::Key,
    math::{Vec2, Vec3},
    prelude::*,
    window::{PrimaryWindow, WindowCloseRequested},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use mge_format::{CameraDef, ComponentDef, LightDef, LightKind, MapKind, MeshDef, MeshShape, Rgba};

use crate::{
    collider::Picked,
    recent::{Pick, ProjectDialog, Recent, display_name, relaunch},
    settings::Settings,
    state::{Doomed, Editor, ImportPick, Leave, Rename, RenameTarget},
    terraform::{MAX_RADIUS, MIN_RADIUS},
    theme,
    workspace::{self, Workspace},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Viewport,
    Hierarchy,
    Inspector,
    Sky,
    Assets,
    TerrainTools,
    TerrainLayers,
    ColliderParts,
    ColliderSettings,
    LodLevels,
    LodSettings,
    AnimBones,
    AnimClips,
    AnimInspector,
    AnimTimeline,
    AnimGraph,
}

/// One layout of panels for every workspace.
#[derive(Resource)]
struct Dock {
    scene: DockState<Tab>,
    terraform: DockState<Tab>,
    collider: DockState<Tab>,
    lod: DockState<Tab>,
    animation: DockState<Tab>,
}

impl Default for Dock {
    fn default() -> Self {
        let mut state = DockState::new(vec![Tab::Viewport]);
        let surface = state.main_surface_mut();
        let [center, _] =
            surface.split_right(NodeIndex::root(), 0.78, vec![Tab::Inspector, Tab::Sky]);
        let [center, _] = surface.split_left(center, 0.2, vec![Tab::Hierarchy]);
        surface.split_below(center, 0.78, vec![Tab::Assets]);

        let mut terraform = DockState::new(vec![Tab::Viewport]);
        let surface = terraform.main_surface_mut();
        let [_, tools] = surface.split_right(NodeIndex::root(), 0.76, vec![Tab::TerrainTools]);
        surface.split_below(tools, 0.55, vec![Tab::TerrainLayers]);

        let mut collider = DockState::new(vec![Tab::Viewport]);
        let surface = collider.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.74, vec![Tab::ColliderSettings]);
        surface.split_left(center, 0.24, vec![Tab::ColliderParts]);

        let mut lod = DockState::new(vec![Tab::Viewport]);
        let surface = lod.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.74, vec![Tab::LodSettings]);
        surface.split_left(center, 0.24, vec![Tab::LodLevels]);

        let mut animation = DockState::new(vec![Tab::Viewport]);
        let surface = animation.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.78, vec![Tab::AnimInspector]);
        let [center, _] = surface.split_left(center, 0.22, vec![Tab::AnimBones, Tab::AnimClips]);
        surface.split_below(center, 0.68, vec![Tab::AnimTimeline, Tab::AnimGraph]);
        Self {
            scene: state,
            terraform,
            collider,
            lod,
            animation,
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Dock>()
        .init_resource::<ProjectDialog>()
        .add_systems(Update, leave)
        .add_systems(
            EguiPrimaryContextPass,
            (color::service, color::capture, ui)
                .chain()
                .run_if(crate::bench::ui_shown),
        )
        .add_plugins(settings::plugin);
}

fn ui(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut dock: ResMut<Dock>,
    mut gizmo: ResMut<TransformGizmoSettings>,
    keys: Res<ButtonInput<KeyCode>>,
    letters: Res<ButtonInput<Key>>,
    settings_window: Query<&Window, With<settings::SettingsWindow>>,
    primary: Query<&Window, With<PrimaryWindow>>,
    mut themed: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let editor = &mut *editor;
    if !*themed {
        theme::apply(ctx);
        *themed = true;
        // new fonts are only bound from the next pass on
        return Ok(());
    }

    // keys typed into the settings window are not shortcuts
    let typing_elsewhere = settings_window.iter().any(|window| window.focused);
    editor.keyboard_free = !ctx.egui_wants_keyboard_input() && !typing_elsewhere;
    let over_color = color::take_shortcuts(ctx);
    if editor.keyboard_free {
        shortcuts(editor, &mut gizmo, &keys, &letters, over_color);
    }
    // drawn first so it gets escape and the click before anything below
    color::overlay(ctx);
    editor.collect_status();

    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    egui::Panel::top("menu")
        .frame(theme::bar(theme::BG, egui::Margin::symmetric(6, 3)))
        .show_separator_line(false)
        .show(&mut root, |ui| menu_bar(ui, editor, &mut gizmo));
    egui::Panel::top("toolbar")
        .frame(theme::bar(theme::PANEL, egui::Margin::symmetric(8, 5)))
        .show_separator_line(false)
        .show(&mut root, |ui| toolbar(ui, editor, &mut gizmo));
    egui::Panel::bottom("status")
        .frame(theme::bar(theme::BG, egui::Margin::symmetric(10, 4)))
        .show_separator_line(false)
        .show(&mut root, |ui| status_bar(ui, editor));

    editor.viewport = None;
    editor.viewport_hovered = false;
    let state = match editor.workspace {
        Workspace::Scene => &mut dock.scene,
        Workspace::Terraform => &mut dock.terraform,
        Workspace::Collider => &mut dock.collider,
        Workspace::Lod => &mut dock.lod,
        Workspace::Animation => &mut dock.animation,
    };
    DockArea::new(state)
        .style(theme::dock_style(root.style()))
        .show_close_buttons(false)
        .show_leaf_close_all_buttons(false)
        .show_leaf_collapse_buttons(false)
        .show_inside(&mut root, &mut Tabs { editor });
    // wheel and clicks over or into the settings window stay out of the view
    let away = typing_elsewhere
        || settings_window
            .iter()
            .any(|window| window.cursor_position().is_some())
        || primary
            .iter()
            .all(|window| window.cursor_position().is_none());
    if away || color::picking(ctx) {
        editor.viewport_hovered = false;
    }
    // a click into the viewport ends typing, so shortcuts work again
    if editor.viewport_hovered && ctx.input(|input| input.pointer.any_pressed()) {
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
    }
    viewport::overlay(ctx, editor);
    terraform::generate_window(ctx, editor);
    messages_window(ctx, editor);
    confirm_dialog(ctx, editor);
    import::dialog(ctx, editor);
    leave_dialog(ctx, editor);
    Ok(())
}

/// Entity count, the last message and the project folder.
/// Plain messages fade out, errors stay until the log is cleared.
fn status_bar(ui: &mut egui::Ui, editor: &mut Editor) {
    const HOLD: f64 = 4.0;
    const FADE: f64 = 1.5;
    ui.horizontal(|ui| {
        let count = editor.map().def.entities.len();
        ui.label(theme::with_icon(
            theme::icon::STACK,
            &format!("{count} entities"),
            theme::TEXT_WEAK,
        ));

        if let Some(conversion) = &editor.conversion {
            theme::divider(ui);
            ui.spinner();
            let at = (conversion.done + 1).min(conversion.total);
            let text = if conversion.cancelled() {
                format!("Finishing {}", conversion.current)
            } else {
                format!("Converting {at} of {}: {}", conversion.total, conversion.current)
            };
            ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
            let more = conversion.total > conversion.done + 1 && !conversion.cancelled();
            if more
                && ui
                    .small_button("Stop")
                    .on_hover_text("Leaves out the files that were not begun yet")
                    .clicked()
            {
                conversion.cancel();
            }
        }

        // remember when the last message arrived to fade it out later
        let id = egui::Id::new("status message");
        let now = ui.input(|input| input.time);
        let (seen, since): (usize, f64) = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        let since = if seen == editor.messages.len() {
            since
        } else {
            ui.data_mut(|data| data.insert_temp(id, (editor.messages.len(), now)));
            now
        };
        if let Some(message) = editor.messages.last().cloned() {
            let alpha = if message.error {
                1.0
            } else {
                (1.0 - (now - since - HOLD) / FADE).clamp(0.0, 1.0) as f32
            };
            if alpha > 0.0 {
                theme::divider(ui);
                let (icon, color) = if message.error {
                    (theme::icon::WARNING, theme::DANGER)
                } else {
                    (theme::icon::INFO, theme::TEXT)
                };
                // leaves room for the project folder
                let width = (ui.available_width() * 0.6).max(80.0);
                let text = theme::with_icon(icon, &message.text, color.gamma_multiply(alpha));
                let label = egui::Label::new(text)
                    .truncate()
                    .sense(egui::Sense::click());
                let response = ui
                    .allocate_ui(egui::vec2(width, ui.available_height()), |ui| ui.add(label))
                    .inner
                    .on_hover_text("Click to show all messages");
                if response.clicked() {
                    editor.show_messages = true;
                }
                response.context_menu(|ui| {
                    theme::copy_item(ui, "Copy Message", &message.text);
                    if theme::menu_item(ui, theme::icon::LIST, "Show All Messages") {
                        editor.show_messages = true;
                    }
                    if theme::menu_item(ui, theme::icon::TRASH, "Clear Messages") {
                        editor.messages.clear();
                    }
                });
                if !message.error {
                    ui.ctx().request_repaint();
                }
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let root = editor.project.root.display().to_string();
            let label =
                egui::Label::new(egui::RichText::new(&root).small().color(theme::TEXT_WEAK))
                    .sense(egui::Sense::click());
            ui.add(label)
                .context_menu(|ui| theme::copy_item(ui, "Copy Path", &root));
        });
    });
}

struct Tabs<'a> {
    editor: &'a mut Editor,
}

impl TabViewer for Tabs<'_> {
    type Tab = Tab;

    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        match tab {
            Tab::Viewport => "Viewport",
            Tab::Hierarchy => "Hierarchy",
            Tab::Inspector => "Inspector",
            Tab::Sky => "Sky",
            Tab::Assets => "Assets",
            Tab::TerrainTools => "Terrain",
            Tab::TerrainLayers => "Layers",
            Tab::ColliderParts => "Parts",
            Tab::ColliderSettings => "Collider",
            Tab::LodLevels => "Levels",
            Tab::LodSettings => "Level of Detail",
            Tab::AnimBones => "Bones",
            Tab::AnimClips => "Clips",
            Tab::AnimInspector => "Animation",
            Tab::AnimTimeline => "Timeline",
            Tab::AnimGraph => "Animator",
        }
        .into()
    }

    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        egui::Id::new(*tab)
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        match tab {
            Tab::Viewport => {
                let rect = ui.available_rect_before_wrap();
                let response = ui.allocate_rect(rect, egui::Sense::hover());
                self.editor.viewport = Some(Rect::from_corners(
                    Vec2::new(rect.min.x, rect.min.y),
                    Vec2::new(rect.max.x, rect.max.y),
                ));
                self.editor.viewport_scale = ui.ctx().pixels_per_point();
                self.editor.viewport_hovered = response.contains_pointer();
                if let Some(path) = response.dnd_release_payload::<assets::Dragged>() {
                    self.editor.browser.dropped = Some(path.0.clone());
                }
            }
            Tab::Hierarchy => hierarchy::ui(ui, self.editor),
            Tab::Inspector => inspector::ui(ui, self.editor),
            Tab::Sky => sky::ui(ui, self.editor),
            Tab::Assets => assets::ui(ui, self.editor),
            Tab::TerrainTools => terraform::tools(ui, self.editor),
            Tab::TerrainLayers => terraform::layers(ui, self.editor),
            Tab::ColliderParts => collider::parts(ui, self.editor),
            Tab::ColliderSettings => collider::settings(ui, self.editor),
            Tab::LodLevels => lod::levels(ui, self.editor),
            Tab::LodSettings => lod::settings(ui, self.editor),
            Tab::AnimBones => anim::bones(ui, self.editor),
            Tab::AnimClips => anim::clips(ui, self.editor),
            Tab::AnimInspector => anim::inspector(ui, self.editor),
            Tab::AnimTimeline => timeline::timeline(ui, self.editor),
            Tab::AnimGraph => anim_graph::graph(ui, self.editor),
        }
    }

    // the map camera renders behind the viewport tab
    fn clear_background(&self, tab: &Tab) -> bool {
        *tab != Tab::Viewport
    }

    // the viewport fills its tab without a margin
    fn tab_style_override(
        &self,
        tab: &Tab,
        global: &egui_dock::TabStyle,
    ) -> Option<egui_dock::TabStyle> {
        (*tab == Tab::Viewport).then(|| {
            let mut style = global.clone();
            style.tab_body.inner_margin = egui::Margin::ZERO;
            style
        })
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        // these scroll their own parts
        [!matches!(
            tab,
            Tab::Viewport
                | Tab::Assets
                | Tab::Hierarchy
                | Tab::AnimBones
                | Tab::AnimClips
                | Tab::AnimTimeline
                | Tab::AnimGraph
        ); 2]
    }

    fn closeable(&mut self, _tab: &mut Tab) -> bool {
        false
    }

    fn allowed_in_windows(&self, _tab: &mut Tab) -> bool {
        false
    }
}

/// Letter that was just pressed, as it is printed on the key.
///
/// Shortcuts follow the keyboard layout, on a german one Z and Y swap places.
/// Layouts without latin letters fall back to the position of the key.
fn pressed_letter(keys: &ButtonInput<KeyCode>, letters: &ButtonInput<Key>) -> Option<char> {
    let mut other_script = false;
    for key in letters.get_just_pressed() {
        let Key::Character(text) = key else {
            continue;
        };
        let mut chars = text.chars();
        let (Some(letter), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if letter.is_ascii_alphabetic() {
            return Some(letter.to_ascii_lowercase());
        }
        other_script |= letter.is_alphabetic();
    }
    if !other_script {
        return None;
    }
    [
        (KeyCode::KeyZ, 'z'),
        (KeyCode::KeyY, 'y'),
        (KeyCode::KeyS, 's'),
        (KeyCode::KeyV, 'v'),
        (KeyCode::KeyD, 'd'),
        (KeyCode::KeyC, 'c'),
        (KeyCode::KeyA, 'a'),
    ]
    .into_iter()
    .find(|(key, _)| keys.just_pressed(*key))
    .map(|(_, letter)| letter)
}

fn shortcuts(
    editor: &mut Editor,
    gizmo: &mut TransformGizmoSettings,
    keys: &ButtonInput<KeyCode>,
    letters: &ButtonInput<Key>,
    over_color: bool,
) {
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if ctrl {
        match (pressed_letter(keys, letters), editor.selection) {
            (Some('z'), _) if shift => editor.redo(),
            (Some('z'), _) => editor.undo(),
            (Some('y'), _) => editor.redo(),
            (Some('s'), _) => editor.save(),
            (Some('c'), _) if editor.workspace == Workspace::Animation => editor.copy_keys(),
            (Some('v'), _) if editor.workspace == Workspace::Animation => editor.paste_keys(),
            (Some('a'), _) if editor.workspace == Workspace::Animation => {
                let anim = &editor.anim;
                if !anim.machine.focus && !anim.graph {
                    editor.select_all_keys();
                }
            }
            _ if editor.staging() => {}
            // a hovered color field copies and pastes its color
            (Some('c' | 'v'), _) if over_color => {}
            (Some('v'), _) => editor.paste(),
            (Some('d'), Some(_)) => editor.duplicate_all(&editor.chosen()),
            (Some('c'), Some(_)) => editor.copy_all(&editor.chosen()),
            _ => {}
        }
        return;
    }
    if editor.terraforming() {
        let brush = &mut editor.terraform.brush;
        if keys.just_pressed(KeyCode::BracketLeft) {
            brush.radius = (brush.radius / 1.25).max(MIN_RADIUS);
        }
        if keys.just_pressed(KeyCode::BracketRight) {
            brush.radius = (brush.radius * 1.25).min(MAX_RADIUS);
        }
        if keys.just_pressed(KeyCode::KeyF) {
            editor.focus_requested = true;
        }
        return;
    }
    if editor.workspace == Workspace::Animation && editor.anim.machine.focus {
        if keys.just_pressed(KeyCode::Space) {
            editor.toggle_machine();
        }
        if keys.just_pressed(KeyCode::Escape) {
            let machine = &mut editor.anim.machine;
            if machine.linking.take().is_none() {
                machine.picked = None;
            }
        }
        if keys.just_pressed(KeyCode::Delete) {
            editor.delete_picked();
        }
    } else if editor.workspace == Workspace::Animation {
        if keys.just_pressed(KeyCode::Space) {
            editor.toggle_clip();
        }
        if keys.just_pressed(KeyCode::Escape) && editor.anim.key_drag {
            // a drag of keys ends where it began, what is selected stays
            editor.anim.cancel_drag = true;
        } else if keys.just_pressed(KeyCode::Escape) {
            let anim = &mut editor.anim;
            if anim.keys.is_empty() && anim.curve_keys.is_empty() && anim.event.is_none() {
                anim.selected = None;
            }
            anim.keys.clear();
            anim.curve_keys.clear();
            anim.event = None;
        }
        if keys.just_pressed(KeyCode::Delete) {
            let keys = match editor.anim.graph {
                true => !editor.anim.curve_keys.is_empty(),
                false => !editor.anim.keys.is_empty(),
            };
            if !keys && editor.anim.event.is_some() {
                editor.delete_event();
            } else if editor.anim.graph {
                editor.delete_curve_keys();
            } else {
                editor.delete_keys();
            }
        }
        if keys.just_pressed(KeyCode::KeyK) {
            editor.key_bone();
        }
        // the playhead: a frame, a key, an end
        let (left, right) = (KeyCode::ArrowLeft, KeyCode::ArrowRight);
        if keys.just_pressed(KeyCode::ArrowDown) || (shift && keys.just_pressed(left)) {
            editor.step_key(false);
        } else if keys.just_pressed(KeyCode::ArrowUp) || (shift && keys.just_pressed(right)) {
            editor.step_key(true);
        } else if keys.just_pressed(left) {
            editor.step_frame(-1);
        } else if keys.just_pressed(right) {
            editor.step_frame(1);
        }
        if keys.just_pressed(KeyCode::Home) {
            editor.anim.playing = false;
            editor.seek_clip(0.0);
        }
        if keys.just_pressed(KeyCode::End) {
            let end = editor.clip().map_or(0.0, |clip| clip.duration);
            editor.anim.playing = false;
            editor.seek_clip(end);
        }
    } else if editor.staging() {
        if keys.just_pressed(KeyCode::Delete)
            && let Picked::Manual(shape) = editor.collider.picked
        {
            match editor.collider.vertex {
                Some(point) => editor.remove_hull_point(shape, point),
                None => editor.remove_manual_shape(shape),
            }
        }
        if keys.just_pressed(KeyCode::Escape) {
            // first the point, then the shape
            if editor.collider.vertex.take().is_none() {
                editor.collider.picked = Picked::None;
            }
        }
    } else {
        if keys.just_pressed(KeyCode::Delete) && editor.selection.is_some() {
            editor.delete_all(&editor.chosen());
        }
        if keys.just_pressed(KeyCode::Escape) {
            editor.sub_selection = None;
        }
    }
    // the letters fly the camera
    if keys.just_pressed(KeyCode::Digit1) {
        gizmo.mode = TransformGizmoMode::Translate;
    }
    if keys.just_pressed(KeyCode::Digit2) {
        gizmo.mode = TransformGizmoMode::Rotate;
    }
    if keys.just_pressed(KeyCode::Digit3) {
        gizmo.mode = TransformGizmoMode::Scale;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        editor.focus_requested = true;
    }
}

/// Menu entry with its shortcut on the right.
fn item(ui: &mut egui::Ui, enabled: bool, text: &str, shortcut: &str) -> bool {
    let clicked = ui
        .add_enabled(enabled, egui::Button::new(text).shortcut_text(shortcut))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Menus of the bar. While one is open, hovering another one switches to it.
struct BarMenus {
    any_open: bool,
    popups: Vec<egui::Id>,
}

impl BarMenus {
    fn key() -> egui::Id {
        egui::Id::new("bar menus")
    }

    fn new(ui: &egui::Ui) -> Self {
        // popup ids of the previous frame
        let known: Vec<egui::Id> = ui
            .data(|data| data.get_temp(Self::key()))
            .unwrap_or_default();
        Self {
            any_open: known
                .iter()
                .any(|id| egui::Popup::is_id_open(ui.ctx(), *id)),
            popups: Vec::new(),
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
        let (response, _) = egui::containers::menu::MenuButton::new(title).ui(ui, content);
        let popup = egui::Popup::default_response_id(&response);
        if self.any_open && response.hovered() && !egui::Popup::is_id_open(ui.ctx(), popup) {
            egui::Popup::open_id(ui.ctx(), popup);
        }
        self.popups.push(popup);
    }

    fn finish(self, ui: &egui::Ui) {
        ui.data_mut(|data| data.insert_temp(Self::key(), self.popups));
    }
}

fn menu_bar(ui: &mut egui::Ui, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    egui::MenuBar::new().ui(ui, |ui| {
        ui.spacing_mut().button_padding = egui::vec2(9.0, 3.0);
        let mut bar = BarMenus::new(ui);
        bar.menu(ui, "File", |ui| file_menu(ui, editor));
        bar.menu(ui, "Edit", |ui| edit_menu(ui, editor));
        bar.menu(ui, "View", |ui| view_menu(ui, editor, gizmo));
        bar.menu(ui, "Map", |ui| map_menu(ui, editor));
        bar.menu(ui, "Add", |ui| add_menu(ui, editor, None));
        bar.finish(ui);

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            let dirty = editor.project.is_dirty();
            let unsaved = ui.ctx().animate_bool(egui::Id::new("unsaved"), dirty);
            if unsaved > 0.0 {
                ui.label(
                    egui::RichText::new("unsaved")
                        .small()
                        .color(theme::WARN.gamma_multiply(unsaved)),
                );
            }
            ui.label(
                egui::RichText::new(&editor.project.world.name)
                    .small()
                    .color(theme::TEXT_WEAK),
            );
        });
    });
}

fn file_menu(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.set_min_width(220.0);
    if item(ui, true, "New Project…", "") {
        editor.project_requested = Some(Pick::New);
    }
    if item(ui, true, "Open Project…", "") {
        editor.project_requested = Some(Pick::Open);
    }
    ui.menu_button("Open Recent", |ui| {
        let recent = Recent::load();
        let others = recent
            .projects
            .iter()
            .filter(|path| **path != editor.project.root && path.is_dir());
        let mut any = false;
        for path in others {
            any = true;
            if ui
                .button(display_name(path))
                .on_hover_text(path.display().to_string())
                .clicked()
            {
                editor.leave = Some(Leave::Open(path.clone()));
                ui.close();
            }
        }
        if !any {
            ui.weak("No other projects");
        }
    });
    ui.separator();
    if item(ui, true, "Save", "Ctrl+S") {
        editor.save();
    }
    if item(ui, true, "Export…", "") {
        editor.export_requested = true;
    }
    if item(ui, true, "Import Files…", "") {
        editor.import_requested = Some(ImportPick::Files);
    }
    if item(ui, true, "Import Folder…", "") {
        editor.import_requested = Some(ImportPick::Folder);
    }
    ui.separator();
    if item(ui, true, "Quit", "") {
        editor.leave = Some(Leave::Quit);
    }
}

fn settings_item(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.separator();
    if item(ui, true, "Settings…", "") {
        editor.show_settings = true;
        editor.settings_view.focus_search = true;
    }
}

fn edit_menu(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.set_min_width(200.0);
    let (can_undo, can_redo) = (editor.can_undo(), editor.can_redo());
    if item(ui, can_undo, "Undo", "Ctrl+Z") {
        editor.undo();
    }
    if item(ui, can_redo, "Redo", "Ctrl+Shift+Z") {
        editor.redo();
    }
    ui.separator();
    let selection = editor.selection;
    if item(ui, selection.is_some(), "Copy", "Ctrl+C")
        && let Some(id) = selection
    {
        editor.copy(id);
    }
    if item(ui, !editor.clipboard.is_empty(), "Paste", "Ctrl+V") {
        editor.paste();
    }
    if item(ui, selection.is_some(), "Duplicate", "Ctrl+D")
        && let Some(id) = selection
    {
        editor.duplicate(id);
    }
    if item(ui, selection.is_some(), "Delete", "Del")
        && let Some(id) = selection
    {
        editor.delete(id);
    }
    settings_item(ui, editor);
}

fn view_menu(ui: &mut egui::Ui, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    ui.set_min_width(200.0);
    for (label, shortcut, mode) in MODES {
        let button = egui::Button::new(label)
            .shortcut_text(shortcut)
            .selected(gizmo.mode == mode);
        if ui.add(button).clicked() {
            gizmo.mode = mode;
            ui.close();
        }
    }
    ui.separator();
    let mut local = gizmo.space == TransformGizmoSpace::Local;
    if ui.checkbox(&mut local, "Local Space").changed() {
        set_local(gizmo, local);
    }
    let mut snap = gizmo.snap_translate.is_some();
    if ui.checkbox(&mut snap, "Snapping").changed() {
        set_snap(gizmo, &editor.settings, snap);
    }
    ui.checkbox(&mut editor.show_colliders, "Show Colliders");
    ui.checkbox(&mut editor.show_lod, "Show Detail Levels");
    ui.checkbox(&mut editor.preview_dof, "Preview Depth of Field")
        .on_hover_text("Looks through the lens of the selected camera.");
    ui.checkbox(&mut editor.sky_effects, "Sky Camera Effects")
        .on_hover_text("Fog, hdr, bloom and tonemapping the sky of the map asks for.");
    ui.checkbox(&mut editor.show_messages, "Messages");
    ui.separator();
    if item(ui, editor.selection.is_some(), "Focus Selection", "F") {
        editor.focus_requested = true;
    }
}

fn map_menu(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.set_min_width(200.0);
    let mut switch = None;
    for (index, map) in editor.project.maps.iter().enumerate() {
        let active = editor.active_prefab.is_none() && index == editor.active_map;
        if ui.radio(active, map_label(&map.name, map.dirty)).clicked() {
            switch = Some(index);
            ui.close();
        }
    }
    ui.separator();
    for (label, kind) in [("New 3D Map", MapKind::D3), ("New 2D Map", MapKind::D2)] {
        if item(ui, true, label, "") {
            switch = Some(editor.project.add_map(kind));
        }
    }
    if item(ui, editor.active_prefab.is_none(), "Rename Map", "") {
        editor.start_rename(RenameTarget::Map(editor.active_map));
    }
    if let Some(index) = switch {
        editor.switch_map(index);
    }
}

/// Draws the name field where the entry being renamed is, `done` gets how
/// editing ended. Returns false when the entry itself is to be drawn.
fn rename_field(
    ui: &mut egui::Ui,
    rename: &mut Option<Rename>,
    here: impl Fn(&RenameTarget) -> bool,
    depth: usize,
    done: &mut Option<bool>,
) -> bool {
    let Some(rename) = rename.as_mut().filter(|rename| here(&rename.target)) else {
        return false;
    };
    if let Some(keep) = theme::rename_row(ui, depth, &mut rename.text, &mut rename.fresh) {
        *done = Some(keep);
    }
    true
}

fn map_label(name: &str, dirty: bool) -> String {
    if dirty {
        format!("{name} •")
    } else {
        name.to_owned()
    }
}

const MODES: [(&str, &str, TransformGizmoMode); 3] = [
    ("Move", "1", TransformGizmoMode::Translate),
    ("Rotate", "2", TransformGizmoMode::Rotate),
    ("Scale", "3", TransformGizmoMode::Scale),
];

fn set_local(gizmo: &mut TransformGizmoSettings, local: bool) {
    gizmo.space = if local {
        TransformGizmoSpace::Local
    } else {
        TransformGizmoSpace::World
    };
}

pub(crate) fn set_snap(gizmo: &mut TransformGizmoSettings, settings: &Settings, snap: bool) {
    gizmo.snap_translate = snap.then_some(settings.snap_translate);
    gizmo.snap_rotate = snap.then_some(settings.snap_rotate.to_radians());
    gizmo.snap_scale = snap.then_some(settings.snap_scale);
}

/// Asks what to do with unsaved changes before the project is left.
/// Log of everything the status bar showed, with text that can be selected and copied.
fn messages_window(ctx: &egui::Context, editor: &mut Editor) {
    if !editor.show_messages {
        return;
    }
    let mut open = true;
    egui::Window::new("Messages")
        .open(&mut open)
        .default_size([560.0, 320.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let all = editor
                    .messages
                    .iter()
                    .map(|message| message.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let enabled = !editor.messages.is_empty();
                let copy =
                    egui::Button::new(theme::with_icon(theme::icon::COPY, "Copy All", theme::TEXT));
                if ui.add_enabled(enabled, copy).clicked() {
                    ui.ctx().copy_text(all);
                }
                let clear =
                    egui::Button::new(theme::with_icon(theme::icon::TRASH, "Clear", theme::TEXT));
                if ui.add_enabled(enabled, clear).clicked() {
                    editor.messages.clear();
                }
            });
            ui.separator();
            if editor.messages.is_empty() {
                ui.weak("No messages");
            }
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for (index, message) in editor.messages.iter().enumerate() {
                        ui.push_id(index, |ui| {
                            ui.horizontal_top(|ui| {
                                if theme::icon_button(ui, theme::icon::COPY, "Copy").clicked() {
                                    ui.ctx().copy_text(message.text.clone());
                                }
                                let color = if message.error {
                                    theme::DANGER
                                } else {
                                    theme::TEXT
                                };
                                let text = egui::RichText::new(&message.text).color(color);
                                ui.add(egui::Label::new(text).wrap().selectable(true));
                            });
                        });
                    }
                });
        });
    editor.show_messages = open;
}

/// Asks before something is deleted from disk.
fn confirm_dialog(ctx: &egui::Context, editor: &mut Editor) {
    let Some(doomed) = editor.confirm.clone() else {
        return;
    };
    let Some(name) = editor.doomed_name(&doomed) else {
        editor.confirm = None;
        return;
    };
    let detail = match doomed {
        Doomed::Material(_) => "Meshes and sprites using it fall back to the default material.",
        Doomed::Prefab(_) => "Its file is removed from the project.",
        Doomed::File(_) => "The file is removed from the project folder.",
        Doomed::Paths(_) => "Their files are removed from the project folder.",
    };
    let response = egui::Modal::new("confirm".into()).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(theme::strong(format!("Delete {name}?")));
        ui.add_space(2.0);
        ui.weak(format!("{detail} This cannot be undone."));
        ui.add_space(14.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::danger_button(ui, theme::icon::TRASH, "Delete").clicked() {
                editor.confirm = None;
                editor.delete_doomed(doomed.clone());
            }
            if ui.button("Cancel").clicked() {
                editor.confirm = None;
            }
        });
    });
    if response.should_close() {
        editor.confirm = None;
    }
}

fn leave_dialog(ctx: &egui::Context, editor: &mut Editor) {
    if editor.leave.is_none() || editor.leave_confirmed || !editor.project.is_dirty() {
        return;
    }
    egui::Modal::new("leave".into()).show(ctx, |ui| {
        ui.set_width(320.0);
        ui.label(theme::strong("Unsaved changes"));
        ui.add_space(2.0);
        ui.weak("The project has changes that are not saved yet.");
        ui.add_space(14.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::primary_button(ui, theme::icon::FLOPPY_DISK, "Save").clicked() {
                editor.save();
                // a failed save keeps the project open
                if editor.project.is_dirty() {
                    editor.leave = None;
                }
            }
            if ui.button("Discard").clicked() {
                editor.leave_confirmed = true;
            }
            if ui.button("Cancel").clicked() {
                editor.leave = None;
            }
        });
    });
}

/// Folder dialog, window close button and the actual leaving.
fn leave(
    mut editor: ResMut<Editor>,
    mut dialog: ResMut<ProjectDialog>,
    mut closed: MessageReader<WindowCloseRequested>,
    primary: Query<(), With<PrimaryWindow>>,
    mut exit: MessageWriter<AppExit>,
) {
    if let Some(pick) = editor.project_requested.take() {
        dialog.start(pick);
    }
    match dialog.poll() {
        Some(Ok(folder)) if folder == editor.project.root => {}
        Some(Ok(folder)) => editor.leave = Some(Leave::Open(folder)),
        Some(Err(error)) => editor.status = error,
        None => {}
    }
    // other windows like the settings close on their own
    if closed.read().any(|close| primary.contains(close.window)) && editor.leave.is_none() {
        editor.leave = Some(Leave::Quit);
    }
    if editor.project.is_dirty() && !editor.leave_confirmed {
        return;
    }
    let Some(leave) = editor.leave.take() else {
        return;
    };
    editor.leave_confirmed = false;
    if let Leave::Open(path) = leave
        && let Err(error) = relaunch(&path)
    {
        editor.status = format!("could not open {}: {error}", path.display());
        return;
    }
    exit.write(AppExit::Success);
}

fn toolbar(ui: &mut egui::Ui, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    use theme::icon;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let labels = Workspace::ALL.map(Workspace::label);
        let current = Workspace::ALL
            .iter()
            .position(|workspace| *workspace == editor.workspace)
            .unwrap_or(0);
        if let Some(index) = theme::tabs(ui, "workspace", current, &labels) {
            editor.workspace = Workspace::ALL[index];
            workspace::remember(&editor.project.root, editor.workspace);
        }
        theme::divider(ui);
        let mut switch = None;
        let map_icon = match editor.map().def.kind {
            MapKind::D2 => icon::SQUARES_FOUR,
            MapKind::D3 => icon::CUBE,
        };
        let active = editor.active_map;
        let mut rename = editor.rename.take();
        let mut renamed = None;
        let mut start = false;
        let here = |target: &RenameTarget| *target == RenameTarget::Map(active);
        let editing = ui
            .allocate_ui(egui::vec2(170.0, theme::CONTROL), |ui| {
                rename_field(ui, &mut rename, here, 0, &mut renamed)
            })
            .inner;
        editor.rename = rename;
        if let Some(keep) = renamed {
            editor.finish_rename(keep);
        }
        if !editing {
            egui::ComboBox::from_id_salt("map")
                .selected_text(theme::with_icon(
                    map_icon,
                    &editor.project.maps[editor.active_map].name,
                    theme::TEXT,
                ))
                .width(150.0)
                .show_ui(ui, |ui| {
                    for (index, map) in editor.project.maps.iter().enumerate() {
                        let label = map_label(&map.name, map.dirty);
                        if ui
                            .selectable_label(index == editor.active_map, label)
                            .clicked()
                        {
                            switch = Some(index);
                        }
                    }
                })
                .response
                .context_menu(|ui| {
                    if theme::menu_item(ui, icon::TEXTBOX, "Rename Map") {
                        start = true;
                    }
                });
        }
        if start {
            editor.start_rename(RenameTarget::Map(active));
        }
        if let Some(index) = switch {
            editor.switch_map(index);
        }
        if let Some(index) = editor.active_prefab {
            ui.label(
                egui::RichText::new(icon::CARET_RIGHT)
                    .font(theme::icon_font(13.0))
                    .color(theme::TEXT_WEAK),
            );
            ui.label(theme::with_icon(
                icon::PACKAGE,
                &editor.project.prefabs[index].name,
                theme::TEXT_STRONG,
            ));
            if theme::icon_button(ui, icon::ARROW_LEFT, "Back to the map").clicked() {
                editor.switch_map(editor.active_map);
            }
        }
        theme::divider(ui);

        if theme::icon_button(ui, icon::FLOPPY_DISK, "Save  (Ctrl+S)").clicked() {
            editor.save();
        }
        let (can_undo, can_redo) = (editor.can_undo(), editor.can_redo());
        ui.add_enabled_ui(can_undo, |ui| {
            if theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Undo  (Ctrl+Z)").clicked() {
                editor.undo();
            }
        });
        ui.add_enabled_ui(can_redo, |ui| {
            if theme::icon_button(ui, icon::ARROW_CLOCKWISE, "Redo  (Ctrl+Shift+Z)").clicked() {
                editor.redo();
            }
        });
        theme::divider(ui);
        if editor.terraforming() {
            terraform::toolbar(ui, editor);
        } else if editor.workspace == Workspace::Lod {
            lod::toolbar(ui, editor);
        } else if editor.workspace == Workspace::Animation {
            anim::toolbar(ui, editor, gizmo);
        } else {
            scene_tools(ui, editor, gizmo);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, icon::GEAR, "Editor settings").clicked() {
                editor.show_settings = !editor.show_settings;
                editor.settings_view.focus_search = editor.show_settings;
            }
            if ui
                .button(theme::with_icon(icon::EXPORT, "Export", theme::TEXT))
                .on_hover_text("Write the world for a game")
                .clicked()
            {
                editor.export_requested = true;
            }
            let add = egui::Button::new(theme::with_icon(icon::PLUS, "Add", egui::Color32::WHITE))
                .fill(theme::ACCENT);
            egui::containers::menu::MenuButton::from_button(add)
                .ui(ui, |ui| add_menu(ui, editor, None));
        });
    });
}

/// Gizmo modes and the switches next to them.
fn scene_tools(ui: &mut egui::Ui, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    use theme::icon;
    let current = MODES
        .iter()
        .position(|(_, _, mode)| *mode == gizmo.mode)
        .unwrap_or(0);
    let tools = [
        (icon::ARROWS_OUT_CARDINAL, "Move  (1)"),
        (icon::ARROWS_CLOCKWISE, "Rotate  (2)"),
        (icon::RESIZE, "Scale  (3)"),
    ];
    if let Some(index) = theme::segmented(ui, "tool", current, &tools) {
        gizmo.mode = MODES[index].2;
    }
    theme::divider(ui);

    let mut local = gizmo.space == TransformGizmoSpace::Local;
    if theme::icon_toggle(ui, &mut local, icon::CUBE_FOCUS, "Local space").changed() {
        set_local(gizmo, local);
    }
    let mut snap = gizmo.snap_translate.is_some();
    if theme::icon_toggle(ui, &mut snap, icon::MAGNET, "Snapping").changed() {
        set_snap(gizmo, &editor.settings, snap);
    }
    theme::icon_toggle(
        ui,
        &mut editor.show_colliders,
        icon::BOUNDING_BOX,
        "Show colliders",
    );
    theme::icon_toggle(ui, &mut editor.show_lod, icon::STACK, "Show detail levels");
    theme::icon_toggle(
        ui,
        &mut editor.preview_dof,
        icon::APERTURE,
        "Preview the depth of field of the selected camera",
    );
}

/// Menu entries creating a new entity below `parent`.
pub fn add_menu(ui: &mut egui::Ui, editor: &mut Editor, parent: Option<mge_format::EntityId>) {
    let mesh = |shape| {
        vec![ComponentDef::Mesh(MeshDef {
            shape,
            material: None,
            cast_shadows: true,
        })]
    };
    let light = |kind| {
        vec![ComponentDef::Light(LightDef {
            kind,
            color: Rgba::WHITE,
            shadows: true,
        })]
    };
    let entries: [(&str, Vec<ComponentDef>); 10] = [
        ("empty", vec![]),
        ("cube", mesh(MeshShape::Cuboid { size: Vec3::ONE })),
        ("sphere", mesh(MeshShape::Sphere { radius: 0.5 })),
        (
            "capsule",
            mesh(MeshShape::Capsule {
                radius: 0.5,
                height: 2.0,
            }),
        ),
        (
            "cylinder",
            mesh(MeshShape::Cylinder {
                radius: 0.5,
                height: 1.0,
            }),
        ),
        (
            "plane",
            mesh(MeshShape::Plane {
                size: Vec2::splat(10.0),
            }),
        ),
        (
            "directional light",
            light(LightKind::Directional {
                illuminance: 10_000.0,
            }),
        ),
        (
            "point light",
            light(LightKind::Point {
                intensity: 1_000_000.0,
                range: 20.0,
            }),
        ),
        (
            "spot light",
            light(LightKind::Spot {
                intensity: 1_000_000.0,
                range: 20.0,
                inner_angle: 0.5,
                outer_angle: 0.7,
            }),
        ),
        (
            "camera",
            vec![ComponentDef::Camera(CameraDef::Perspective {
                fov_y: std::f32::consts::FRAC_PI_4,
            })],
        ),
    ];
    let image = inspector::Catalog::new(&editor.project)
        .images
        .first()
        .map(|image| (*image).to_owned())
        .unwrap_or_default();
    let flat = [
        ("empty", vec![]),
        (
            "sprite",
            vec![ComponentDef::Sprite(inspector::new_sprite(&image))],
        ),
        (
            "tilemap layer",
            vec![ComponentDef::TilemapLayer(inspector::new_tilemap(&image))],
        ),
        (
            "camera",
            vec![ComponentDef::Camera(CameraDef::Orthographic {
                height: 10.0,
            })],
        ),
    ];
    let entries: Vec<_> = match editor.view_kind() {
        MapKind::D2 => flat.into_iter().collect(),
        MapKind::D3 => entries.into_iter().collect(),
    };
    for (label, components) in entries {
        if ui.button(theme::title(label)).clicked() {
            editor.add_entity(label, parent, components);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::project::Project;

    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }

    /// Runs two passes and returns the id clash reports egui painted.
    fn clashes(ctx: &egui::Context, mut draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1600.0, 2400.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input(), &mut draw).textures_delta.clear();
        let mut output = ctx.run_ui(input(), &mut draw);
        output.textures_delta.clear();
        let mut found = Vec::new();
        for clipped in &output.shapes {
            texts(&clipped.shape, &mut found);
        }
        found.retain(|text| text.contains("use of"));
        found
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        // fonts are bound from the second pass on
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        ctx
    }

    fn panels(ui: &mut egui::Ui, editor: &mut Editor) {
        ui.columns(3, |columns| {
            columns[0].push_id("hierarchy", |ui| hierarchy::ui(ui, editor));
            columns[1].push_id("inspector", |ui| inspector::ui(ui, editor));
            columns[2].push_id("assets", |ui| assets::ui(ui, editor));
        });
        ui.columns(3, |columns| {
            columns[0].push_id("terrain tools", |ui| terraform::tools(ui, editor));
            columns[1].push_id("terrain layers", |ui| terraform::layers(ui, editor));
            columns[2].push_id("sky", |ui| sky::ui(ui, editor));
        });
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    #[test]
    fn the_check_sees_a_clash() {
        let ctx = context();
        let found = clashes(&ctx, |ui| {
            let mut value = 0;
            for _ in 0..2 {
                egui::ComboBox::from_id_salt("same")
                    .show_index(ui, &mut value, 2, |i| i.to_string());
            }
        });
        assert!(!found.is_empty());
    }

    #[test]
    fn the_import_dialog_uses_no_id_twice() {
        let root =
            std::env::temp_dir().join(format!("mge_editor_import_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("source");
        std::fs::create_dir_all(&source).unwrap();
        for file in [
            "a_Color.png",
            "a_Roughness.png",
            "b_Color.png",
            "b_NormalDX.png",
            "c.glb",
            "d.txt",
        ] {
            std::fs::write(source.join(file), b"x").unwrap();
        }
        let project = Project::open(&root.join("project")).unwrap();
        let mut plan = crate::import_plan::plan(&[source], &project);
        assert_eq!(plan.sets.len(), 2);
        let ctx = context();
        let found = clashes(&ctx, |ui| import::body(ui, &mut plan));
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    #[test]
    fn shortcuts_follow_the_letter_on_the_key() {
        let press = |code: KeyCode, text: &str| {
            let mut keys = ButtonInput::<KeyCode>::default();
            let mut letters = ButtonInput::<Key>::default();
            keys.press(code);
            letters.press(Key::Character(text.into()));
            pressed_letter(&keys, &letters)
        };
        // german layout: the key labelled z sits where y is on a us keyboard
        assert_eq!(press(KeyCode::KeyY, "z"), Some('z'));
        assert_eq!(press(KeyCode::KeyZ, "y"), Some('y'));
        // shift gives the capital letter
        assert_eq!(press(KeyCode::KeyY, "Z"), Some('z'));
        // without latin letters the position of the key counts
        assert_eq!(press(KeyCode::KeyZ, "я"), Some('z'));
        assert_eq!(press(KeyCode::Digit1, "1"), None);
    }

    #[test]
    fn the_animation_panels_use_no_id_twice() {
        use mge_format::{AnimClipDef, AssetRef, Document, Vec3Channel};

        use crate::anim::Bone;

        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mge_runtime/assets/demo_world");
        let root = std::env::temp_dir().join(format!("mge_editor_anim_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(&source, &root);
        let mut clip = AnimClipDef::new(1.0);
        for bone in ["hips", "spine", "gone"] {
            clip.track_mut(bone).translation =
                Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (1.0, Vec3::Y)]);
        }
        std::fs::create_dir_all(root.join("assets/anims")).unwrap();
        for name in ["walk", "run"] {
            let file = root.join(format!("assets/anims/{name}.anim.ron"));
            std::fs::write(file, clip.to_ron().unwrap()).unwrap();
        }
        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.open_clip(&AssetRef::new("assets/anims/walk.anim.ron"));
        assert_eq!(editor.workspace, Workspace::Animation);
        assert!(editor.clip().is_some(), "{}", editor.status);
        editor.anim.model = Some(AssetRef::new("assets/models/hero.glb"));
        editor.anim.bones = ["hips", "spine", "spine"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| Bone {
                name: name.to_owned(),
                parent: index.checked_sub(1),
                depth: index,
                joint: true,
                rest: mge_anim::BoneTransform::IDENTITY,
            })
            .collect();
        editor.anim.selected = Some(1);
        editor.add_ik_chain();
        assert!(editor.ik_chain().is_some());
        // two meshes with a shape of the same name
        editor.anim.shapes = ["face", "brows"]
            .into_iter()
            .map(|mesh| crate::anim::Shape {
                mesh: mesh.to_owned(),
                target: "smile".to_owned(),
                rest: 0.0,
            })
            .collect();
        editor.key_morph("face", "smile", 0.5);
        editor.anim.show_body = true;
        // a branch in the history of the rig
        editor.set_human(mge_format::HumanBone::Hips, "hips");
        editor.undo();
        editor.set_human(mge_format::HumanBone::Hips, "spine");
        editor.anim.keys = vec![(0, 0.0)];
        editor.add_event(0.5);
        editor.set_root_motion(mge_format::RootMotionMode::Planar, None);
        let mut gizmo = TransformGizmoSettings::default();

        let ctx = context();
        let found = clashes(&ctx, |ui| {
            ui.horizontal(|ui| anim::toolbar(ui, &mut editor, &mut gizmo));
            ui.columns(3, |columns| {
                columns[0].push_id("bones", |ui| anim::bones(ui, &mut editor));
                columns[1].push_id("clips", |ui| anim::clips(ui, &mut editor));
                columns[2].push_id("inspector", |ui| anim::inspector(ui, &mut editor));
            });
            ui.push_id("timeline", |ui| timeline::timeline(ui, &mut editor));
        });
        assert!(found.is_empty(), "{found:#?}");

        // the keys zoomed in, filtered to nothing, and with the file gone
        editor.anim.view = Some((0.2, 0.4));
        editor.anim.in_frames = true;
        for (filter, disk) in [
            ("", crate::project::Disk::Changed),
            ("no such bone", crate::project::Disk::Gone),
        ] {
            editor.anim.track_filter = filter.to_owned();
            let open = editor.anim.open.unwrap();
            editor.project.clips[open].disk = disk;
            let found = clashes(&ctx, |ui| {
                ui.push_id("timeline", |ui| timeline::timeline(ui, &mut editor));
            });
            assert!(found.is_empty(), "{found:#?}");
        }
        editor.anim.track_filter.clear();
        let open = editor.anim.open.unwrap();
        editor.project.clips[open].disk = crate::project::Disk::Same;

        // the curve view, with a key selected so its handles are drawn
        editor.convert_to_curves(true);
        editor.anim.graph = true;
        if let Some(index) = editor.curve_track() {
            let track = &editor.clip().unwrap().tracks[index];
            editor.anim.curve_keys = mge_anim::CurveId::ALL
                .into_iter()
                .filter_map(|id| Some((id, mge_anim::curve_of(track, id)?.keys.first()?.t)))
                .collect();
        }
        let found = clashes(&ctx, |ui| {
            ui.push_id("timeline", |ui| timeline::timeline(ui, &mut editor));
        });
        assert!(found.is_empty(), "{found:#?}");

        // the animator: its files, then a state, a transition and the layer
        let found = clashes(&ctx, |ui| anim_graph::graph(ui, &mut editor));
        assert!(found.is_empty(), "{found:#?}");
        editor.new_animator();
        assert!(editor.animator_doc().is_some(), "{}", editor.status);
        editor.edit_animator(false, |def| {
            for kind in [
                mge_format::ParamKind::Float(0.0),
                mge_format::ParamKind::Int(0),
                mge_format::ParamKind::Bool(false),
                mge_format::ParamKind::Trigger,
            ] {
                let name = format!("p{}", def.params.len());
                def.params.push(mge_format::ParamDef { name, kind });
            }
            def.layers.push(mge_format::LayerDef::new("arms"));
        });
        // the clips lie beside the model's folder, so the new animator starts empty
        editor.animator_clip("assets/anims/walk.anim.ron");
        editor.add_state(bevy::math::Vec2::ZERO, 0);
        editor.add_state(bevy::math::Vec2::new(200.0, 0.0), 0);
        editor.link_states(mge_format::TransitionFrom::State(0), 1);
        assert_eq!(editor.graph_layer().unwrap().transitions.len(), 1);
        editor.edit_layer(false, |layer| {
            let conditions = &mut layer.transitions[0].conditions;
            for (index, test) in [
                mge_format::ConditionTest::Greater(0.0),
                mge_format::ConditionTest::Equals(1),
                mge_format::ConditionTest::Is(true),
                mge_format::ConditionTest::Trigger,
            ]
            .into_iter()
            .enumerate()
            {
                let param = format!("p{index}");
                conditions.push(mge_format::ConditionDef { param, test });
            }
            layer.states[1].motion = mge_format::MotionDef::Blend1d {
                param: "p0".to_owned(),
                children: vec![
                    (0.0, mge_format::MotionDef::Clip(0)),
                    (1.0, mge_format::MotionDef::Clip(0)),
                ],
            };
        });
        use crate::anim_graph::Picked;
        for (layer, picked) in [
            (0, None),
            (0, Some(Picked::State(1))),
            (0, Some(Picked::Transition(0))),
            (1, None),
        ] {
            editor.show_layer(layer);
            editor.anim.machine.picked = picked;
            let found = clashes(&ctx, |ui| anim_graph::graph(ui, &mut editor));
            assert!(found.is_empty(), "{picked:?}: {found:#?}");
        }

        // a machine in a machine: the way down, its states and what is picked in it
        editor.show_layer(0);
        editor.group_states(&[0, 1]);
        editor.enter_machine(0);
        editor.toggle_exit(0);
        editor.group_states(&[1]);
        assert_eq!(editor.graph_level().unwrap().states.len(), 2);
        for picked in [None, Some(Picked::State(0)), Some(Picked::State(1))] {
            editor.anim.machine.picked = picked;
            let found = clashes(&ctx, |ui| anim_graph::graph(ui, &mut editor));
            assert!(found.is_empty(), "in a machine, {picked:?}: {found:#?}");
        }
        editor.enter_machine(1);
        assert_eq!(editor.anim.machine.path, [0, 1]);
        editor.anim.machine.picked = Some(Picked::State(0));
        let found = clashes(&ctx, |ui| anim_graph::graph(ui, &mut editor));
        assert!(found.is_empty(), "two machines deep: {found:#?}");
        std::fs::remove_dir_all(&root).unwrap();
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn no_panel_uses_an_id_twice() {
        // works on a copy, leaving a prefab writes its file
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mge_runtime/assets/demo_world");
        let root = std::env::temp_dir().join(format!("mge_editor_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(&source, &root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let ctx = context();
        let mut report = Vec::new();
        let mut check = |what: String, editor: &mut Editor| {
            for clash in clashes(&ctx, |ui| panels(ui, editor)) {
                report.push(format!("{what}: {clash}"));
            }
        };

        for map in 0..editor.project.maps.len() {
            editor.switch_map(map);
            check(format!("map {map}"), &mut editor);
            let ids: Vec<_> = editor
                .map()
                .def
                .entities
                .iter()
                .map(|entity| entity.id)
                .collect();
            for id in ids {
                editor.select(Some(id));
                check(format!("map {map} entity {}", id.0), &mut editor);
            }
        }
        for prefab in 0..editor.project.prefabs.len() {
            editor.open_prefab(prefab);
            let ids: Vec<_> = editor
                .map()
                .def
                .entities
                .iter()
                .map(|entity| entity.id)
                .collect();
            for id in ids {
                editor.select(Some(id));
                check(format!("prefab {prefab} entity {}", id.0), &mut editor);
            }
        }
        editor.switch_map(0);
        for material in 0..editor.project.materials.len() {
            editor.selected_material = Some(material);
            check(format!("material {material}"), &mut editor);
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
    }
}
