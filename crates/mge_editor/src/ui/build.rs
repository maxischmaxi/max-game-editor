//! Window that builds the game into folders to give away.

use std::sync::{
    Mutex,
    mpsc::{Receiver, channel},
};

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};

use crate::{
    build::{self, BuildPlan, BuildReport, Check, Event, Fix, Level, Machine},
    export::Snapshot,
    game_config::{self, BuildConfig, BuildTarget, GameConfig, Output, SteamConfig, TargetKind},
    jobs::Job,
    state::Editor,
    steam, theme,
};

use super::windows::{self, Canvas, Kind, Pass};

/// A build a thread is working on.
struct Running {
    job: Job<Vec<BuildReport>>,
    events: Mutex<Receiver<Event>>,
}

/// What the build window keeps between frames.
#[derive(Resource, Default)]
pub struct View {
    /// The config being edited, read when the window opens.
    draft: Option<GameConfig>,
    /// What the checks were made for.
    checked: Option<GameConfig>,
    checks: Vec<Check>,
    /// Whether the game crate builds on the Steam crate.
    steam: bool,
    /// The targets rustup has installed, asked once.
    rust_targets: Option<Option<Vec<String>>>,
    /// The version of the installed wasm-bindgen, asked once.
    bindgen: Option<Option<String>>,
    /// The target whose command is shown.
    open: Option<usize>,
    running: Option<Running>,
    /// What the running build is doing, and the last line it printed.
    stage: String,
    line: String,
    reports: Vec<BuildReport>,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<View>()
        .add_systems(Update, advance.after(game_config::collect))
        .add_systems(Pass(Kind::Build), window);
}

/// The folder the builds of the project go to.
fn folder(editor: &Editor) -> Option<std::path::PathBuf> {
    let config = game_config::of(&editor.project.root)?;
    if config.folder.as_os_str().is_empty() {
        return None;
    }
    build::output_folder(&config.folder, &config.package.output, &editor.project.root).ok()
}

/// Shows the folder with the builds. Answers with the status line.
pub(super) fn open_folder(editor: &Editor) -> String {
    match folder(editor) {
        Some(folder) if folder.is_dir() => super::game::reveal(&folder),
        Some(folder) => format!("nothing was built yet: {}", folder.display()),
        None => "the build folder is unknown: set the game folder in the game settings".to_owned(),
    }
}

fn store(editor: &mut Editor, draft: &GameConfig) {
    if game_config::of(&editor.project.root).as_ref() == Some(draft) {
        return;
    }
    if let Err(error) = game_config::remember(&editor.project.root, draft.clone()) {
        editor.status = format!("could not save the build settings: {error}");
    }
}

/// Picks up what a running build tells, and keeps the settings when the window closes.
fn advance(mut editor: ResMut<Editor>, mut view: ResMut<View>, mut output: ResMut<Output>) {
    let view = &mut *view;
    if !editor.show_build
        && let Some(draft) = view.draft.take()
    {
        store(&mut editor, &draft);
        view.checked = None;
    }
    let Some(running) = &view.running else {
        return;
    };
    let events: Vec<Event> = match running.events.lock() {
        Ok(events) => events.try_iter().collect(),
        Err(_) => Vec::new(),
    };
    let result = running.job.poll();
    for event in events {
        match event {
            Event::Stage(stage, Some(target)) => {
                view.stage = format!("{target}: {}", stage.label())
            }
            Event::Stage(stage, None) => view.stage = stage.label().to_owned(),
            Event::Line(line) => {
                view.line.clone_from(&line.text);
                output.push(line);
            }
        }
    }
    let Some(result) = result else {
        return;
    };
    view.running = None;
    match result {
        Ok(reports) => {
            editor.status = build::summary(&reports);
            if reports.iter().any(|report| report.error.is_some()) {
                editor.show_output = true;
            }
            view.reports = reports;
        }
        Err(error) => editor.status = format!("build failed: {error}"),
    }
}

