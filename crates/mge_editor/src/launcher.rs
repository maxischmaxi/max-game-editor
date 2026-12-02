//! Start window shown when the editor is started without a project.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};

use crate::{
    recent::{Pick, ProjectDialog, Recent, display_name, relaunch},
    theme::{self, icon},
};

#[derive(Resource, Default)]
struct Launcher {
    recent: Recent,
    status: String,
}

pub fn run() {
    App::new()
        .add_plugins((
            DefaultPlugins.set(WindowPlugin {
                primary_window: Some(Window {
                    title: "mge editor".into(),
                    ..default()
                }),
                ..default()
            }),
            EguiPlugin::default(),
        ))
        .insert_resource(Launcher {
            recent: Recent::load(),
            status: String::new(),
        })
        .init_resource::<ProjectDialog>()
        .add_systems(Startup, |mut commands: Commands| {
            commands.spawn(Camera2d);
        })
        .add_systems(EguiPrimaryContextPass, ui)
        .run();
    crate::recent::follow();
}

fn open(path: &Path, launcher: &mut Launcher, exit: &mut MessageWriter<AppExit>) {
    match relaunch(path) {
        Ok(()) => {
            exit.write(AppExit::Success);
        }
        Err(error) => launcher.status = format!("could not start the editor: {error}"),
    }
}

fn ui(
    mut contexts: EguiContexts,
    mut launcher: ResMut<Launcher>,
    mut dialog: ResMut<ProjectDialog>,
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

    match dialog.poll() {
        Some(Ok(folder)) => open(&folder, launcher, &mut exit),
        Some(Err(error)) => launcher.status = error,
        None => {}
    }

    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );
    root.painter()
        .rect_filled(ctx.viewport_rect(), 0, theme::BG);

    // one centered column
    let area = ctx.viewport_rect();
    let width = (area.width() - 48.0).clamp(240.0, 560.0);
    let column = egui::Rect::from_min_size(
        egui::pos2(
            area.center().x - width / 2.0,
            area.top() + (area.height() * 0.12).min(96.0),
        ),
        egui::vec2(width, area.height()),
    );
    let mut chosen: Option<PathBuf> = None;
    let mut forget: Option<PathBuf> = None;
    root.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
        ui.label(
            egui::RichText::new("mge editor")
                .font(egui::FontId::new(26.0, theme::strong_family()))
                .color(theme::TEXT_STRONG),
        );
        ui.weak("Worlds, maps and prefabs for Bevy games");
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            if theme::primary_button(ui, icon::FOLDER_OPEN, "Open Project").clicked() {
                dialog.start(Pick::Open);
            }
            if ui
                .button(theme::with_icon(
                    icon::FOLDER_PLUS,
                    "New Project",
                    theme::TEXT,
                ))
                .clicked()
            {
                dialog.start(Pick::New);
            }
        });
        if !launcher.status.is_empty() {
            ui.add_space(8.0);
            // selectable, so the text can be copied
            let status = egui::RichText::new(&launcher.status).color(theme::WARN);
            ui.add(egui::Label::new(status).selectable(true).wrap())
                .context_menu(|ui| theme::copy_item(ui, "Copy Message", &launcher.status));
        }
        ui.add_space(24.0);
        theme::section(ui, "Recent projects");
        ui.add_space(4.0);
        if launcher.recent.projects.is_empty() {
            ui.weak("Nothing opened yet");
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for path in &launcher.recent.projects {
                let exists = path.is_dir();
                let detail = if exists {
                    path.display().to_string()
                } else {
                    format!("{}  (missing)", path.display())
                };
                let size = egui::vec2(ui.available_width(), 46.0);
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    if theme::icon_button(ui, icon::X, "Remove from the list").clicked() {
                        forget = Some(path.clone());
                    }
                    let row = theme::project_row(ui, exists, &display_name(path), &detail);
                    if row.clicked() {
                        chosen = Some(path.clone());
                    }
                    // a missing project does not sense clicks itself
                    row.interact(egui::Sense::click()).context_menu(|ui| {
                        if theme::menu_item_enabled(ui, exists, icon::FOLDER_OPEN, "Open") {
                            chosen = Some(path.clone());
                        }
                        theme::copy_item(ui, "Copy Path", &path.display().to_string());
                        ui.separator();
                        if theme::menu_item(ui, icon::X, "Remove from List") {
                            forget = Some(path.clone());
                        }
                    });
                });
            }
        });
    });

    if let Some(path) = forget {
        launcher.recent.remove(&path);
        launcher.recent.save();
    }
    if let Some(path) = chosen {
        open(&path, launcher, &mut exit);
    }
    Ok(())
}
