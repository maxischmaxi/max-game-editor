//! Editor interface: toolbar, docked tabs and shortcuts.

mod anim;
mod anim_graph;
mod assets;
mod behavior_graph;
mod bones;
mod build;
mod clips;
mod collider;
mod color;
mod cue;
mod curves;
pub mod data;
mod decal;
mod dialogs;
mod fields;
mod game;
mod hierarchy;
mod history;
mod import;
mod inspector;
mod lod;
mod material;
mod material_graph;
mod nav;
mod numbers;
mod profiler;
mod reflect;
pub mod settings;
pub mod sky;
mod sprites;
pub mod switch;
mod terraform;
mod texts;
mod timeline;
mod tree;
mod ui_canvas;
mod ui_inspector;
pub mod ui_nodes;
mod ui_preview;
mod ui_styles;
mod vfx_curves;
mod vfx_emitters;
mod vfx_properties;
mod viewport;
mod water;
pub mod windows;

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
    keys::Command,
    recent::{Pick, ProjectDialog, Recent, display_name},
    settings::Settings,
    state::{Editor, ImportPick, Leave, Rename, RenameTarget},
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
    DataTables,
    DataGrid,
    DataCurve,
    DataRow,
    UiNodes,
    UiCanvas,
    UiInspector,
    UiStyles,
    UiPreview,
    VfxEmitters,
    VfxProperties,
    SpriteFrames,
    SpriteAnims,
    SpriteCanvas,
    SpriteProps,
    SpritePreview,
    AiTrees,
    AiGraph,
    AiNode,
    MaterialGraph,
}

/// One layout of panels for every workspace.
#[derive(Resource)]
struct Dock {
    scene: DockState<Tab>,
    terraform: DockState<Tab>,
    collider: DockState<Tab>,
    lod: DockState<Tab>,
    animation: DockState<Tab>,
    data: DockState<Tab>,
    interface: DockState<Tab>,
    vfx: DockState<Tab>,
    sprites: DockState<Tab>,
    ai: DockState<Tab>,
}

impl Default for Dock {
    fn default() -> Self {
        let mut state = DockState::new(vec![Tab::Viewport]);
        let surface = state.main_surface_mut();
        let [center, _] =
            surface.split_right(NodeIndex::root(), 0.78, vec![Tab::Inspector, Tab::Sky]);
        let [center, _] = surface.split_left(center, 0.2, vec![Tab::Hierarchy]);
        surface.split_below(center, 0.78, vec![Tab::Assets, Tab::MaterialGraph]);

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
        // no viewport here, the tables fill the window
        let mut data = DockState::new(vec![Tab::DataGrid]);
        let surface = data.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.75, vec![Tab::DataRow]);
        let [center, _] = surface.split_left(center, 0.24, vec![Tab::DataTables]);
        surface.split_below(center, 0.7, vec![Tab::DataCurve]);
        // the canvas draws the interface itself, there is no viewport either
        let mut interface = DockState::new(vec![Tab::UiCanvas]);
        let surface = interface.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.75, vec![Tab::UiInspector]);
        let [_, nodes] = surface.split_left(center, 0.26, vec![Tab::UiNodes]);
        surface.split_below(nodes, 0.6, vec![Tab::UiStyles, Tab::UiPreview]);
        let mut vfx = DockState::new(vec![Tab::Viewport]);
        let surface = vfx.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.7, vec![Tab::VfxProperties]);
        surface.split_left(center, 0.23, vec![Tab::VfxEmitters]);
        // the canvas draws the image itself
        let mut sprites = DockState::new(vec![Tab::SpriteCanvas]);
        let surface = sprites.main_surface_mut();
        let [center, side] = surface.split_right(NodeIndex::root(), 0.76, vec![Tab::SpriteProps]);
        surface.split_below(side, 0.6, vec![Tab::SpritePreview]);
        let [center, _] = surface.split_left(center, 0.22, vec![Tab::SpriteFrames]);
        surface.split_below(center, 0.68, vec![Tab::SpriteAnims]);
        // the graph draws the tree itself
        let mut ai = DockState::new(vec![Tab::AiGraph]);
        let surface = ai.main_surface_mut();
        let [center, _] = surface.split_right(NodeIndex::root(), 0.78, vec![Tab::AiNode]);
        surface.split_left(center, 0.2, vec![Tab::AiTrees]);
        Self {
            scene: state,
            terraform,
            collider,
            lod,
            animation,
            data,
            interface,
            vfx,
            sprites,
            ai,
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Dock>()
        .init_resource::<ProjectDialog>()
        .init_resource::<switch::Switch>()
        .add_systems(Update, (leave, switch::track).chain())
        .add_systems(
            EguiPrimaryContextPass,
            (color::service, color::capture, ui)
                .chain()
                .run_if(crate::bench::ui_shown),
        )
        .add_systems(windows::Pass(windows::Kind::Import), import::window)
        .add_plugins((
            windows::plugin,
            settings::plugin,
            dialogs::plugin,
            game::plugin,
            profiler::plugin,
            history::plugin,
        ));
    app.add_plugins(build::plugin);
}