/// Saves the project and starts a build of it.
fn start(editor: &mut Editor, view: &mut View, output: &mut Output, draft: &GameConfig) {
    store(editor, draft);
    editor.save_now();
    if editor.project.is_dirty() {
        editor.status = "the build needs the project saved".to_owned();
        return;
    }
    let plan = BuildPlan {
        snapshot: Snapshot::of(&editor.project),
        crate_folder: draft.folder.clone(),
        config: draft.package.clone(),
    };
    let (sender, events) = channel();
    let job = Job::start("Building the game", move |context| {
        plan.run(context.progress(), context.cancel(), |event| {
            let _ = sender.send(event);
        })
    })
    .stoppable();
    output.title = format!("Build of {}", draft.package.name);
    output.lines.clear();
    view.reports.clear();
    view.line.clear();
    view.stage.clear();
    view.running = Some(Running {
        job,
        events: Mutex::new(events),
    });
}

enum Action {
    Build,
    Cancel,
    Recheck,
    Fix(Fix),
    Open,
    Close,
    /// Turn the targets into builds for Steam.
    SteamTargets,
    WriteUpload,
    Upload,
}

fn window(
    mut canvases: Query<(&mut Canvas, &mut EguiContext)>,
    mut editor: ResMut<Editor>,
    mut view: ResMut<View>,
    mut output: ResMut<Output>,
) {
    if !editor.show_build {
        return;
    }
    let view = &mut *view;
    let mut draft = view.draft.take().unwrap_or_else(|| {
        let mut draft = game_config::of(&editor.project.root).unwrap_or_default();
        draft.package.settle(&draft.folder);
        draft
    });
    if view.checked.as_ref() != Some(&draft) {
        let targets = view.rust_targets.get_or_insert_with(build::rust_targets);
        let machine = Machine {
            has: &build::on_path,
            rust_targets: targets.clone(),
            bindgen: view
                .bindgen
                .get_or_insert_with(build::bindgen_version)
                .clone(),
        };
        let default_map = editor.project.world.default_map.is_some();
        let root = &editor.project.root;
        view.checks = build::preflight(&draft.package, &draft.folder, root, default_map, &machine);
        view.checks.extend(build::text_checks(&editor.project));
        view.checks.extend(build::nav_checks(&editor.project));
        let manifest = std::fs::read_to_string(draft.folder.join("Cargo.toml"));
        view.steam = manifest.is_ok_and(|manifest| steam::uses_steam(&manifest));
        view.checked = Some(draft.clone());
    }
    let progress = (view.running.as_ref()).map(|running| running.job.progress().fraction());
    let mut action = None;
    let mut compress = editor.project.world.compress_textures;
    windows::show(Kind::Build, &mut canvases, 12, |ui| {
        let on_steam = view.steam.then_some(&mut draft.steam);
        let package = &mut draft.package;
        action = body(
            ui,
            package,
            &mut compress,
            &draft.folder,
            on_steam,
            view,
            progress,
        );
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            action = Some(Action::Close);
        }
    });
    if compress != editor.project.world.compress_textures {
        let before = editor.project.world.clone();
        editor.project.world.compress_textures = compress;
        editor.record_world(before);
    }
    match action {
        Some(Action::Build) => start(&mut editor, view, &mut output, &draft),
        Some(Action::Cancel) => {
            if let Some(running) = &view.running {
                running.job.cancel();
            }
        }
        Some(Action::Recheck) => {
            view.rust_targets = None;
            view.bindgen = None;
            view.checked = None;
        }
        Some(Action::Fix(Fix::IgnoreOutput)) => {
            if let Err(error) = build::ignore_output(&draft.folder, &draft.package.output) {
                editor.status = format!("could not write the .gitignore: {error}");
            }
            view.checked = None;
        }
        Some(Action::Open) => {
            store(&mut editor, &draft);
            editor.status = open_folder(&editor);
        }
        Some(Action::Close) => editor.show_build = false,
        Some(Action::SteamTargets) => {
            match steam::steam_targets(&mut draft.package, &draft.folder) {
                Ok(()) => editor.status = "the targets build for Steam".to_owned(),
                Err(error) => editor.status = format!("could not write the build script: {error}"),
            }
            view.checked = None;
        }
        Some(Action::WriteUpload) => {
            store(&mut editor, &draft);
            editor.status = match steam::write_upload(&draft.folder, &draft.package, &draft.steam) {
                Ok(script) => format!("wrote {}", script.display()),
                Err(error) => format!("no upload scripts: {error}"),
            };
            view.checked = None;
        }
        Some(Action::Upload) => {
            let script = draft.folder.join(steam::UPLOAD_SCRIPT);
            editor.status = if script.is_file() {
                super::game::reveal(&draft.folder.join(steam::UPLOAD_FOLDER));
                format!(
                    "run {} in a terminal, Steam asks for the password there",
                    steam::UPLOAD_SCRIPT
                )
            } else {
                "write the upload scripts first".to_owned()
            };
        }
        None => {}
    }
    view.draft = Some(draft);
}

