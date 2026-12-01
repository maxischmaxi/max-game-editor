//! Editor interface: toolbar, docked tabs and shortcuts.

mod assets;
mod hierarchy;
mod inspector;
mod material;

use bevy::{
    gizmos::transform_gizmo::{TransformGizmoMode, TransformGizmoSettings, TransformGizmoSpace},
    math::{Vec2, Vec3},
    prelude::*,
    window::WindowCloseRequested,
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use mge_format::{
    CameraDef, ComponentDef, LightDef, LightKind, MapKind, MeshDef, MeshShape, Rgba,
};

use crate::{
    recent::{Pick, ProjectDialog, Recent, display_name, relaunch},
    state::{Editor, Leave},
    theme,
};

const SNAP_TRANSLATE: f32 = 0.5;
const SNAP_ROTATE_DEGREES: f32 = 15.0;
const SNAP_SCALE: f32 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Viewport,
    Hierarchy,
    Inspector,
    Assets,
}

#[derive(Resource)]
struct Dock(DockState<Tab>);

impl Default for Dock {
    fn default() -> Self {
        let mut state = DockState::new(vec![Tab::Viewport]);
        let surface = state.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.78, vec![Tab::Inspector]);
        let [center, _] = surface.split_left(center, 0.2, vec![Tab::Hierarchy]);
        surface.split_below(center, 0.78, vec![Tab::Assets]);
        Self(state)
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Dock>()
        .init_resource::<ProjectDialog>()
        .add_systems(Update, leave)
        .add_systems(EguiPrimaryContextPass, ui);
}

fn ui(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut dock: ResMut<Dock>,
    mut gizmo: ResMut<TransformGizmoSettings>,
    keys: Res<ButtonInput<KeyCode>>,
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

    if !ctx.egui_wants_keyboard_input() {
        shortcuts(editor, &mut gizmo, &keys);
    }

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
    DockArea::new(&mut dock.0)
        .style(theme::dock_style(root.style()))
        .show_close_buttons(false)
        .show_leaf_close_all_buttons(false)
        .show_leaf_collapse_buttons(false)
        .show_inside(&mut root, &mut Tabs { editor });
    leave_dialog(ctx, editor);
    Ok(())
}

/// Entity count, the last message fading out and the project folder.
fn status_bar(ui: &mut egui::Ui, editor: &Editor) {
    const HOLD: f64 = 4.0;
    const FADE: f64 = 1.5;
    ui.horizontal(|ui| {
        let count = editor.map().def.entities.len();
        ui.label(theme::with_icon(
            theme::icon::STACK,
            &format!("{count} entities"),
            theme::TEXT_WEAK,
        ));

        // remember when the message changed to fade it out later
        let id = egui::Id::new("status message");
        let now = ui.input(|input| input.time);
        let (last, since): (String, f64) = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        let since = if last == editor.status {
            since
        } else {
            ui.data_mut(|data| data.insert_temp(id, (editor.status.clone(), now)));
            now
        };
        let age = now - since;
        let alpha = (1.0 - (age - HOLD) / FADE).clamp(0.0, 1.0) as f32;
        if alpha > 0.0 && !editor.status.is_empty() {
            theme::divider(ui);
            ui.label(
                egui::RichText::new(&editor.status)
                    .small()
                    .color(theme::TEXT.gamma_multiply(alpha)),
            );
            ui.ctx().request_repaint();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(editor.project.root.display().to_string())
                    .small()
                    .color(theme::TEXT_WEAK),
            );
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
            Tab::Assets => "Assets",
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
                self.editor.viewport_hovered = response.contains_pointer();
            }
            Tab::Hierarchy => hierarchy::ui(ui, self.editor),
            Tab::Inspector => inspector::ui(ui, self.editor),
            Tab::Assets => assets::ui(ui, self.editor),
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
        [*tab != Tab::Viewport; 2]
    }

    fn closeable(&mut self, _tab: &mut Tab) -> bool {
        false
    }

    fn allowed_in_windows(&self, _tab: &mut Tab) -> bool {
        false
    }
}

