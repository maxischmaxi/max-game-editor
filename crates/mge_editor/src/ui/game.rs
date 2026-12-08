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
    /// The game folder is kept on this machine instead of in the project.
    local: bool,
    /// A folder dialog that is still open.
    folder: Option<Mutex<Receiver<Option<PathBuf>>>>,
    /// Only lines with this text are shown.
    filter: String,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<View>()
        .add_systems(Update, (build, refresh).chain().after(game_config::collect))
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
    } else if !config.program.trim().is_empty() {
        // a build may have changed the components, so they are read again
        editor.refresh_requested = true;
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

/// What a row of commands of the game is waiting for.
#[derive(Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    /// The build of a refresh.
    Build,
    Dump,
    /// The build in front of a start of the game.
    PlayBuild,
    /// The new build tells its components before it starts.
    PlayDump,
    /// The project is still being written, the game reads it from the disk.
    PlaySave,
    Play,
}

const BUILD: &str = "Building";
const DUMP: &str = "Reading components";
const PLAY: &str = "Game";

/// The config of a game whose folder is known, the settings open without one.
fn config_or_settings(editor: &mut Editor) -> Option<GameConfig> {
    let config = game_config::of(&editor.project.root)
        .filter(|config| !config.folder.as_os_str().is_empty());
    if config.is_none() {
        editor.show_game_settings = true;
    }
    config
}

/// Runs what was asked for in the game menu: a refresh of the components, or the game itself.
fn refresh(mut editor: ResMut<Editor>, mut output: ResMut<Output>, mut stage: Local<Stage>) {
    let done = output.done.take();
    if std::mem::take(&mut editor.stop_requested) && editor.playing {
        if *stage == Stage::PlaySave {
            editor.status = "game stopped".to_owned();
        }
        *stage = Stage::Idle;
        output.stop();
    }
    if std::mem::take(&mut editor.refresh_requested)
        && let Some(config) = config_or_settings(&mut editor)
    {
        if config.program.trim().is_empty() {
            editor.status = "could not read the game's components: no program is set".to_owned();
            editor.show_game_settings = true;
        } else if output.running() {
            editor.status = "a command is still running".to_owned();
        } else if config.build.trim().is_empty() {
            *stage = dump(&mut output, &editor, &config);
        } else if output.start(BUILD, &config.folder, &config.build, &[]) {
            *stage = Stage::Build;
        }
    }
    if std::mem::take(&mut editor.play_requested)
        && let Some(config) = config_or_settings(&mut editor)
    {
        if config.program.trim().is_empty() {
            editor.status = "could not start the game: no program is set".to_owned();
            editor.show_game_settings = true;
        } else if output.running() {
            editor.status = "a command is still running".to_owned();
        } else {
            // the game reads the project from the disk
            if editor.project.is_dirty() {
                editor.save_quietly();
            }
            if config.build.trim().is_empty() {
                *stage = Stage::PlaySave;
            } else if output.start(BUILD, &config.folder, &config.build, &[]) {
                *stage = Stage::PlayBuild;
            }
        }
    }
    if let Some((label, ok)) = done {
        match std::mem::take(&mut *stage) {
            Stage::Build if label == BUILD && ok => {
                if let Some(config) = game_config::of(&editor.project.root) {
                    *stage = dump(&mut output, &editor, &config);
                }
            }
            Stage::Dump if label == DUMP && ok => {
                editor.status = match editor.project.reload_schema() {
                    Ok(1) => "found 1 game component".to_owned(),
                    Ok(count) => format!("found {count} game components"),
                    Err(error) => format!("could not read the game's components: {error}"),
                };
            }
            Stage::PlayBuild if label == BUILD && ok => {
                *stage = match game_config::of(&editor.project.root) {
                    Some(config) => match dump(&mut output, &editor, &config) {
                        Stage::Dump => Stage::PlayDump,
                        other => other,
                    },
                    None => Stage::Idle,
                };
            }
            Stage::PlayDump if label == DUMP => {
                // a game that cannot tell its components still starts
                if ok && let Err(error) = editor.project.reload_schema() {
                    editor.status = format!("could not read the game's components: {error}");
                }
                *stage = Stage::PlaySave;
            }
            Stage::Play if label == PLAY && ok => editor.status = "the game ended".to_owned(),
            // a failed command reported itself
            _ => {}
        }
    }
    if *stage == Stage::PlaySave && !editor.project.saving() {
        *stage = match game_config::of(&editor.project.root) {
            Some(config) => play(&mut output, &mut editor, &config),
            None => Stage::Idle,
        };
    }
    editor.playing = matches!(
        *stage,
        Stage::PlayBuild | Stage::PlayDump | Stage::PlaySave | Stage::Play
    );
}

/// What the game is told about the project: the folder, its world and the map that is open.
fn play_env(editor: &Editor) -> [(&'static str, String); 3] {
    use mge_runtime::launch::{ENV_MAP, ENV_PROJECT, ENV_WORLD};
    [
        (ENV_PROJECT, editor.project.root.to_string_lossy().into_owned()),
        (ENV_WORLD, editor.project.world_file.clone()),
        (ENV_MAP, editor.map().name.clone()),
    ]
}

/// Starts the game on the project.
fn play(output: &mut Output, editor: &mut Editor, config: &GameConfig) -> Stage {
    let program = config.folder.join(config.program.trim());
    if !program.is_file() {
        editor.status = format!("could not start the game: {} is missing", program.display());
        editor.show_game_settings = true;
        return Stage::Idle;
    }
    let command = format!("\"{}\"", program.display());
    let env = play_env(editor);
    // the assets of the game itself lie in its crate, like under `cargo run`
    let own = config.folder.to_string_lossy();
    let mut env: Vec<(&str, &str)> = env.iter().map(|(key, value)| (*key, value.as_str())).collect();
    env.push(("BEVY_ASSET_ROOT", &own));
    if output.play(PLAY, &config.folder, &command, &env) {
        editor.status = format!("the game runs on {}", editor.map().name);
        Stage::Play
    } else {
        Stage::Idle
    }
}

/// Starts the game so that it only writes its schema.
fn dump(output: &mut Output, editor: &Editor, config: &GameConfig) -> Stage {
    let program = config.folder.join(config.program.trim());
    let command = format!("\"{}\"", program.display());
    let file = editor.project.root.join(mge_format::SchemaDef::FILE);
    let file = file.to_string_lossy();
    if output.start(DUMP, &config.folder, &command, &[("MGE_SCHEMA", &file)]) {
        Stage::Dump
    } else {
        Stage::Idle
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
    if view.draft.is_none() {
        view.local = game_config::folder_is_local(&editor.project.root);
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
        action = settings_body(ui, draft, &mut view.local, view.folder.is_some());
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
            let remembered =
                game_config::remember_folder(&editor.project.root, draft.clone(), view.local);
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
    local: &mut bool,
    choosing: bool,
) -> Option<Action> {
    let mut action = None;
    ui.weak(format!(
        "The crate of the game made with this project. Stored in the project as {}.",
        game_config::FILE
    ));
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

            ui.label("");
            ui.checkbox(local, "Keep the folder on this computer only")
                .on_hover_text(
                    "For a game folder that is somewhere else here than the project says. \
                     The folder stored in the project stays as it is.",
                );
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