fn check_row(ui: &mut egui::Ui, check: &Check) -> bool {
    let (icon, color) = match check.level {
        Level::Ok => (theme::icon::CHECK_CIRCLE, theme::TEXT_WEAK),
        Level::Warn => (theme::icon::WARNING, theme::WARN),
        Level::Fail => (theme::icon::X_CIRCLE, theme::DANGER),
    };
    let mut fix = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icon).color(color));
        if check.fix.is_some() {
            fix = ui.small_button("add").clicked();
        }
        let color = match check.level {
            Level::Ok => theme::TEXT_WEAK,
            _ => theme::TEXT,
        };
        let text = egui::RichText::new(&check.text).color(color);
        ui.add(egui::Label::new(text).truncate())
            .on_hover_text(&check.text);
    });
    fix
}

fn targets(
    ui: &mut egui::Ui,
    config: &mut BuildConfig,
    crate_folder: &std::path::Path,
    open: &mut Option<usize>,
) {
    let mut removed = None;
    for (index, target) in config.targets.iter_mut().enumerate() {
        let shown = *open == Some(index);
        ui.horizontal(|ui| {
            theme::switch(ui, &mut target.enabled);
            let caret = if shown {
                theme::icon::CARET_DOWN
            } else {
                theme::icon::CARET_RIGHT
            };
            if theme::icon_button(ui, caret, "Command and program").clicked() {
                *open = (!shown).then_some(index);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_button(ui, theme::icon::TRASH, "Remove target").clicked() {
                    removed = Some(index);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(&target.name);
                    let command = egui::RichText::new(&target.command).weak();
                    ui.add(egui::Label::new(command).truncate());
                });
            });
        });
        if shown {
            egui::Grid::new(("build target", index))
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Name");
                    theme::text_field(ui, &mut target.name, "linux", 160.0);
                    ui.end_row();
                    ui.label("Command")
                        .on_hover_text("Runs in the game folder.");
                    theme::text_field(ui, &mut target.command, "cargo build --release", 460.0);
                    ui.end_row();
                    ui.label("Program")
                        .on_hover_text("What the command produces, relative to the game folder.");
                    theme::text_field(ui, &mut target.binary, "target/release/game", 460.0);
                    ui.end_row();
                    ui.label("Kind").on_hover_text(
                        "A page is bound with wasm-bindgen and gets an index.html. A server \
                             gets a script that starts the program without a window. A macOS \
                             app is put into a bundle with the data among its resources.",
                    );
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut target.kind, TargetKind::Native, "Program");
                        ui.radio_value(&mut target.kind, TargetKind::Web, "Web page");
                        ui.radio_value(&mut target.kind, TargetKind::Server, "Server");
                        ui.radio_value(&mut target.kind, TargetKind::Mac, "macOS app");
                    });
                    ui.end_row();
                });
            ui.add_space(4.0);
        }
    }
    if let Some(index) = removed {
        config.targets.remove(index);
        *open = None;
    }
    if ui.button("Add target").clicked() {
        *open = Some(config.targets.len());
        config.targets.push(BuildTarget {
            name: "target".to_owned(),
            enabled: true,
            ..Default::default()
        });
    }
    let web = (config.targets.iter()).any(|target| target.kind == TargetKind::Web);
    if !web && ui.button("Add web target").clicked() {
        *open = Some(config.targets.len());
        let mut target = BuildTarget::web_of_crate(crate_folder, &config.name);
        target.enabled = true;
        config.targets.push(target);
    }
    let mac = (config.targets.iter()).any(|target| target.kind == TargetKind::Mac);
    if !mac && ui.button("Add macOS target").clicked() {
        *open = Some(config.targets.len());
        let mut target = BuildTarget::mac_of_crate(crate_folder, &config.name);
        target.enabled = true;
        config.targets.push(target);
    }
}

