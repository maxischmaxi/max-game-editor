//! The coding agents in the settings, each with a switch for the skill and the server.

use std::sync::Mutex;

use bevy::prelude::*;
use bevy_egui::egui;

use super::{Env, Part, Row, Status, apply, command, detect, survey};
use crate::{
    settings::Settings,
    state::Editor,
    theme::{self, icon},
};

/// The group of settings the list is drawn under.
pub const GROUP: &str = "Coding agents";

#[derive(Default)]
struct Scan {
    env: Option<Env>,
    rows: Option<Vec<Row>>,
    running: bool,
    said: Option<(String, bool)>,
}

static SCAN: Mutex<Scan> = Mutex::new(Scan {
    env: None,
    rows: None,
    running: false,
    said: None,
});

fn start(extra: Vec<std::path::PathBuf>, done: impl FnOnce() + Send + 'static) {
    {
        let mut scan = SCAN.lock().unwrap_or_else(|poison| poison.into_inner());
        if scan.running {
            return;
        }
        scan.running = true;
    }
    std::thread::spawn(move || {
        let env = Env::current(&extra);
        let rows = env.as_ref().map(|env| survey(&detect(env), &command()));
        let mut scan = SCAN.lock().unwrap_or_else(|poison| poison.into_inner());
        scan.env = env;
        scan.rows = Some(rows.unwrap_or_default());
        scan.running = false;
        drop(scan);
        done();
    });
}

/// Tells once at the start when a skill or server of an agent is from another editor.
pub fn plugin(app: &mut App) {
    app.add_systems(Startup, |editor: Res<Editor>| {
        start(editor.settings.agent_dirs.clone(), || {});
    });
    app.add_systems(
        Update,
        hint.run_if(|| !SCAN.lock().is_ok_and(|scan| scan.running)),
    );
}

fn hint(mut editor: ResMut<Editor>, mut told: Local<bool>) {
    if *told {
        return;
    }
    let scan = SCAN.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(rows) = &scan.rows else { return };
    *told = true;
    let old = super::cli::summary(rows);
    if old > 0 && editor.status.is_empty() {
        editor.status = format!(
            "{old} coding agents have an older skill or server of the editor, \
             Settings › Agents brings them up to date"
        );
    }
}

/// The buttons of the row: look again, add a folder.
pub fn buttons(ui: &mut egui::Ui, settings: &mut Settings) {
    let running = SCAN.lock().is_ok_and(|scan| scan.running);
    if theme::icon_button(ui, icon::ARROWS_CLOCKWISE, "Look for agents again").clicked() && !running
    {
        rescan(ui.ctx(), settings);
    }
    if theme::icon_button(
        ui,
        icon::FOLDER_PLUS,
        "Add a folder: settings of Claude Code, or a folder named skills",
    )
    .clicked()
        && let Some(folder) = rfd::FileDialog::new().pick_folder()
        && !settings.agent_dirs.contains(&folder)
    {
        settings.agent_dirs.push(folder);
        rescan(ui.ctx(), settings);
    }
    if running {
        ui.spinner();
    }
}

fn rescan(ctx: &egui::Context, settings: &Settings) {
    let ctx = ctx.clone();
    start(settings.agent_dirs.clone(), move || ctx.request_repaint());
}

/// Every agent found, below the row.
pub fn list(ui: &mut egui::Ui, settings: &mut Settings) {
    let mut scan = SCAN.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(rows) = scan.rows.clone() else {
        drop(scan);
        rescan(ui.ctx(), settings);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.spinner();
            ui.weak("Looking for agents…");
        });
        ui.add_space(8.0);
        return;
    };
    let home = scan.env.as_ref().map(|env| env.home.clone());
    let short = |path: &std::path::Path| match home.as_deref().map(|home| path.strip_prefix(home)) {
        Some(Ok(inside)) => format!("~/{}", inside.display()),
        _ => path.display().to_string(),
    };
    let exe = command();
    let mut changed = None;
    ui.add_space(4.0);
    if rows.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.weak("No coding agents found. Add their folder with the button above.");
        });
    }
    for (index, row) in rows.iter().enumerate() {
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top(),
            (1.0, theme::BORDER),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(egui::RichText::new(row.target.title).color(theme::TEXT_STRONG));
                ui.add(
                    egui::Label::new(egui::RichText::new(short(&row.target.home)).small().weak())
                        .truncate(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(14.0);
                for (part, status, name) in [
                    (Part::Mcp, &row.mcp, "Server"),
                    (Part::Skill, &row.skill, "Skill"),
                ] {
                    let Some(status) = status else { continue };
                    let place = match part {
                        Part::Skill => row
                            .target
                            .skills
                            .as_deref()
                            .map(|skills| skills.join(super::skill::NAME)),
                        Part::Mcp => row.target.mcp.as_ref().map(|(file, _)| file.clone()),
                    };
                    let place = place.map(|place| short(&place)).unwrap_or_default();
                    let usable =
                        matches!(status, Status::Missing | Status::Current | Status::Outdated);
                    let mut on = status.installed();
                    let tip = format!("{place}\n{}", status.text());
                    let switched = ui
                        .add_enabled_ui(usable, |ui| theme::switch(ui, &mut on))
                        .inner
                        .on_hover_text(&tip)
                        .on_disabled_hover_text(&tip);
                    if switched.clicked() {
                        changed = Some((index, part, on));
                    }
                    if *status == Status::Outdated
                        && theme::icon_button(ui, icon::ARROW_CLOCKWISE, "Bring up to date")
                            .clicked()
                    {
                        changed = Some((index, part, true));
                    }
                    let color = match status {
                        Status::Outdated | Status::Broken(_) | Status::Foreign => theme::WARN,
                        _ => theme::TEXT_WEAK,
                    };
                    ui.label(egui::RichText::new(name).color(color).small());
                    ui.add_space(10.0);
                }
            });
        });
        ui.add_space(6.0);
    }
    if let Some((text, failed)) = &scan.said {
        let color = if *failed {
            theme::WARN
        } else {
            theme::TEXT_WEAK
        };
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.add(egui::Label::new(egui::RichText::new(text).color(color).small()).wrap());
        });
        ui.add_space(6.0);
    }
    if let Some((index, part, on)) = changed {
        let row = &rows[index];
        let what = match part {
            Part::Skill => "skill",
            Part::Mcp => "server",
        };
        scan.said = Some(match apply(&row.target, part, on, &exe) {
            Ok(()) if on => (format!("{} has the {what} now", row.target.title), false),
            Ok(()) => (format!("The {what} is out of {}", row.target.title), false),
            Err(error) => (error, true),
        });
        // a folder that is shared changes the rows of more agents
        let targets: Vec<_> = rows.iter().map(|row| row.target.clone()).collect();
        scan.rows = Some(survey(&targets, &exe));
    }
}