fn ui(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut dock: ResMut<Dock>,
    mut gizmo: ResMut<TransformGizmoSettings>,
    keys: Res<ButtonInput<KeyCode>>,
    letters: Res<ButtonInput<Key>>,
    extra: Query<&Window, With<windows::Extra>>,
    primary: Query<&Window, With<PrimaryWindow>>,
    labels: Res<crate::preview::MarkerLabels>,
    mut switch: ResMut<switch::Switch>,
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

    // keys typed into another window are not shortcuts
    let typing_elsewhere = extra.iter().any(|window| window.focused);
    // a question in a window of its own is answered first
    let blocked = windows::blocking(editor) || switch.active();
    editor.keyboard_free = !ctx.egui_wants_keyboard_input() && !typing_elsewhere && !blocked;
    let over_color = color::take_shortcuts(ctx);
    if editor.keyboard_free {
        shortcuts(editor, &mut gizmo, &keys, &letters, over_color);
    }
    // the lists set it again while the pointer is over them
    editor.anim.list_keys = false;
    // drawn first so it gets escape and the click before anything below
    color::overlay(ctx);
    switch::overlay(ctx, &mut switch);
    editor.collect_status();
    editor.project.poll_scan();
    editor.poll_save();

    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    if blocked {
        root.disable();
    }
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
        Workspace::Data => &mut dock.data,
        Workspace::Ui => &mut dock.interface,
        Workspace::Vfx => &mut dock.vfx,
        Workspace::Sprites => &mut dock.sprites,
        Workspace::Ai => &mut dock.ai,
    };
    DockArea::new(state)
        .style(theme::dock_style(root.style()))
        .show_close_buttons(false)
        .show_leaf_close_all_buttons(false)
        .show_leaf_collapse_buttons(false)
        .show_inside(
            &mut root,
            &mut Tabs {
                editor,
                labels: &labels.0,
            },
        );
    // wheel and clicks over or into another window stay out of the view
    let away = blocked
        || typing_elsewhere
        || extra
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
    if blocked {
        windows::shade(ctx);
    }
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
                format!(
                    "Importing {at} of {}: {}",
                    conversion.total, conversion.current
                )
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

        if editor.light_baking > 0 {
            theme::divider(ui);
            ui.spinner();
            let text = format!(
                "Taking in the light of {} probes and volumes",
                editor.light_baking
            );
            ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
        }

        for job in crate::jobs::running() {
            theme::divider(ui);
            let label = &job.label;
            match job.share {
                _ if job.queued => {
                    let text = format!("{label}: waiting");
                    ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
                }
                Some(share) => {
                    let text = format!("{label}… {:.0}%", share * 100.0);
                    ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
                    ui.add(
                        egui::ProgressBar::new(share)
                            .desired_width(160.0)
                            .desired_height(6.0),
                    );
                }
                None => {
                    ui.spinner();
                    let text = format!("{label}…");
                    ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
                }
            }
            if job.stoppable {
                let stop = ui.push_id(("stop job", job.id), |ui| {
                    ui.small_button("Stop").on_hover_text("Stops this job")
                });
                if stop.inner.clicked() {
                    crate::jobs::stop(job.id);
                }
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
            if editor.settings.live_save {
                let icon = egui::RichText::new(theme::icon::LIGHTNING)
                    .font(theme::icon_font(14.0))
                    .color(theme::WARN);
                let label = egui::Label::new(icon).sense(egui::Sense::click());
                let hint = "Live save is on, click to turn it off";
                if ui.add(label).on_hover_text(hint).clicked() {
                    editor.settings.live_save = false;
                }
            }
        });
    });
}

struct Tabs<'a> {
    /// Marker names with their place in physical pixels.
    labels: &'a [(Vec2, String)],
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
            Tab::AiTrees => "Trees",
            Tab::AiGraph => "Behavior",
            Tab::AiNode => "Node",
            Tab::MaterialGraph => "Material graph",
            Tab::DataTables => "Tables",
            Tab::DataGrid => "Rows",
            Tab::DataCurve => "Curve",
            Tab::DataRow => "Row",
            Tab::UiNodes => "Nodes",
            Tab::UiCanvas => "Canvas",
            Tab::UiInspector => "Node",
            Tab::UiStyles => "Styles",
            Tab::UiPreview => "Preview",
            Tab::VfxEmitters => "Emitters",
            Tab::VfxProperties => "Emitter",
            Tab::SpriteFrames => "Frames",
            Tab::SpriteAnims => "Animations",
            Tab::SpriteCanvas => "Sheet",
            Tab::SpriteProps => "Properties",
            Tab::SpritePreview => "Preview",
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
                // a panel separator or other widget under the pointer takes the click
                let taken = ui.ctx().dragged_id().is_some()
                    || ui
                        .ctx()
                        .viewport(|view| view.hits.click.is_some() || view.hits.drag.is_some());
                self.editor.viewport_hovered = response.contains_pointer() && !taken;
                if let Some(path) = response.dnd_release_payload::<assets::Dragged>() {
                    self.editor.browser.dropped = Some(path.0.clone());
                }
                let painter = ui.painter_at(rect);
                let scale = ui.ctx().pixels_per_point();
                for (place, text) in self.labels {
                    painter.text(
                        egui::pos2(place.x / scale, place.y / scale),
                        egui::Align2::CENTER_BOTTOM,
                        text,
                        egui::FontId::proportional(11.0),
                        theme::TEXT_WEAK,
                    );
                }
                if self.editor.editing_path() {
                    painter.text(
                        rect.center_bottom() - egui::vec2(0.0, 10.0),
                        egui::Align2::CENTER_BOTTOM,
                        crate::path_edit::HINT,
                        egui::FontId::proportional(12.0),
                        theme::TEXT,
                    );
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
            Tab::AnimBones => bones::ui(ui, self.editor),
            Tab::AnimClips => clips::ui(ui, self.editor),
            Tab::AnimInspector => anim::inspector(ui, self.editor),
            Tab::AnimTimeline => timeline::timeline(ui, self.editor),
            Tab::AnimGraph => anim_graph::graph(ui, self.editor),
            Tab::AiTrees => behavior_graph::trees(ui, self.editor),
            Tab::AiGraph => behavior_graph::graph(ui, self.editor),
            Tab::AiNode => behavior_graph::node(ui, self.editor),
            Tab::MaterialGraph => material_graph::graph(ui, self.editor),
            Tab::DataTables => data::tables(ui, self.editor),
            Tab::DataGrid => data::grid(ui, self.editor),
            Tab::DataCurve => data::curve(ui, self.editor),
            Tab::DataRow => data::row(ui, self.editor),
            Tab::UiNodes => ui_nodes::ui(ui, self.editor),
            Tab::UiCanvas => ui_canvas::ui(ui, self.editor),
            Tab::UiInspector => ui_inspector::ui(ui, self.editor),
            Tab::UiStyles => ui_styles::ui(ui, self.editor),
            Tab::UiPreview => ui_preview::ui(ui, self.editor),
            Tab::VfxEmitters => vfx_emitters::ui(ui, self.editor),
            Tab::VfxProperties => vfx_properties::ui(ui, self.editor),
            Tab::SpriteFrames => sprites::frames(ui, self.editor),
            Tab::SpriteAnims => sprites::anims(ui, self.editor),
            Tab::SpriteCanvas => sprites::canvas(ui, self.editor),
            Tab::SpriteProps => sprites::props(ui, self.editor),
            Tab::SpritePreview => sprites::preview(ui, self.editor),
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
                | Tab::AiGraph
                | Tab::MaterialGraph
                | Tab::DataGrid
                | Tab::DataCurve
                | Tab::UiNodes
                | Tab::UiCanvas
        ); 2]
    }

    fn closeable(&mut self, _tab: &mut Tab) -> bool {
        false
    }

    fn allowed_in_windows(&self, _tab: &mut Tab) -> bool {
        false
    }
}