fn report_row(ui: &mut egui::Ui, report: &BuildReport) {
    let text = match &report.error {
        Some(error) => {
            egui::RichText::new(format!("{}: {error}", report.target)).color(theme::DANGER)
        }
        None => {
            let size = build::size_text(report.bytes);
            let place = report.zip.as_deref().unwrap_or(&report.folder);
            let name = place.file_name().map(|name| name.to_string_lossy());
            egui::RichText::new(format!(
                "{}: {size}, {}",
                report.target,
                name.unwrap_or_default()
            ))
        }
    };
    ui.add(egui::Label::new(text).truncate());
    for warning in &report.warnings {
        ui.add(egui::Label::new(egui::RichText::new(warning).color(theme::WARN)).truncate());
    }
}

/// What an upload to Steam needs. The password is never asked for here.
fn steam_fields(
    ui: &mut egui::Ui,
    config: &BuildConfig,
    on_steam: &mut SteamConfig,
    action: &mut Option<Action>,
) {
    theme::section(ui, "Steam");
    egui::Grid::new("build steam")
        .num_columns(2)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            let number = |ui: &mut egui::Ui, label: &str, value: &mut u32| {
                ui.label(label);
                ui.add(egui::DragValue::new(value).speed(1.0));
                ui.end_row();
            };
            number(ui, "App id", &mut on_steam.app_id);
            number(ui, "Depot linux", &mut on_steam.depot_linux);
            number(ui, "Depot windows", &mut on_steam.depot_windows);
            ui.label("Branch")
                .on_hover_text("Uploads never go to the public branch, set that live on the site.");
            theme::text_field(ui, &mut on_steam.branch, "beta", 160.0);
            ui.end_row();
            ui.label("User")
                .on_hover_text("The account that uploads. The password is asked in the terminal.");
            theme::text_field(ui, &mut on_steam.user, "steam account", 220.0);
            ui.end_row();
        });
    if let Some(problem) = steam::upload_problem(config, on_steam) {
        ui.weak(problem);
    }
    ui.horizontal(|ui| {
        if ui
            .button("Build for Steam")
            .on_hover_text(
                "Adds the steam feature to the targets and builds Linux in the Steam Runtime.",
            )
            .clicked()
        {
            *action = Some(Action::SteamTargets);
        }
        if ui.button("Write upload scripts").clicked() {
            *action = Some(Action::WriteUpload);
        }
        if ui.button("Upload").clicked() {
            *action = Some(Action::Upload);
        }
    });
}

