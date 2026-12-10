//! The projects that were opened before.

use bevy_egui::egui;
use mge_format::MapKind;

use super::{Action, Launcher, View, heading, show_status};
use crate::{
    recent::{self, display_name},
    theme::{self, icon},
};

pub fn show(ui: &mut egui::Ui, launcher: &mut Launcher, action: &mut Option<Action>) {
    ui.horizontal(|ui| {
        heading(ui, "Projects");
        if !launcher.recent.projects.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                theme::text_field(ui, &mut launcher.filter, "Filter", 180.0);
            });
        }
    });
    ui.add_space(4.0);
    show_status(ui, &launcher.status);
    ui.add_space(8.0);

    if launcher.recent.projects.is_empty() {
        empty(ui, action);
        return;
    }
    let filter = launcher.filter.trim().to_lowercase();
    let now = recent::now();
    let mut shown = 0;
    // asking the disk for every row in every frame stalls on slow drives
    type Present = (
        f64,
        std::sync::Arc<std::collections::HashSet<std::path::PathBuf>>,
    );
    let id = egui::Id::new("projects on disk");
    let time = ui.input(|input| input.time);
    let present = match ui.data(|data| data.get_temp::<Present>(id)) {
        Some((checked, present)) if time - checked < 1.0 => present,
        _ => {
            let projects = launcher.recent.projects.iter();
            let found: std::collections::HashSet<_> =
                projects.filter(|path| path.is_dir()).cloned().collect();
            let present = std::sync::Arc::new(found);
            ui.data_mut(|data| data.insert_temp::<Present>(id, (time, present.clone())));
            present
        }
    };
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for path in &launcher.recent.projects {
                let info = launcher.infos.get(path);
                let name = match info {
                    Some(info) if !info.name.is_empty() => info.name.clone(),
                    _ => display_name(path),
                };
                let location = path.display().to_string();
                if !filter.is_empty()
                    && !name.to_lowercase().contains(&filter)
                    && !location.to_lowercase().contains(&filter)
                {
                    continue;
                }
                shown += 1;
                let exists = present.contains(path);
                let detail = if exists {
                    location.clone()
                } else {
                    format!("{location}  (missing)")
                };
                let (glyph, badge) = match info.map(|info| info.kind) {
                    Some(MapKind::D3) => (icon::CUBE, "3D"),
                    Some(MapKind::D2) => (icon::SQUARES_FOUR, "2D"),
                    None => (icon::FOLDER, ""),
                };
                let opened = info.map_or(String::new(), |info| recent::ago(info.opened, now));
                let row = theme::project_row(
                    ui,
                    &theme::ProjectRow {
                        icon: glyph,
                        name: &name,
                        detail: &detail,
                        badge,
                        trailing: &opened,
                        enabled: exists,
                    },
                    theme::CONTROL + 6.0,
                );
                if row.clicked() {
                    *action = Some(Action::Open(path.clone()));
                }
                // the button to remove a project shows up with the pointer
                if ui.rect_contains_pointer(row.rect) {
                    let button = egui::Rect::from_center_size(
                        egui::pos2(
                            row.rect.right() - 8.0 - theme::CONTROL / 2.0,
                            row.rect.center().y,
                        ),
                        egui::Vec2::splat(theme::CONTROL),
                    );
                    // a child of its own, a scope would take room in the list
                    // and push the rows below down while the pointer is on one
                    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(button));
                    if theme::icon_button(&mut ui, icon::X, "Remove from the list").clicked() {
                        *action = Some(Action::Forget(path.clone()));
                    }
                }
                // a missing project does not sense clicks itself
                row.interact(egui::Sense::click()).context_menu(|ui| {
                    if theme::menu_item_enabled(ui, exists, icon::FOLDER_OPEN, "Open") {
                        *action = Some(Action::Open(path.clone()));
                    }
                    theme::copy_item(ui, "Copy Path", &location);
                    ui.separator();
                    if theme::menu_item(ui, icon::X, "Remove from List") {
                        *action = Some(Action::Forget(path.clone()));
                    }
                });
            }
            if shown == 0 {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| ui.weak("No project matches the filter"));
            }
        });
}

/// Shown before the first project exists.
fn empty(ui: &mut egui::Ui, action: &mut Option<Action>) {
    ui.add_space(ui.available_height() * 0.24);
    ui.vertical_centered(|ui| {
        ui.label(
            egui::RichText::new(icon::CUBE)
                .font(theme::icon_font(44.0))
                .color(theme::SURFACE_ACTIVE),
        );
        ui.add_space(10.0);
        ui.label(theme::strong("No projects yet"));
        ui.weak("Start from a template or open a folder that holds a project.");
        ui.add_space(16.0);
        if theme::primary_button(ui, icon::PLUS, "New Project").clicked() {
            *action = Some(Action::Show(View::New));
        }
        ui.add_space(4.0);
        if ui
            .button(theme::with_icon(
                icon::FOLDER_OPEN,
                "Open Folder…",
                theme::TEXT,
            ))
            .clicked()
        {
            *action = Some(Action::OpenFolder);
        }
    });
}