/// What the keys of the commands and the keys that are always the same do.
fn shortcuts(
    editor: &mut Editor,
    gizmo: &mut TransformGizmoSettings,
    keys: &ButtonInput<KeyCode>,
    letters: &ButtonInput<Key>,
    over_color: bool,
) {
    let fired = editor.settings.keys.fired(keys, letters);
    let hit = |command: Command| fired.contains(&command);
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    // the keys nobody can change, with control they are something else
    let fixed = |key: KeyCode| !ctrl && keys.just_pressed(key);
    if hit(Command::Play) {
        toggle_play(editor);
    }
    if hit(Command::Undo) {
        editor.undo();
    }
    if hit(Command::Redo) {
        editor.redo();
    }
    if hit(Command::Save) {
        editor.save();
    }
    if hit(Command::Build) {
        editor.show_build = true;
    }
    if editor.workspace == Workspace::Animation {
        if hit(Command::Copy) {
            editor.copy_keys();
        }
        if hit(Command::Paste) {
            editor.paste_keys();
        }
        let anim = &editor.anim;
        if hit(Command::SelectAll) && !anim.machine.focus && !anim.graph && !anim.list_keys {
            editor.select_all_keys();
        }
    } else if !editor.staging() && !over_color {
        // a hovered color field copies and pastes its color
        if hit(Command::Paste) {
            editor.paste();
        }
        if hit(Command::Copy) && editor.selection.is_some() {
            editor.copy_all(&editor.chosen());
        }
    }
    if hit(Command::Duplicate) && !editor.staging() && editor.selection.is_some() {
        editor.duplicate_all(&editor.chosen());
    }
    // the grid of the tables has its own keys, so has the tree of an interface
    if matches!(
        editor.workspace,
        Workspace::Data | Workspace::Ui | Workspace::Sprites | Workspace::Ai
    ) {
        return;
    }
    // an effect only has the camera to steer
    if editor.workspace == Workspace::Vfx {
        if hit(Command::Focus) {
            editor.focus_requested = true;
        }
        return;
    }
    if editor.terraforming() {
        let brush = &mut editor.terraform.brush;
        if hit(Command::BrushSmaller) {
            brush.radius = (brush.radius / 1.25).max(MIN_RADIUS);
        }
        if hit(Command::BrushLarger) {
            brush.radius = (brush.radius * 1.25).min(MAX_RADIUS);
        }
        if hit(Command::Focus) {
            editor.focus_requested = true;
        }
        return;
    }
    if editor.workspace == Workspace::Animation && editor.anim.machine.focus {
        if hit(Command::PlayClip) {
            editor.toggle_machine();
        }
        if fixed(KeyCode::Escape) {
            let machine = &mut editor.anim.machine;
            if machine.linking.take().is_none() {
                machine.picked = None;
            }
        }
        if hit(Command::Delete) {
            editor.delete_picked();
        }
    } else if editor.workspace == Workspace::Animation {
        if hit(Command::PlayClip) {
            editor.toggle_clip();
        }
        if fixed(KeyCode::Escape) && editor.anim.key_drag {
            // a drag of keys ends where it began, what is selected stays
            editor.anim.cancel_drag = true;
        } else if fixed(KeyCode::Escape) {
            let anim = &mut editor.anim;
            if anim.keys.is_empty() && anim.curve_keys.is_empty() && anim.event.is_none() {
                anim.selected = None;
            }
            anim.keys.clear();
            anim.curve_keys.clear();
            anim.event = None;
        }
        if hit(Command::Delete) && !editor.anim.list_keys {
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
        if hit(Command::KeyBone) {
            editor.key_bone();
        }
        // the playhead: a frame, a key, an end
        if editor.anim.list_keys {
            // the list under the pointer moves its own selection with them
        } else if hit(Command::PreviousKey) {
            editor.step_key(false);
        } else if hit(Command::NextKey) {
            editor.step_key(true);
        } else if hit(Command::PreviousFrame) {
            editor.step_frame(-1);
        } else if hit(Command::NextFrame) {
            editor.step_frame(1);
        }
        if hit(Command::ClipStart) && !editor.anim.list_keys {
            editor.anim.playing = false;
            editor.seek_clip(0.0);
        }
        if hit(Command::ClipEnd) && !editor.anim.list_keys {
            let end = editor.clip().map_or(0.0, |clip| clip.duration);
            editor.anim.playing = false;
            editor.seek_clip(end);
        }
    } else if editor.staging() {
        if hit(Command::Delete)
            && let Picked::Manual(shape) = editor.collider.picked
        {
            match editor.collider.vertex {
                Some(point) => editor.remove_hull_point(shape, point),
                None => editor.remove_manual_shape(shape),
            }
        }
        if fixed(KeyCode::Escape) {
            // first the point, then the shape
            if editor.collider.vertex.take().is_none() {
                editor.collider.picked = Picked::None;
            }
        }
    } else if editor.editing_path() {
        if hit(Command::Delete) || hit(Command::RemovePoint) {
            editor.remove_path_point();
        }
        if fixed(KeyCode::Escape) || hit(Command::EditPath) {
            editor.path_edit = None;
        }
    } else {
        if hit(Command::EditPath) {
            editor.toggle_path_edit();
        }
        if hit(Command::Delete) && editor.selection.is_some() {
            editor.delete_all(&editor.chosen());
        }
        if fixed(KeyCode::Escape) {
            editor.sub_selection = None;
        }
    }
    // the letters fly the camera
    if hit(Command::Translate) {
        gizmo.mode = TransformGizmoMode::Translate;
    }
    if hit(Command::Rotate) {
        gizmo.mode = TransformGizmoMode::Rotate;
    }
    if hit(Command::Scale) {
        gizmo.mode = TransformGizmoMode::Scale;
    }
    if hit(Command::Focus) {
        editor.focus_requested = true;
    }
}

/// The keys of a command as a menu writes them.
fn key(editor: &Editor, command: Command) -> String {
    editor.settings.keys.text(command)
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
        bar.menu(ui, "Game", |ui| game_menu(ui, editor));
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
    if item(ui, true, "Save", &key(editor, Command::Save)) {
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
    if item(ui, can_undo, "Undo", &key(editor, Command::Undo)) {
        editor.undo();
    }
    if item(ui, can_redo, "Redo", &key(editor, Command::Redo)) {
        editor.redo();
    }
    ui.separator();
    let selection = editor.selection;
    if item(ui, selection.is_some(), "Copy", &key(editor, Command::Copy))
        && let Some(id) = selection
    {
        editor.copy(id);
    }
    if item(
        ui,
        !editor.clipboard.is_empty(),
        "Paste",
        &key(editor, Command::Paste),
    ) {
        editor.paste();
    }
    if item(
        ui,
        selection.is_some(),
        "Duplicate",
        &key(editor, Command::Duplicate),
    ) && let Some(id) = selection
    {
        editor.duplicate(id);
    }
    if item(
        ui,
        selection.is_some(),
        "Delete",
        &key(editor, Command::Delete),
    ) && let Some(id) = selection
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
    if theme::labeled_switch(ui, &mut local, "Local Space").changed() {
        set_local(gizmo, local);
    }
    let mut snap = gizmo.snap_translate.is_some();
    if theme::labeled_switch(ui, &mut snap, "Snapping").changed() {
        set_snap(gizmo, &editor.settings, snap);
    }
    theme::labeled_switch(ui, &mut editor.show_colliders, "Show Colliders");
    theme::labeled_switch(ui, &mut editor.show_cells, "Show Stream Cells").on_hover_text(
        "The squares of scenery the game spawns and despawns, brighter where a camera \
             at the focus of the view would hold them, and the terrain distance in orange.",
    );
    theme::labeled_switch(ui, &mut editor.show_lod, "Show Detail Levels");
    theme::labeled_switch(ui, &mut editor.preview_dof, "Preview Depth of Field")
        .on_hover_text("Looks through the lens of the selected camera.");
    theme::labeled_switch(ui, &mut editor.sky_effects, "Sky Camera Effects")
        .on_hover_text("Fog, hdr, bloom and tonemapping the sky of the map asks for.");
    theme::labeled_switch(ui, &mut editor.show_messages, "Messages");
    ui.separator();
    if item(
        ui,
        editor.selection.is_some(),
        "Focus Selection",
        &key(editor, Command::Focus),
    ) {
        editor.focus_requested = true;
    }
}

/// Starts the game, or ends the one that runs.
fn toggle_play(editor: &mut Editor) {
    if editor.playing {
        editor.stop_requested = true;
    } else {
        editor.play_requested = true;
    }
}

fn game_menu(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.set_min_width(200.0);
    let play = if editor.playing { "Stop" } else { "Play" };
    if item(ui, true, play, &key(editor, Command::Play)) {
        toggle_play(editor);
    }
    ui.separator();
    if item(ui, true, "Game Settings…", "") {
        editor.show_game_settings = true;
    }
    if item(ui, true, "Run Build Command", "") {
        editor.build_requested = true;
    }
    if item(ui, true, "Refresh Components", "") {
        editor.refresh_requested = true;
    }
    if item(ui, true, "Open Save Folder", "") {
        editor.status = game::open_saves(editor);
    }
    if item(ui, true, "Run Web Build", "") {
        editor.status = match crate::build::serve_web(&editor.project.root) {
            Ok(address) => {
                ui.ctx().copy_text(address.clone());
                format!("the web build runs at {address} (copied)")
            }
            Err(error) => error,
        };
    }
    let walked = editor.active_prefab.is_none() && editor.map().def.nav.enabled;
    if item(ui, walked && !editor.nav.baking(), "Bake Navigation", "") {
        crate::nav::bake(editor);
    }
    if item(ui, !editor.rebake_requested, "Retake Light", "") {
        editor.rebake_requested = true;
    }
    if item(ui, true, "Check Texts", "") {
        texts::check(editor);
        editor.workspace = Workspace::Data;
        if editor.data.text.is_none() {
            editor.data.table = None;
            editor.data.text = editor.project.texts.first().map(|doc| doc.name.clone());
        }
    }
    ui.separator();
    if item(ui, true, "Build…", &key(editor, Command::Build)) {
        editor.show_build = true;
    }
    if item(ui, true, "Open Build Folder", "") {
        editor.status = build::open_folder(editor);
    }
    ui.separator();
    theme::labeled_switch(ui, &mut editor.show_output, "Output");
    theme::labeled_switch(ui, &mut editor.show_profiler, "Profiler");
    theme::labeled_switch(ui, &mut editor.show_history, "Undo History");
    theme::labeled_switch(ui, &mut editor.settings.live_save, "Live Save")
        .on_hover_text("Saves shortly after every change, so a running game shows it at once.");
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
    let others: Vec<usize> = (0..editor.project.maps.len())
        .filter(|index| editor.fits_beside(*index))
        .collect();
    if editor.active_prefab.is_none() && !others.is_empty() {
        ui.menu_button("Show Beside", |ui| {
            for index in others {
                let mut shown = editor.shown_maps.contains(&index);
                let map = &editor.project.maps[index];
                let label = map_label(&map.name, map.dirty);
                let hint = "Shows the map in the viewport next to the open one. \
                            It can be looked at, not selected or changed.";
                if theme::labeled_switch(ui, &mut shown, label)
                    .on_hover_text(hint)
                    .changed()
                {
                    match shown {
                        true => editor.shown_maps.insert(index),
                        false => editor.shown_maps.remove(&index),
                    };
                }
            }
        });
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

/// Folder dialog, window close button and the actual leaving.
fn leave(
    mut editor: ResMut<Editor>,
    mut dialog: ResMut<ProjectDialog>,
    mut closed: MessageReader<WindowCloseRequested>,
    primary: Query<(), With<PrimaryWindow>>,
    mut switch: ResMut<switch::Switch>,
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
    if editor.leave.is_none() {
        return;
    }
    // a save that is still writing has to end first, a failed one keeps the project open
    if let Err(error) = editor.project.finish_save() {
        editor.status = format!("save failed: {error}");
        if !editor.leave_confirmed {
            return;
        }
    }
    let Some(leave) = editor.leave.take() else {
        return;
    };
    editor.leave_confirmed = false;
    match leave {
        // this editor stays on screen until the next one is
        Leave::Open(path) => {
            if switch.active() {
                return;
            }
            if let Err(error) = switch.start(path.clone()) {
                editor.status = format!("could not open {}: {error}", path.display());
            }
        }
        Leave::Quit => {
            exit.write(AppExit::Success);
        }
    }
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
        } else if matches!(editor.workspace, Workspace::Data | Workspace::Ai) {
            // the tables and the trees bring their own tools
        } else if editor.workspace == Workspace::Ui {
            ui_canvas::toolbar(ui, editor);
        } else if editor.workspace == Workspace::Vfx {
            vfx_properties::toolbar(ui, editor);
        } else if editor.workspace == Workspace::Sprites {
            sprites::toolbar(ui, editor);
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
            let (sign, hint) = match editor.playing {
                true => (icon::STOP, "Stop the game  (F5)"),
                false => (icon::PLAY, "Build the game and start it on this map  (F5)"),
            };
            if theme::icon_button(ui, sign, hint).clicked() {
                toggle_play(editor);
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
    theme::icon_toggle(
        ui,
        &mut editor.nav.show,
        icon::POLYGON,
        "Show the navigation mesh, Alt and two clicks try a way",
    );
    theme::icon_toggle(ui, &mut editor.show_effects, icon::SPARKLE, "Play effects");
    theme::icon_toggle(ui, &mut editor.animate_paths, icon::PATH, "Animate paths");
    theme::icon_toggle(ui, &mut editor.show_lod, icon::STACK, "Show detail levels");
    theme::icon_toggle(
        ui,
        &mut editor.preview_dof,
        icon::APERTURE,
        "Preview the depth of field of the selected camera",
    );
}

/// What the add menu offers for the open document: the label and the components of each entry.
pub fn presets(editor: &Editor) -> Vec<(&'static str, Vec<ComponentDef>)> {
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
    let marker = || vec![ComponentDef::Marker(mge_format::MarkerDef::default())];
    let entries: [(&str, Vec<ComponentDef>); 23] = [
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
        (
            "follow camera",
            vec![
                ComponentDef::Camera(CameraDef::Perspective {
                    fov_y: std::f32::consts::FRAC_PI_4,
                }),
                ComponentDef::FollowCamera(mge_format::FollowCameraDef {
                    target: editor.selection,
                    ..Default::default()
                }),
            ],
        ),
        (
            "character",
            vec![ComponentDef::CharacterController(
                mge_format::CharacterControllerDef::default(),
            )],
        ),
        ("marker", marker()),
        (
            "navigation modifier",
            vec![ComponentDef::NavModifier(
                mge_format::NavModifierDef::default(),
            )],
        ),
        (
            "path",
            vec![ComponentDef::Path(mge_format::PathDef::default())],
        ),
        (
            "water",
            vec![ComponentDef::Water(mge_format::WaterDef::default())],
        ),
        (
            "decal",
            vec![ComponentDef::Decal(mge_format::DecalDef::default())],
        ),
        (
            "reflection probe",
            vec![ComponentDef::ReflectionProbe(
                mge_format::ReflectionProbeDef::default(),
            )],
        ),
        (
            "light volume",
            vec![ComponentDef::LightVolume(
                mge_format::LightVolumeDef::default(),
            )],
        ),
        (
            "fog volume",
            vec![ComponentDef::FogVolume(mge_format::FogVolumeDef::default())],
        ),
        (
            "audio source",
            vec![ComponentDef::AudioSource(
                mge_format::AudioSourceDef::default(),
            )],
        ),
        (
            "particle effect",
            vec![ComponentDef::ParticleEmitter(
                mge_format::ParticleEmitterDef::default(),
            )],
        ),
        (
            "trigger",
            vec![
                ComponentDef::Collider(inspector::sensor_box()),
                ComponentDef::Trigger(mge_format::TriggerDef::default()),
            ],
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
        ("marker", marker()),
    ];
    match editor.view_kind() {
        MapKind::D2 => flat.into_iter().collect(),
        MapKind::D3 => entries.into_iter().collect(),
    }
}

/// Menu entries creating a new entity below `parent`.
pub fn add_menu(ui: &mut egui::Ui, editor: &mut Editor, parent: Option<mge_format::EntityId>) {
    for (label, components) in presets(editor) {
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
        // off by default in release builds
        ctx.options_mut(|options| options.warn_on_id_clash = true);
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
    fn the_game_windows_use_no_id_twice() {
        use crate::game_config::{GameConfig, Line, Output};
        let ctx = context();
        let mut draft = GameConfig::default();
        let found = clashes(&ctx, |ui| {
            game::settings_body(ui, &mut draft, &mut false, false);
        });
        assert!(found.is_empty(), "{}", found.join("\n"));

        let mut output = Output::default();
        for index in 0..40 {
            output.push(Line {
                // the same text twice must not clash either
                text: format!("line {}", index / 2),
                error: index % 3 == 0,
            });
        }
        let mut filter = String::new();
        let found = clashes(&ctx, |ui| game::output_body(ui, &mut output, &mut filter));
        assert!(found.is_empty(), "{}", found.join("\n"));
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
    fn the_data_panels_use_no_id_twice() {
        use mge_format::{ColumnDef, ColumnKind};

        use crate::table_edit as edit;

        let root = std::env::temp_dir().join(format!("mge_editor_data_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.project.add_table("upgrades").unwrap();
        let index = editor.project.add_table("generators").unwrap();
        let kinds = [
            ColumnKind::Bool,
            ColumnKind::Int,
            ColumnKind::Float,
            ColumnKind::Big,
            ColumnKind::Color,
            ColumnKind::Asset,
            ColumnKind::Growth,
            ColumnKind::Enum(vec!["a".into(), "b".into()]),
            ColumnKind::Row {
                table: "upgrades".into(),
            },
            ColumnKind::Row {
                table: String::new(),
            },
            ColumnKind::Modifier,
            ColumnKind::List(Box::new(ColumnKind::Int)),
            ColumnKind::List(Box::new(ColumnKind::Growth)),
            ColumnKind::List(Box::new(ColumnKind::Modifier)),
        ];
        let doc = &mut editor.project.tables[index];
        edit::change(doc, false, |def| {
            for (at, kind) in kinds.into_iter().enumerate() {
                def.columns.push(ColumnDef {
                    name: format!("column_{at}"),
                    kind,
                    doc: String::new(),
                });
            }
        });
        // the last two share an id, as a table in the making does
        for _ in 0..4 {
            edit::add_row(doc, None);
        }
        let last = doc.def.rows.len() - 1;
        doc.def.rows[last].id = doc.def.rows[last - 1].id.clone();
        let columns = doc.def.columns.len();
        let lists = [columns - 3, columns - 2, columns - 1];
        let items = [ColumnKind::Int, ColumnKind::Growth, ColumnKind::Modifier];
        for row in &mut doc.def.rows {
            for (column, kind) in lists.iter().zip(&items) {
                row.cells[*column] = mge_format::PropertyValue::List(vec![
                    kind.default_value(),
                    kind.default_value(),
                ]);
            }
        }
        editor.workspace = Workspace::Data;
        editor.data.table = Some("generators".into());

        let ctx = context();
        let mut report = Vec::new();
        for (row, column) in [
            (None, None),
            (Some(0), Some(6)),
            (Some(3), Some(3)),
            (Some(1), Some(10)),
        ] {
            editor.data.row = row;
            editor.data.column = column;
            let found = clashes(&ctx, |ui| {
                ui.columns(4, |columns| {
                    columns[0].push_id("tables", |ui| data::tables(ui, &mut editor));
                    columns[1].push_id("grid", |ui| data::grid(ui, &mut editor));
                    columns[2].push_id("curve", |ui| data::curve(ui, &mut editor));
                    columns[3].push_id("row", |ui| data::row(ui, &mut editor));
                });
            });
            report.extend(
                found
                    .into_iter()
                    .map(|clash| format!("{row:?} {column:?}: {clash}")),
            );
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_text_panels_use_no_id_twice() {
        use mge_format::{TextDef, TextEntry};

        let root = std::env::temp_dir().join(format!("mge_editor_text_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.project.world.languages = vec!["en".into(), "de".into(), "ja".into()];
        let entry = |key: &str, english: &str, german: &str| TextEntry {
            key: key.into(),
            texts: [("en", english), ("de", german)]
                .into_iter()
                .filter(|(_, text)| !text.is_empty())
                .map(|(code, text)| (code.to_owned(), text.to_owned()))
                .collect(),
            ..Default::default()
        };
        let def = TextDef {
            entries: vec![
                entry("shop.title", "Shop", "Laden"),
                entry("shop.coins", "{count} coins", "{anzahl} Münzen"),
                entry("shop.hint", "first line\nsecond line", ""),
                // the same key twice, as a table in the making has
                entry("shop.hint", "", ""),
            ],
        };
        editor.project.add_text("words", def).unwrap();
        editor.project.add_text("more", TextDef::default()).unwrap();
        editor.project.add_interface("hud").unwrap();
        editor.workspace = Workspace::Data;
        editor.data.text = Some("words".into());

        let ctx = context();
        let mut report = Vec::new();
        for row in [None, Some(0), Some(1), Some(2)] {
            editor.data.texts.row = row;
            editor.data.texts.editing = row.map(|row| (row, 0, "typed".to_owned(), false));
            let found = clashes(&ctx, |ui| {
                ui.columns(3, |columns| {
                    columns[0].push_id("tables", |ui| data::tables(ui, &mut editor));
                    columns[1].push_id("grid", |ui| data::grid(ui, &mut editor));
                    columns[2].push_id("row", |ui| data::row(ui, &mut editor));
                });
            });
            report.extend(found.into_iter().map(|clash| format!("{row:?}: {clash}")));
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_navigation_settings_use_no_id_twice() {
        use mge_format::NavAreaDef;

        let root = std::env::temp_dir().join(format!("mge_editor_nav_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let mut settings = editor.map().def.nav.clone();
        settings.enabled = true;
        // two areas of one name, as while typing
        let area = NavAreaDef {
            name: "road".into(),
            cost: 0.5,
        };
        settings.areas = vec![area.clone(), area];
        editor.set_nav(settings);

        let ctx = context();
        let found = clashes(&ctx, |ui| nav::settings(ui, &mut editor));
        assert!(found.is_empty(), "{}", found.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_path_inspectors_use_no_id_twice() {
        use mge_format::{PathDef, PathFollowerDef};

        let root = std::env::temp_dir().join(format!("mge_editor_path_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        // two points at one place, and two paths of one name
        let mut path = PathDef::default();
        path.points.push(path.points[1]);
        let track = editor.add_entity("track", None, vec![ComponentDef::Path(path.clone())]);
        editor.add_entity("track", None, vec![ComponentDef::Path(path.clone())]);
        let follower = PathFollowerDef {
            path: Some(track),
            ..Default::default()
        };
        let both = vec![
            ComponentDef::Path(path),
            ComponentDef::PathFollower(follower),
        ];
        let cart = editor.add_entity("cart", None, both);
        editor.select(Some(cart));

        let ctx = context();
        let found = clashes(&ctx, |ui| inspector::ui(ui, &mut editor));
        assert!(found.is_empty(), "{}", found.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_water_panels_use_no_id_twice() {
        use mge_format::{SeaDef, WaterDef};

        let root =
            std::env::temp_dir().join(format!("mge_editor_water_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.set_sea(Some(SeaDef::default()), false);
        let ctx = context();
        // the sea of the map, with nothing selected
        let found = clashes(&ctx, |ui| inspector::ui(ui, &mut editor));
        assert!(found.is_empty(), "{}", found.join("\n"));
        // two waters on one entity
        let water = ComponentDef::Water(WaterDef::default());
        let pond = editor.add_entity("pond", None, vec![water.clone(), water]);
        editor.select(Some(pond));
        let found = clashes(&ctx, |ui| inspector::ui(ui, &mut editor));
        assert!(found.is_empty(), "{}", found.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_decal_inspector_uses_no_id_twice() {
        use mge_format::DecalDef;

        let root =
            std::env::temp_dir().join(format!("mge_editor_decal_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        // two decals on one entity
        let decal = ComponentDef::Decal(DecalDef::default());
        let stain = editor.add_entity("stain", None, vec![decal.clone(), decal]);
        editor.select(Some(stain));
        let ctx = context();
        let found = clashes(&ctx, |ui| inspector::ui(ui, &mut editor));
        assert!(found.is_empty(), "{}", found.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_interface_panels_use_no_id_twice() {
        use mge_format::{UiLookDef, UiStyleDef, UiWidgetDef};

        use crate::ui_edit;

        let root = std::env::temp_dir().join(format!("mge_editor_ui_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.project.add_interface("theme").unwrap();
        let index = editor.project.add_interface("hud").unwrap();
        let doc = &mut editor.project.interfaces[index];
        let top = doc.def.nodes[0].id;
        let mut nodes = Vec::new();
        for kind in 0..ui_edit::KINDS.len() {
            nodes.push(ui_edit::add_node(doc, Some(top), ui_edit::widget_of(kind)).unwrap());
        }
        let text = |text: &str| UiWidgetDef::Text { text: text.into() };
        let list = doc
            .def
            .nodes
            .iter()
            .position(|node| matches!(node.widget, UiWidgetDef::List { .. }));
        let list = doc.def.nodes[list.unwrap()].id;
        let UiWidgetDef::List { items } = &mut doc
            .def
            .nodes
            .iter_mut()
            .find(|node| node.id == list)
            .unwrap()
            .widget
        else {
            unreachable!();
        };
        *items = "generators".into();
        let entry = ui_edit::add_node(doc, Some(list), text("{name} {cost:short}")).unwrap();
        for node in &mut doc.def.nodes {
            if matches!(node.widget, UiWidgetDef::Text { .. }) && node.id != entry {
                node.widget = text("{money:short} {rate:0.1} {name}");
                node.visible_if = "open".into();
            }
        }
        for name in ["plain", "loud"] {
            doc.def.styles.push(UiStyleDef {
                name: name.into(),
                look: UiLookDef::default(),
            });
        }
        doc.def.styles[1].look.style = "plain".into();
        doc.def
            .preview
            .values
            .insert("gone".into(), mge_format::PropertyValue::Bool(true));
        editor.open_interface(index);
        assert_eq!(editor.workspace, Workspace::Ui);

        let ctx = context();
        let mut report = Vec::new();
        let mut picks: Vec<(Option<u32>, Option<String>)> =
            vec![(None, None), (None, Some("loud".into()))];
        picks.extend(nodes.iter().map(|id| (Some(*id), None)));
        for (node, style) in picks {
            editor.ui_edit.node = node;
            editor.ui_edit.style = style.clone();
            let found = clashes(&ctx, |ui| {
                ui.horizontal(|ui| ui_canvas::toolbar(ui, &mut editor));
                ui.columns(5, |columns| {
                    columns[0].push_id("nodes", |ui| ui_nodes::ui(ui, &mut editor));
                    columns[1].push_id("styles", |ui| ui_styles::ui(ui, &mut editor));
                    columns[2].push_id("preview", |ui| ui_preview::ui(ui, &mut editor));
                    columns[3].push_id("canvas", |ui| ui_canvas::ui(ui, &mut editor));
                    columns[4].push_id("inspector", |ui| ui_inspector::ui(ui, &mut editor));
                });
            });
            report.extend(
                found
                    .into_iter()
                    .map(|clash| format!("{node:?} {style:?}: {clash}")),
            );
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_effect_panels_use_no_id_twice() {
        use mge_format::{AssetRef, BurstDef, EffectDef, EmitShape, EmitterDef, FrameMode};

        let root = std::env::temp_dir().join(format!("mge_editor_vfx_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let shapes = [
            EmitShape::Point,
            EmitShape::Cone {
                angle: 25.0,
                radius: 0.1,
            },
            EmitShape::Sphere {
                radius: 0.5,
                surface: true,
            },
            EmitShape::Box {
                size: bevy::math::Vec3::ONE,
            },
            EmitShape::Circle { radius: 0.5 },
        ];
        let emitters = (shapes.into_iter().enumerate())
            .map(|(index, shape)| EmitterDef {
                name: format!("emitter {index}"),
                // a sheet shows every row there is
                texture: Some(AssetRef::new("assets/textures/sheet.png")),
                frames: bevy::math::UVec2::new(4, 2),
                frame_mode: FrameMode::Fixed(3),
                bursts: vec![BurstDef::default(), BurstDef::default()],
                shape,
                ..Default::default()
            })
            .collect();
        let index = editor
            .project
            .add_effect("sparks", EffectDef { emitters })
            .unwrap();
        editor.open_effect(index);
        assert_eq!(editor.workspace, Workspace::Vfx);

        let ctx = context();
        let mut report = Vec::new();
        for emitter in 0..5 {
            editor.vfx.emitter = emitter;
            let found = clashes(&ctx, |ui| {
                ui.horizontal(|ui| vfx_properties::toolbar(ui, &mut editor));
                ui.columns(2, |columns| {
                    columns[0].push_id("emitters", |ui| vfx_emitters::ui(ui, &mut editor));
                    columns[1].push_id("properties", |ui| vfx_properties::ui(ui, &mut editor));
                });
            });
            report.extend(
                found
                    .into_iter()
                    .map(|clash| format!("emitter {emitter}: {clash}")),
            );
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sprite_panels_use_no_id_twice() {
        use mge_format::{AssetRef, FrameDef, GridDef, SpriteAnimDef, SpriteSheetDef};

        let root =
            std::env::temp_dir().join(format!("mge_editor_sheet_ids_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        std::fs::create_dir_all(root.join("assets")).unwrap();
        image::RgbaImage::from_pixel(64, 32, image::Rgba([255, 255, 255, 255]))
            .save(root.join("assets/hero.png"))
            .unwrap();
        let frames = (0..8u32)
            .map(|index| FrameDef {
                name: format!("frame_{index}"),
                rect: [index % 4 * 16, index / 4 * 16, 16, 16],
                border: [4, 4, 4, 4],
                ..Default::default()
            })
            .collect();
        let walk = SpriteAnimDef {
            name: "walk".into(),
            frames: vec![0, 1, 2, 3],
            holds: vec![1.0, 2.0],
            events: vec![(1, "step".into())],
            ..Default::default()
        };
        let idle = SpriteAnimDef {
            name: "idle".into(),
            ..Default::default()
        };
        let def = SpriteSheetDef {
            image: AssetRef::new("assets/hero.png"),
            image_size: bevy::math::UVec2::new(64, 32),
            frames,
            animations: vec![walk, idle],
            ..Default::default()
        };
        let index = editor.project.add_sheet("hero", def).unwrap();
        editor.open_sheet(index);
        assert_eq!(editor.workspace, Workspace::Sprites);

        let ctx = context();
        let mut report = Vec::new();
        let picks: [(&[usize], Option<usize>, Option<usize>, bool); 5] = [
            (&[], None, None, false),
            (&[2], None, None, true),
            (&[1, 5, 6], Some(0), None, false),
            (&[3], Some(0), Some(1), false),
            (&[], Some(1), None, false),
        ];
        for (frames, animation, place, slice) in picks {
            editor.sheet.frames = frames.to_vec();
            editor.sheet.animation = animation;
            editor.sheet.place = place;
            editor.sheet.slice = slice.then_some(crate::sheet_edit::Slice {
                grid: GridDef {
                    cell: bevy::math::UVec2::splat(16),
                    ..Default::default()
                },
                skip_empty: true,
            });
            let found = clashes(&ctx, |ui| {
                ui.horizontal(|ui| sprites::toolbar(ui, &mut editor));
                ui.columns(5, |columns| {
                    columns[0].push_id("frames", |ui| sprites::frames(ui, &mut editor));
                    columns[1].push_id("anims", |ui| sprites::anims(ui, &mut editor));
                    columns[2].push_id("canvas", |ui| sprites::canvas(ui, &mut editor));
                    columns[3].push_id("props", |ui| sprites::props(ui, &mut editor));
                    columns[4].push_id("preview", |ui| sprites::preview(ui, &mut editor));
                });
            });
            let state = format!("{frames:?} {animation:?} {place:?}");
            report.extend(found.into_iter().map(|clash| format!("{state}: {clash}")));
        }
        assert!(report.is_empty(), "{}", report.join("\n"));
        assert!(editor.sheet.picture.is_some(), "the canvas reads the image");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_build_window_uses_no_id_twice() {
        let found = clashes(&context(), build::sample);
        assert!(found.is_empty(), "{}", found.join("\n"));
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
                columns[0].push_id("bones", |ui| bones::ui(ui, &mut editor));
                columns[1].push_id("clips", |ui| clips::ui(ui, &mut editor));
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

        // a behavior tree: nothing open, then nodes of every kind with one picked each
        for part in [
            behavior_graph::trees,
            behavior_graph::graph,
            behavior_graph::node,
        ] {
            let found = clashes(&ctx, |ui| part(ui, &mut editor));
            assert!(found.is_empty(), "{found:#?}");
        }
        editor.new_behavior();
        assert!(editor.behavior_doc().is_some(), "{}", editor.status);
        for kind in [
            mge_format::KeyKind::Bool(false),
            mge_format::KeyKind::Int(0),
            mge_format::KeyKind::Float(0.0),
            mge_format::KeyKind::Text(String::new()),
            mge_format::KeyKind::Point(Some(Vec3::ZERO)),
            mge_format::KeyKind::Point(None),
            mge_format::KeyKind::Entity,
        ] {
            editor.add_behavior_key(kind);
        }
        for kind in mge_format::BehaviorKind::all() {
            editor.add_behavior_node(kind, bevy::math::Vec2::ZERO, Some(0));
            for part in [
                behavior_graph::trees,
                behavior_graph::graph,
                behavior_graph::node,
            ] {
                let found = clashes(&ctx, |ui| part(ui, &mut editor));
                assert!(found.is_empty(), "{found:#?}");
            }
        }
        editor.workspace = Workspace::Animation;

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

    #[test]
    fn the_inspector_keeps_within_its_panel_at_any_width() {
        // a widget a few pixels too wide used to widen the whole panel and push
        // the switches at the right edge of the sea and navigation out of it
        use mge_format::SeaDef;
        let root = std::env::temp_dir().join(format!("mge_editor_widths_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        editor.set_sea(Some(SeaDef::default()), false);
        let ctx = context();
        for width in [180.0f32, 240.0, 300.0, 360.0, 480.0] {
            let mut right = 0.0;
            let mut draw = |ui: &mut egui::Ui| {
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 2400.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                egui::ScrollArea::vertical().show(&mut child, |ui| {
                    inspector::ui(ui, &mut editor);
                    right = ui.min_rect().right();
                });
            };
            let input = || egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 2400.0),
                )),
                ..Default::default()
            };
            ctx.run_ui(input(), &mut draw).textures_delta.clear();
            ctx.run_ui(input(), &mut draw).textures_delta.clear();
            assert!(
                right <= width + 0.5,
                "at {width} the inspector reaches to {right}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