/// The fields of a build. `progress` is set while one runs.
fn body(
    ui: &mut egui::Ui,
    config: &mut BuildConfig,
    compress: &mut bool,
    crate_folder: &std::path::Path,
    on_steam: Option<&mut SteamConfig>,
    view: &mut View,
    progress: Option<f32>,
) -> Option<Action> {
    let mut action = None;
    let running = progress.is_some();
    let bottom = theme::CONTROL + if running { 44.0 } else { 0.0 } + 8.0;
    let height = (ui.available_height() - bottom).max(0.0);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .max_height(height)
        .show(ui, |ui| {
            ui.add_enabled_ui(!running, |ui| {
                egui::Grid::new("build")
                    .num_columns(2)
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Name")
                            .on_hover_text("Names the folders and archives of the builds.");
                        theme::text_field(ui, &mut config.name, "game", 220.0);
                        ui.end_row();
                        ui.label("Version");
                        theme::text_field(ui, &mut config.version, "0.1.0", 120.0);
                        ui.end_row();
                        ui.label("Folder")
                            .on_hover_text("Where the builds go, inside the game folder.");
                        theme::text_field(ui, &mut config.output, "dist", 220.0);
                        ui.end_row();
                        if (config.targets.iter()).any(|target| target.kind == TargetKind::Mac) {
                            ui.label("Bundle id").on_hover_text(
                                "Names the macOS app to the system, like com.example.game. \
                                 Empty makes one from the name.",
                            );
                            theme::text_field(ui, &mut config.bundle_id, "com.example.game", 220.0);
                            ui.end_row();
                        }
                        ui.label("Archive")
                            .on_hover_text("Writes a zip of every build.");
                        theme::switch(ui, &mut config.zip);
                        ui.end_row();
                        ui.label("Compress textures").on_hover_text(
                            "Exports pack the textures of materials into blocks the graphics \
                             card reads, they take a fraction of the memory. Turn it off when \
                             they must stay exact to the pixel.",
                        );
                        theme::switch(ui, compress);
                        ui.end_row();
                    });
                for (from, to) in &config.extra {
                    ui.weak(format!("also ships {from} as {to}"));
                }
                theme::section(ui, "Targets");
                targets(ui, config, crate_folder, &mut view.open);
                if let Some(on_steam) = on_steam {
                    steam_fields(ui, config, on_steam, &mut action);
                }
            });
            theme::section(ui, "Checks");
            for check in &view.checks {
                if check_row(ui, check)
                    && let Some(fix) = check.fix
                {
                    action = Some(Action::Fix(fix));
                }
            }
            if ui.small_button("recheck").clicked() {
                action = Some(Action::Recheck);
            }
            if !view.reports.is_empty() {
                theme::section(ui, "Last build");
                for report in &view.reports {
                    report_row(ui, report);
                }
            }
        });
    ui.add_space(8.0);
    if let Some(progress) = progress {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&view.stage);
            let line = egui::RichText::new(&view.line).weak().monospace();
            ui.add(egui::Label::new(line).truncate());
        });
        theme::progress_bar(ui, progress);
        ui.add_space(6.0);
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let blocked = view.checks.iter().any(|check| check.level == Level::Fail);
        if running {
            if ui.button("Cancel").clicked() {
                action = Some(Action::Cancel);
            }
        } else {
            ui.add_enabled_ui(!blocked, |ui| {
                if theme::primary_button(ui, theme::icon::PACKAGE, "Build").clicked() {
                    action = Some(Action::Build);
                }
            });
        }
        if ui.button("Open folder").clicked() {
            action = Some(Action::Open);
        }
    });
    action
}

#[cfg(test)]
pub(super) fn sample(ui: &mut egui::Ui) {
    let mut config = BuildConfig::defaults("clicker", true);
    let mut view = View {
        open: Some(0),
        checks: vec![Check {
            level: Level::Warn,
            text: "dist is not ignored".to_owned(),
            fix: Some(Fix::IgnoreOutput),
        }],
        reports: vec![BuildReport {
            target: "linux".to_owned(),
            folder: "dist/clicker-linux".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut on_steam = SteamConfig::default();
    let folder = std::path::Path::new("");
    body(
        ui,
        &mut config,
        &mut true,
        folder,
        Some(&mut on_steam),
        &mut view,
        Some(0.5),
    );
}
