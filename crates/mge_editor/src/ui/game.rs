//! Windows around the game of a project: where it lives and what its commands print.

use std::{
    path::PathBuf,
    sync::{
        Mutex,
        mpsc::{Receiver, channel},
    },
};

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};

use crate::{
    game_config::{self, GameConfig, Output},
    state::Editor,
    theme,
};

use super::windows::{self, Canvas, Kind, Pass};

/// What the two windows keep between frames.
#[derive(Resource, Default)]
pub struct View {
    /// The config being edited, read when the window opens.
    draft: Option<GameConfig>,
    /// A folder dialog that is still open.
    folder: Option<Mutex<Receiver<Option<PathBuf>>>>,
    /// Only lines with this text are shown.
    filter: String,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<View>()
        .add_systems(Update, (build, refresh).after(game_config::collect))
        .add_systems(Pass(Kind::GameSettings), settings)
        .add_systems(Pass(Kind::Output), output);
}

/// Runs the build command of the game once it was asked for.
fn build(mut editor: ResMut<Editor>, mut output: ResMut<Output>) {
    if !std::mem::take(&mut editor.build_requested) {
        return;
    }
    let config = game_config::of(&editor.project.root)
        .filter(|config| !config.folder.as_os_str().is_empty());
    let Some(config) = config else {
        editor.show_game_settings = true;
        return;
    };
    if config.build.trim().is_empty() {
        editor.status = "the game has no build command".to_owned();
    } else if !output.start("Building", &config.folder, &config.build, &[]) {
        editor.status = "a command is still running".to_owned();
    }
}

/// Shows the folder the game keeps its saves in. Answers with the status line.
pub(super) fn open_saves(editor: &Editor) -> String {
    let Some(folder) = game_config::of(&editor.project.root)
        .filter(|config| !config.folder.as_os_str().is_empty())
        .and_then(|config| config.save_folder())
    else {
        return "the save folder is unknown: set the game folder in the game settings".to_owned();
    };
    if !folder.is_dir() {
        return format!("the game has not saved yet: {}", folder.display());
    }
    reveal(&folder)
}

/// Shows a folder in the file manager. Answers with the status line.
pub(super) fn reveal(folder: &std::path::Path) -> String {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    match std::process::Command::new(program).arg(folder).spawn() {
        Ok(_) => format!("opened {}", folder.display()),
        Err(error) => format!("could not open {}: {error}", folder.display()),
    }
}

/// What a refresh of the game's components is waiting for.
#[derive(Default)]
enum Refresh {
    #[default]
    Idle,
    Build,
    Dump,
}

const BUILD: &str = "Building";
const DUMP: &str = "Reading components";

/// Builds the game, lets it write its schema and reads that.
fn refresh(mut editor: ResMut<Editor>, mut output: ResMut<Output>, mut stage: Local<Refresh>) {
    let done = output.done.take();
    if std::mem::take(&mut editor.refresh_requested) {
        let config = game_config::of(&editor.project.root)
            .filter(|config| !config.folder.as_os_str().is_empty());
        let Some(config) = config else {
            editor.show_game_settings = true;
            return;
        };
        if config.program.trim().is_empty() {
            editor.status = "could not read the game's components: no program is set".to_owned();
            editor.show_game_settings = true;
        } else if output.running() {
            editor.status = "a command is still running".to_owned();
        } else if config.build.trim().is_empty() {
            *stage = dump(&mut output, &editor, &config);
        } else if output.start(BUILD, &config.folder, &config.build, &[]) {
            *stage = Refresh::Build;
        }
        return;
    }
    let Some((label, ok)) = done else {
        return;
    };
    match std::mem::take(&mut *stage) {
        Refresh::Build if label == BUILD && ok => {
            if let Some(config) = game_config::of(&editor.project.root) {
                *stage = dump(&mut output, &editor, &config);
            }
        }
        Refresh::Dump if label == DUMP && ok => {
            editor.status = match editor.project.reload_schema() {
                Ok(1) => "found 1 game component".to_owned(),
                Ok(count) => format!("found {count} game components"),
                Err(error) => format!("could not read the game's components: {error}"),
            };
        }
        // a failed command reported itself
        _ => {}
    }
}

/// Starts the game so that it only writes its schema.
fn dump(output: &mut Output, editor: &Editor, config: &game_config::GameConfig) -> Refresh {
    let program = config.folder.join(config.program.trim());
    let command = format!("\"{}\"", program.display());
    let file = editor.project.root.join(mge_format::SchemaDef::FILE);
    let file = file.to_string_lossy();
    if output.start(DUMP, &config.folder, &command, &[("MGE_SCHEMA", &file)]) {
        Refresh::Dump
    } else {
        Refresh::Idle
    }
}

