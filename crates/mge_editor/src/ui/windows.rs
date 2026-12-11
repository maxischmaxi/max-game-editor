//! Operating system windows next to the editor: tools like the settings
//! and dialogs that ask something. Nothing floats inside the main window.

use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    ecs::schedule::ScheduleLabel,
    prelude::*,
    window::{
        WindowCloseRequested, WindowLevel, WindowRef, WindowResizeConstraints, WindowResolution,
    },
};
use bevy_egui::{EguiContext, EguiSchedule, egui};

use crate::{state::Editor, theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Settings,
    Messages,
    Import,
    /// Asks before something is deleted from disk.
    Confirm,
    /// Asks what to do with unsaved changes before the project is left.
    Leave,
    /// Offers the documents back an editor left unsaved when it ended.
    Recover,
    /// Asks which stays of a document that was changed outside and in the editor.
    Outside,
    /// Where the game of the project lives.
    GameSettings,
    /// What the last command of the game printed.
    Output,
    /// Builds the game to give it away.
    Build,
    /// How long the frames take, of the editor or of the game it started.
    Profiler,
    /// The steps of undo, to jump back and forth.
    History,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Settings,
        Kind::Messages,
        Kind::Import,
        Kind::Confirm,
        Kind::Leave,
        Kind::Recover,
        Kind::Outside,
        Kind::GameSettings,
        Kind::Output,
        Kind::Build,
        Kind::Profiler,
        Kind::History,
    ];

    fn title(self) -> &'static str {
        match self {
            Kind::Settings => "Settings",
            Kind::Messages => "Messages",
            Kind::Import => "Import",
            Kind::Confirm => "Delete",
            Kind::Leave => "Unsaved Changes",
            Kind::Recover => "Recover Unsaved Work",
            Kind::Outside => "Changed Outside the Editor",
            Kind::GameSettings => "Game Settings",
            Kind::Output => "Output",
            Kind::Build => "Build",
            Kind::Profiler => "Profiler",
            Kind::History => "Undo History",
        }
    }

    /// Lets window managers pick it out, e.g. to float it.
    fn name(self) -> &'static str {
        match self {
            Kind::Settings => "mge-settings",
            Kind::Messages => "mge-messages",
            Kind::Import => "mge-import",
            Kind::Confirm | Kind::Leave | Kind::Recover | Kind::Outside => "mge-dialog",
            Kind::GameSettings => "mge-game-settings",
            Kind::Output => "mge-output",
            Kind::Build => "mge-build",
            Kind::Profiler => "mge-profiler",
            Kind::History => "mge-history",
        }
    }

    fn size(self) -> (u32, u32) {
        match self {
            Kind::Settings | Kind::Import => (900, 600),
            Kind::Messages => (640, 380),
            Kind::Confirm | Kind::Leave => (420, 150),
            Kind::Recover => (520, 300),
            Kind::Outside => (480, 170),
            Kind::GameSettings => (520, 290),
            Kind::Output => (760, 420),
            Kind::Build => (620, 520),
            Kind::Profiler => (640, 560),
            Kind::History => (360, 520),
        }
    }

    /// A short question, shown at a fixed size.
    fn dialog(self) -> bool {
        matches!(
            self,
            Kind::Confirm | Kind::Leave | Kind::Recover | Kind::Outside | Kind::GameSettings
        )
    }

    /// The editor waits for an answer while the window is open.
    fn blocks(self) -> bool {
        matches!(
            self,
            Kind::Import | Kind::Confirm | Kind::Leave | Kind::Recover
        )
    }

    fn wanted(self, editor: &Editor) -> bool {
        match self {
            Kind::Settings => editor.show_settings,
            Kind::Messages => editor.show_messages,
            Kind::Import => editor.import_plan.is_some(),
            Kind::Confirm => editor.confirm.is_some(),
            Kind::Recover => !editor.recovered.is_empty(),
            Kind::Outside => editor.project.outside.len() > editor.outside_later,
            Kind::GameSettings => editor.show_game_settings,
            Kind::Output => editor.show_output,
            Kind::Build => editor.show_build,
            Kind::Profiler => editor.show_profiler,
            Kind::History => editor.show_history,
            Kind::Leave => {
                editor.leave.is_some() && !editor.leave_confirmed && editor.project.is_dirty()
            }
        }
    }

    /// The window was closed without an answer.
    pub fn dismiss(self, editor: &mut Editor) {
        match self {
            Kind::Settings => editor.show_settings = false,
            Kind::Messages => editor.show_messages = false,
            Kind::Import => editor.import_plan = None,
            Kind::Confirm => editor.confirm = None,
            Kind::Leave => editor.leave = None,
            // asked again on the next start
            Kind::Recover => editor.recovered.clear(),
            // stays left out of saves, asked again when another one changes
            Kind::Outside => editor.outside_later = editor.project.outside.len(),
            Kind::GameSettings => editor.show_game_settings = false,
            Kind::Output => editor.show_output = false,
            Kind::Build => editor.show_build = false,
            Kind::Profiler => editor.show_profiler = false,
            Kind::History => editor.show_history = false,
        }
    }
}

