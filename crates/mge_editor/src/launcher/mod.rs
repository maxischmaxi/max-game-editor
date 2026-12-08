//! Start window: picks or creates a project and stays open while the editor
//! loads it.

mod home;
mod loading;
mod new;

use std::path::{Path, PathBuf};

use bevy::{
    prelude::*,
    window::{
        MonitorSelection, PrimaryWindow, RequestRedraw, WindowPosition, WindowResizeConstraints,
        WindowResolution,
    },
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};

use crate::{
    handoff::{Event, Loader, Report},
    recent::{self, Infos, Pick, ProjectDialog, Recent, display_name},
    templates::{self, Template},
    theme::{self, icon},
};

/// Size of the window, it cannot be resized.
const SIZE: Vec2 = Vec2::new(880.0, 560.0);
const HEADER: f32 = 44.0;
const RAIL: f32 = 200.0;
/// Space around the content of a view.
const PAD: f32 = 24.0;

/// What the start window opens with.
pub enum Start {
    /// The list of projects.
    Home,
    /// A project that is loaded right away.
    Load { path: PathBuf, map: Option<String> },
}

/// A project the editor is loading.
struct Loading {
    path: PathBuf,
    map: Option<String>,
    name: String,
    loader: Loader,
    progress: f32,
    label: String,
}

/// A project the editor could not load.
struct Failed {
    path: PathBuf,
    map: Option<String>,
    name: String,
    message: String,
}

enum View {
    Home,
    New,
    Loading(Loading),
    Failed(Failed),
}

/// What the user fills in to create a project.
struct Form {
    template: Template,
    name: String,
    location: String,
    error: String,
    /// Also writes a crate for the game next to the project.
    game: bool,
}

/// What a click asks for, done after the frame is drawn.
enum Action {
    Show(View),
    Open(PathBuf),
    Forget(PathBuf),
    OpenFolder,
    Browse,
    Create,
    Retry,
    Quit,
}

#[derive(Resource)]
struct Launcher {
    recent: Recent,
    infos: Infos,
    view: View,
    status: String,
    filter: String,
    form: Form,
    previews: Vec<(Template, egui::TextureHandle)>,
}

pub fn run(start: Start) {
    let recent = Recent::load();
    let mut launcher = Launcher {
        form: Form::new(&recent),
        recent,
        infos: Infos::load(),
        view: View::Home,
        status: String::new(),
        filter: String::new(),
        previews: Vec::new(),
    };
    if let Start::Load { path, map } = start {
        launcher.load(path, map);
    }
    // wayland places windows itself and knows no primary monitor
    let position = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        WindowPosition::Automatic
    } else {
        WindowPosition::Centered(MonitorSelection::Primary)
    };
    App::new()
        .add_plugins((
            DefaultPlugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "mge editor".into(),
                    // lets window managers pick it out
                    name: Some("mge-launcher".into()),
                    resolution: WindowResolution::new(SIZE.x as u32, SIZE.y as u32),
                    // a window of a fixed size floats in tiling window managers
                    resize_constraints: WindowResizeConstraints {
                        min_width: SIZE.x,
                        min_height: SIZE.y,
                        max_width: SIZE.x,
                        max_height: SIZE.y,
                    },
                    resizable: false,
                    decorations: false,
                    position,
                    ..default()
                }),
                ..default()
            }),
            EguiPlugin::default(),
        ))
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::reactive_low_power(std::time::Duration::from_millis(100)),
        })
        .insert_resource(ClearColor(Color::srgb_u8(0x0f, 0x10, 0x13)))
        .insert_resource(launcher)
        .init_resource::<ProjectDialog>()
        .add_systems(Startup, |mut commands: Commands| {
            commands.spawn(Camera2d);
        })
        .add_systems(Update, track)
        .add_systems(EguiPrimaryContextPass, ui)
        .add_systems(Last, stop_loading)
        .run();
    recent::follow();
}

impl Form {
    fn new(recent: &Recent) -> Self {
        // new projects go next to the last one
        let location = recent
            .projects
            .first()
            .and_then(|path| path.parent())
            .map(Path::to_path_buf)
            .or_else(|| {
                std::env::var_os("HOME")
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .map(PathBuf::from)
            })
            .unwrap_or_default();
        let mut form = Self {
            template: Template::Primitives3d,
            name: String::new(),
            location: location.display().to_string(),
            error: String::new(),
            game: false,
        };
        form.name = form.free_name();
        form
    }

    /// A name whose folder does not exist yet.
    fn free_name(&self) -> String {
        let taken = |name: &str| {
            Path::new(&self.location)
                .join(templates::folder_name(name))
                .exists()
        };
        (1..100)
            .map(|index| match index {
                1 => "My Game".to_owned(),
                index => format!("My Game {index}"),
            })
            .find(|name| !taken(name))
            .unwrap_or_else(|| "My Game".to_owned())
    }

    /// Folder the project is created in.
    fn root(&self) -> PathBuf {
        Path::new(self.location.trim()).join(templates::folder_name(&self.name))
    }
}