fn shortcuts(editor: &mut Editor, gizmo: &mut TransformGizmoSettings, keys: &ButtonInput<KeyCode>) {
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if ctrl {
        if keys.just_pressed(KeyCode::KeyZ) {
            if shift { editor.redo() } else { editor.undo() }
        } else if keys.just_pressed(KeyCode::KeyY) {
            editor.redo();
        } else if keys.just_pressed(KeyCode::KeyS) {
            editor.save();
        } else if keys.just_pressed(KeyCode::KeyD)
            && let Some(id) = editor.selection
        {
            editor.duplicate(id);
        }
        return;
    }
    if keys.just_pressed(KeyCode::Delete)
        && let Some(id) = editor.selection
    {
        editor.delete(id);
    }
    if keys.just_pressed(KeyCode::KeyW) {
        gizmo.mode = TransformGizmoMode::Translate;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        gizmo.mode = TransformGizmoMode::Rotate;
    }
    if keys.just_pressed(KeyCode::KeyR) {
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
        let known: Vec<egui::Id> = ui.data(|data| data.get_temp(Self::key())).unwrap_or_default();
        Self {
            any_open: known.iter().any(|id| egui::Popup::is_id_open(ui.ctx(), *id)),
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
        editor.import_requested = true;
    }
    ui.separator();
    if item(ui, true, "Quit", "") {
        editor.leave = Some(Leave::Quit);
    }
}

fn edit_menu(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.set_min_width(200.0);
    let (can_undo, can_redo) = {
        let history = &editor.map().history;
        (history.can_undo(), history.can_redo())
    };
    if item(ui, can_undo, "Undo", "Ctrl+Z") {
        editor.undo();
    }
    if item(ui, can_redo, "Redo", "Ctrl+Shift+Z") {
        editor.redo();
    }
    ui.separator();
    let selection = editor.selection;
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
        set_snap(gizmo, snap);
    }
    ui.checkbox(&mut editor.show_colliders, "Show Colliders");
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
    if let Some(index) = switch {
        editor.switch_map(index);
    }
}

fn map_label(name: &str, dirty: bool) -> String {
    if dirty { format!("{name} •") } else { name.to_owned() }
}

const MODES: [(&str, &str, TransformGizmoMode); 3] = [
    ("Move", "W", TransformGizmoMode::Translate),
    ("Rotate", "E", TransformGizmoMode::Rotate),
    ("Scale", "R", TransformGizmoMode::Scale),
];

fn set_local(gizmo: &mut TransformGizmoSettings, local: bool) {
    gizmo.space = if local {
        TransformGizmoSpace::Local
    } else {
        TransformGizmoSpace::World
    };
}

fn set_snap(gizmo: &mut TransformGizmoSettings, snap: bool) {
    gizmo.snap_translate = snap.then_some(SNAP_TRANSLATE);
    gizmo.snap_rotate = snap.then_some(SNAP_ROTATE_DEGREES.to_radians());
    gizmo.snap_scale = snap.then_some(SNAP_SCALE);
}

/// Asks what to do with unsaved changes before the project is left.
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
    if closed.read().count() > 0 && editor.leave.is_none() {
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
        let mut switch = None;
        let map_icon = match editor.map().def.kind {
            MapKind::D2 => icon::SQUARES_FOUR,
            MapKind::D3 => icon::CUBE,
        };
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
            });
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
        let (can_undo, can_redo) = {
            let history = &editor.map().history;
            (history.can_undo(), history.can_redo())
        };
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

        let current = MODES
            .iter()
            .position(|(_, _, mode)| *mode == gizmo.mode)
            .unwrap_or(0);
        let tools = [
            (icon::ARROWS_OUT_CARDINAL, "Move  (W)"),
            (icon::ARROWS_CLOCKWISE, "Rotate  (E)"),
            (icon::RESIZE, "Scale  (R)"),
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
            set_snap(gizmo, snap);
        }
        theme::icon_toggle(
            ui,
            &mut editor.show_colliders,
            icon::BOUNDING_BOX,
            "Show colliders",
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(theme::with_icon(icon::EXPORT, "Export", theme::TEXT))
                .on_hover_text("Write the world for a game")
                .clicked()
            {
                editor.export_requested = true;
            }
            let add = egui::Button::new(
                theme::with_icon(icon::PLUS, "Add", egui::Color32::WHITE),
            )
            .fill(theme::ACCENT);
            egui::containers::menu::MenuButton::from_button(add)
                .ui(ui, |ui| add_menu(ui, editor, None));
        });
    });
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
        ("capsule", mesh(MeshShape::Capsule { radius: 0.5, height: 2.0 })),
        ("cylinder", mesh(MeshShape::Cylinder { radius: 0.5, height: 1.0 })),
        ("plane", mesh(MeshShape::Plane { size: Vec2::splat(10.0) })),
        (
            "directional light",
            light(LightKind::Directional { illuminance: 10_000.0 }),
        ),
        (
            "point light",
            light(LightKind::Point { intensity: 1_000_000.0, range: 20.0 }),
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
            vec![ComponentDef::Camera(CameraDef::Orthographic { height: 10.0 })],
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