fn settings(
    mut canvases: Query<(&mut Canvas, &mut EguiContext)>,
    mut editor: ResMut<Editor>,
    mut view: ResMut<View>,
) {
    let view = &mut *view;
    if !editor.show_game_settings {
        view.draft = None;
        return;
    }
    let draft = view
        .draft
        .get_or_insert_with(|| game_config::of(&editor.project.root).unwrap_or_default());
    // the answer of the folder dialog
    let answer = view
        .folder
        .as_ref()
        .and_then(|waiting| waiting.lock().unwrap().try_recv().ok());
    if let Some(answer) = answer {
        view.folder = None;
        if let Some(folder) = answer {
            if draft.program.is_empty() {
                draft.program = game_config::detect(&folder).unwrap_or_default();
            }
            draft.folder = folder;
        }
    }
    let mut action = None;
    windows::show(Kind::GameSettings, &mut canvases, 12, |ui| {
        action = settings_body(ui, draft, view.folder.is_some());
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            action = Some(Action::Close);
        }
    });
    match action {
        Some(Action::Choose) => {
            let (sender, receiver) = channel();
            let start = draft.folder.clone();
            std::thread::spawn(move || {
                let mut dialog = rfd::FileDialog::new().set_title("Game Folder");
                if start.is_dir() {
                    dialog = dialog.set_directory(start);
                }
                let _ = sender.send(dialog.pick_folder());
            });
            view.folder = Some(Mutex::new(receiver));
        }
        Some(Action::Save) => {
            let remembered = game_config::remember(&editor.project.root, draft.clone());
            let written = crate::steam::write_app_id(&draft.folder, draft.steam.app_id);
            match remembered.and(written) {
                Ok(()) => editor.status = "game settings saved".to_owned(),
                Err(error) => editor.status = format!("could not save the game settings: {error}"),
            }
            editor.show_game_settings = false;
        }
        Some(Action::Close) => editor.show_game_settings = false,
        None => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Action {
    Choose,
    Save,
    Close,
}

/// The fields of the game settings. `choosing` is set while the folder dialog is open.
pub(super) fn settings_body(
    ui: &mut egui::Ui,
    draft: &mut GameConfig,
    choosing: bool,
) -> Option<Action> {
    let mut action = None;
    ui.weak("The crate of the game made with this project. Stored on this computer only.");
    ui.add_space(6.0);
    egui::Grid::new("game settings")
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            ui.label("Game folder");
            ui.horizontal(|ui| {
                let folder = draft.folder.display().to_string();
                let text = if folder.is_empty() {
                    "not set"
                } else {
                    &folder
                };
                ui.add_enabled_ui(!choosing, |ui| {
                    if ui.button("Choose…").clicked() {
                        action = Some(Action::Choose);
                    }
                });
                ui.add(egui::Label::new(egui::RichText::new(text).weak()).truncate())
                    .on_hover_text(text);
            });
            ui.end_row();

            ui.label("Build command")
                .on_hover_text("Runs in the game folder. Empty for no build step.");
            theme::text_field(ui, &mut draft.build, "cargo build", 360.0);
            ui.end_row();

            ui.label("Program")
                .on_hover_text("What the build produces, relative to the game folder.");
            ui.horizontal(|ui| {
                theme::text_field(ui, &mut draft.program, "target/debug/game", 280.0);
                let known = !draft.folder.as_os_str().is_empty();
                ui.add_enabled_ui(known, |ui| {
                    let detect = ui
                        .button("Detect")
                        .on_hover_text("Reads the package name from Cargo.toml.");
                    if detect.clicked()
                        && let Some(program) = game_config::detect(&draft.folder)
                    {
                        draft.program = program;
                    }
                });
            });
            ui.end_row();

            ui.label("Save name").on_hover_text(
                "The name the game saves under, used to find its save folder. \
                 Empty for the name of its package.",
            );
            theme::text_field(ui, &mut draft.game_name, "package name", 280.0);
            ui.end_row();

            ui.label("Steam app id").on_hover_text(
                "0 for a game that is not on Steam, 480 is the test app of Valve. \
                 Written as steam_appid.txt into the game folder, so the game starts \
                 outside Steam while developing.",
            );
            ui.add(egui::DragValue::new(&mut draft.steam.app_id).speed(1.0));
            ui.end_row();
        });
    let rest = ui.available_height() - theme::CONTROL;
    ui.add_space(rest.max(0.0));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if theme::primary_button(ui, theme::icon::FLOPPY_DISK, "Save").clicked() {
            action = Some(Action::Save);
        }
        if ui.button("Cancel").clicked() {
            action = Some(Action::Close);
        }
    });
    action
}

fn output(
    mut canvases: Query<(&mut Canvas, &mut EguiContext)>,
    mut editor: ResMut<Editor>,
    mut output: ResMut<Output>,
    mut view: ResMut<View>,
) {
    windows::show(Kind::Output, &mut canvases, 10, |ui| {
        output_body(ui, &mut output, &mut view.filter);
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            editor.show_output = false;
        }
    });
}

/// The lines of the last command below a row with its name and a filter.
pub(super) fn output_body(ui: &mut egui::Ui, output: &mut Output, filter: &mut String) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, theme::icon::TRASH, "Clear").clicked() {
                output.lines.clear();
            }
            theme::text_field(ui, filter, "Filter", 160.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if output.running() {
                    ui.spinner();
                }
                let title = if output.title.is_empty() {
                    "No command has run yet."
                } else {
                    &output.title
                };
                ui.add(egui::Label::new(egui::RichText::new(title).weak()).truncate());
            });
        });
    });
    ui.add_space(4.0);
    let wanted = filter.trim().to_lowercase();
    let shown = output
        .lines
        .iter()
        .filter(|line| wanted.is_empty() || line.text.to_lowercase().contains(&wanted))
        .collect::<Vec<_>>();
    egui::ScrollArea::both()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            theme::rows(ui, shown.len(), |ui, index| {
                let line = shown[index];
                let color = if line.text.to_lowercase().contains("error") {
                    theme::DANGER
                } else if line.error {
                    theme::WARN
                } else {
                    theme::TEXT
                };
                let text = egui::RichText::new(&line.text).monospace().color(color);
                let label = egui::Label::new(text)
                    .extend()
                    .selectable(false)
                    .sense(egui::Sense::click());
                ui.add(label).context_menu(|ui| {
                    theme::copy_item(ui, "Copy Line", &line.text);
                    let all = shown.iter().map(|line| line.text.as_str());
                    theme::copy_item(ui, "Copy All", &all.collect::<Vec<_>>().join("\n"));
                });
            });
        });
}