impl Launcher {
    /// Name of a project as the list shows it.
    fn name_of(&self, path: &Path) -> String {
        match self.infos.get(path) {
            Some(info) if !info.name.is_empty() => info.name.clone(),
            _ => display_name(path),
        }
    }

    /// Starts an editor that loads the project in the background.
    fn load(&mut self, path: PathBuf, map: Option<String>) {
        let name = self.name_of(&path);
        self.view = match Loader::start(&path, map.as_deref()) {
            Ok(loader) => View::Loading(Loading {
                path,
                map,
                name,
                loader,
                progress: 0.0,
                label: "Starting editor".into(),
            }),
            Err(error) => View::Failed(Failed {
                path,
                map,
                name,
                message: format!("could not start the editor: {error}"),
            }),
        };
    }

    fn picture(&mut self, ctx: &egui::Context, template: Template) -> Option<egui::TextureId> {
        if let Some((_, texture)) = self.previews.iter().find(|(known, _)| *known == template) {
            return Some(texture.id());
        }
        let picture = image::load_from_memory(template.preview()).ok()?.to_rgba8();
        let size = [picture.width() as usize, picture.height() as usize];
        let texture = ctx.load_texture(
            template.slug(),
            egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw()),
            egui::TextureOptions::LINEAR,
        );
        let id = texture.id();
        self.previews.push((template, texture));
        Some(id)
    }
}

/// Follows the editor that loads the project.
fn track(
    mut launcher: ResMut<Launcher>,
    dialog: Res<ProjectDialog>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut exit: MessageWriter<AppExit>,
) {
    if dialog.pick().is_some() {
        // the answer of the dialog arrives without an event of the window
        redraw.write(RequestRedraw);
    }
    let View::Loading(loading) = &mut launcher.view else {
        return;
    };
    redraw.write(RequestRedraw);
    let mut failure: Option<String> = None;
    let mut shown = false;
    for event in loading.loader.poll() {
        match event {
            Event::Report(Report::Stage { progress, label }) => {
                loading.progress = loading.progress.max(progress);
                loading.label = label;
            }
            Event::Report(Report::Ready) => {
                loading.progress = 1.0;
                loading.label = "Opening editor".into();
            }
            Event::Report(Report::Shown) => shown = true,
            Event::Report(Report::Error(text)) => failure = Some(text),
            Event::Exited(code) => {
                failure.get_or_insert_with(|| match code {
                    Some(code) => format!("the editor stopped with exit code {code}"),
                    None => "the editor stopped unexpectedly".into(),
                });
            }
        }
    }
    if shown {
        // the editor is on screen, this process only waits for it from now on
        if let View::Loading(loading) = std::mem::replace(&mut launcher.view, View::Home)
            && let Some(child) = loading.loader.into_child()
        {
            recent::adopt(child);
        }
        exit.write(AppExit::Success);
    } else if let Some(message) = failure
        && let View::Loading(loading) = std::mem::replace(&mut launcher.view, View::Home)
    {
        launcher.view = View::Failed(Failed {
            path: loading.path,
            map: loading.map,
            name: loading.name,
            message,
        });
    }
}

/// A start window that closes takes the editor it was loading with it.
fn stop_loading(mut exits: MessageReader<AppExit>, mut launcher: ResMut<Launcher>) {
    if exits.read().next().is_some() && matches!(launcher.view, View::Loading(_)) {
        launcher.view = View::Home;
    }
}