/// Whether a window is open that has to be answered first.
pub fn blocking(editor: &Editor) -> bool {
    Kind::ALL
        .into_iter()
        .any(|kind| kind.blocks() && kind.wanted(editor))
}

/// Egui pass of one of the windows.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pass(pub Kind);

/// An operating system window of the editor next to its main one.
#[derive(Component)]
pub struct Extra(pub Kind);

/// Camera that draws the interface of a window.
#[derive(Component)]
pub struct Canvas {
    kind: Kind,
    /// Every new window brings a new context that needs the theme.
    themed: bool,
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, open_or_close);
}

/// Opens and closes the windows as the editor asks for them.
fn open_or_close(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    windows: Query<(Entity, &Extra)>,
    canvases: Query<(Entity, &Canvas)>,
    mut closed: MessageReader<WindowCloseRequested>,
) {
    for close in closed.read() {
        if let Ok((_, window)) = windows.get(close.window) {
            window.0.dismiss(&mut editor);
        }
    }
    // what was to be deleted is gone already
    if let Some(doomed) = &editor.confirm
        && editor.doomed_name(doomed).is_none()
    {
        editor.confirm = None;
    }
    for kind in Kind::ALL {
        let open = windows.iter().find(|(_, window)| window.0 == kind);
        match (kind.wanted(&editor), open) {
            (true, None) => {
                spawn(&mut commands, kind);
                if kind == Kind::Settings {
                    editor.settings_view.focus_search = true;
                }
            }
            (false, Some((window, _))) => {
                commands.entity(window).despawn();
                for (canvas, _) in canvases.iter().filter(|(_, canvas)| canvas.kind == kind) {
                    commands.entity(canvas).despawn();
                }
            }
            _ => {}
        }
    }
}

fn spawn(commands: &mut Commands, kind: Kind) {
    let (width, height) = kind.size();
    let (min, max) = if kind.dialog() {
        // a window of a fixed size floats in tiling window managers
        ((width as f32, height as f32), (width as f32, height as f32))
    } else {
        ((380.0, 300.0), (f32::INFINITY, f32::INFINITY))
    };
    let window = commands
        .spawn((
            Extra(kind),
            Window {
                title: kind.title().to_owned(),
                name: Some(kind.name().to_owned()),
                resolution: WindowResolution::new(width, height),
                resize_constraints: WindowResizeConstraints {
                    min_width: min.0,
                    min_height: min.1,
                    max_width: max.0,
                    max_height: max.1,
                },
                resizable: !kind.dialog(),
                // a question stays above the editor it is asked in
                window_level: if kind.blocks() {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                },
                skip_taskbar: kind.dialog(),
                ..default()
            },
        ))
        .id();
    commands.spawn((
        Canvas {
            kind,
            themed: false,
        },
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
        EguiSchedule::new(Pass(kind)),
    ));
}

/// Draws into the window of a kind, filling it with a panel of the given margin.
pub fn show(
    kind: Kind,
    canvases: &mut Query<(&mut Canvas, &mut EguiContext)>,
    margin: i8,
    add: impl FnOnce(&mut egui::Ui),
) {
    let Some((mut canvas, mut context)) =
        canvases.iter_mut().find(|(canvas, _)| canvas.kind == kind)
    else {
        return;
    };
    let ctx = context.get_mut().clone();
    if !canvas.themed {
        theme::apply(&ctx);
        canvas.themed = true;
        // new fonts are only bound from the next pass on
        return;
    }
    let mut root = egui::Ui::new(
        ctx.clone(),
        egui::Id::new(("window root", kind)),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    egui::CentralPanel::default()
        .frame(theme::bar(theme::BG, egui::Margin::same(margin)))
        .show(&mut root, add);
}

/// Darkens the main window and keeps clicks out of it while a question is open.
pub fn shade(ctx: &egui::Context) {
    let screen = ctx.viewport_rect();
    let area = egui::Area::new(egui::Id::new("blocked"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.allocate_response(screen.size(), egui::Sense::click_and_drag());
            ui.painter()
                .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(120));
        });
    ctx.move_to_top(area.response.layer_id);
}