fn ui(
    mut contexts: EguiContexts,
    mut launcher: ResMut<Launcher>,
    mut dialog: ResMut<ProjectDialog>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    mut exit: MessageWriter<AppExit>,
    mut themed: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !*themed {
        theme::apply(ctx);
        *themed = true;
        // new fonts are only bound from the next pass on
        return Ok(());
    }
    let launcher = &mut *launcher;
    let mut action: Option<Action> = None;

    let browsing = dialog.pick() == Some(Pick::Folder);
    match dialog.poll() {
        Some(Ok(folder)) if browsing => {
            launcher.form.location = folder.display().to_string();
            launcher.form.error.clear();
        }
        Some(Ok(folder)) => action = Some(Action::Open(folder)),
        Some(Err(error)) => launcher.status = error,
        None => {}
    }

    let area = ctx.viewport_rect();
    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(area),
    );
    root.painter().rect_filled(area, 0, theme::BG);

    let (header, body) = area.split_top_bottom_at_y(area.top() + HEADER);
    if show_header(&mut root, header, &mut action) {
        window.start_drag_move();
    }

    let busy = matches!(launcher.view, View::Loading(_) | View::Failed(_));
    let content = if busy {
        body
    } else {
        let (rail, content) = body.split_left_right_at_x(body.left() + RAIL);
        show_rail(&mut root, rail, launcher, &mut action);
        content
    };
    let inner = content.shrink(PAD);
    root.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.set_clip_rect(content);
        match &launcher.view {
            View::Home => home::show(ui, launcher, &mut action),
            View::New => new::show(ui, launcher, &mut action),
            View::Loading(loading) => loading::show(ui, loading, &mut action),
            View::Failed(failed) => loading::show_failed(ui, failed, &mut action),
        }
    });
    // without decorations the window needs an edge of its own
    root.painter().rect_stroke(
        area,
        0,
        egui::Stroke::new(1.0, theme::BORDER),
        egui::StrokeKind::Inside,
    );

    match action {
        Some(Action::Show(view)) => {
            launcher.status.clear();
            launcher.view = view;
        }
        Some(Action::Open(path)) => {
            launcher.status.clear();
            launcher.load(path, None);
        }
        Some(Action::Forget(path)) => {
            launcher.recent.remove(&path);
            launcher.recent.save();
            if matches!(launcher.view, View::Failed(_)) {
                launcher.view = View::Home;
            }
        }
        Some(Action::OpenFolder) => dialog.start(Pick::Open),
        Some(Action::Browse) => dialog.start(Pick::Folder),
        Some(Action::Create) => {
            let root = launcher.form.root();
            let form = &launcher.form;
            let created = templates::create(form.template, &root).and_then(|()| {
                if form.game {
                    templates::add_game(form.template, &root, form.name.trim())?;
                }
                Ok(())
            });
            match created {
                Ok(()) => {
                    launcher.form.error.clear();
                    launcher.load(root, None);
                    // the next project gets a name of its own
                    launcher.form.name = launcher.form.free_name();
                }
                Err(error) => launcher.form.error = error.to_string(),
            }
        }
        Some(Action::Retry) => {
            if let View::Failed(failed) = std::mem::replace(&mut launcher.view, View::Home) {
                launcher.load(failed.path, failed.map);
            }
        }
        Some(Action::Quit) => {
            exit.write(AppExit::Success);
        }
        None => {}
    }
    Ok(())
}

/// Title bar of the window. Returns whether the window is dragged by it.
fn show_header(root: &mut egui::Ui, rect: egui::Rect, action: &mut Option<Action>) -> bool {
    let painter = root.painter().clone();
    painter.rect_filled(rect, 0, theme::PANEL);
    painter.hline(
        rect.x_range(),
        rect.bottom(),
        egui::Stroke::new(1.0, theme::BORDER),
    );
    let drag = root.interact(rect, "header".into(), egui::Sense::drag());
    let mark = painter.text(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon::CUBE,
        theme::icon_font(18.0),
        theme::ACCENT,
    );
    let name = painter.text(
        egui::pos2(mark.right() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "mge editor",
        egui::FontId::new(13.5, theme::strong_family()),
        theme::TEXT_STRONG,
    );
    painter.text(
        egui::pos2(name.right() + 8.0, rect.center().y + 0.5),
        egui::Align2::LEFT_CENTER,
        concat!("v", env!("CARGO_PKG_VERSION")),
        egui::FontId::proportional(11.5),
        theme::TEXT_WEAK,
    );
    let button = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 9.0 - theme::CONTROL / 2.0, rect.center().y),
        egui::Vec2::splat(theme::CONTROL),
    );
    root.scope_builder(egui::UiBuilder::new().max_rect(button), |ui| {
        if theme::icon_button(ui, icon::X, "Close").clicked() {
            *action = Some(Action::Quit);
        }
    });
    drag.drag_started()
}

/// Navigation at the left edge.
fn show_rail(
    root: &mut egui::Ui,
    rect: egui::Rect,
    launcher: &Launcher,
    action: &mut Option<Action>,
) {
    root.painter().rect_filled(rect, 0, theme::PANEL);
    root.painter().vline(
        rect.right(),
        rect.y_range(),
        egui::Stroke::new(1.0, theme::BORDER),
    );
    let inner = rect.shrink2(egui::vec2(10.0, 12.0));
    root.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let home = matches!(launcher.view, View::Home);
        if theme::nav_item(ui, home, icon::CLOCK_COUNTER_CLOCKWISE, "Projects").clicked() {
            *action = Some(Action::Show(View::Home));
        }
        let new = matches!(launcher.view, View::New);
        if theme::nav_item(ui, new, icon::PLUS, "New Project").clicked() {
            *action = Some(Action::Show(View::New));
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);
        if theme::nav_item(ui, false, icon::FOLDER_OPEN, "Open Folder…").clicked() {
            *action = Some(Action::OpenFolder);
        }
    });
}

/// Warning the user can select and copy.
fn show_status(ui: &mut egui::Ui, text: &str) {
    if text.is_empty() {
        return;
    }
    let status = egui::RichText::new(text).color(theme::WARN);
    ui.add(egui::Label::new(status).selectable(true).wrap())
        .context_menu(|ui| theme::copy_item(ui, "Copy Message", text));
}

/// Heading of a view.
fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(egui::FontId::new(20.0, theme::strong_family()))
            .color(theme::TEXT_STRONG),
    );
}
