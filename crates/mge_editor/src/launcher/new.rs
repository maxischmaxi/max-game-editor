//! Picks a template and where its project goes.

use bevy_egui::egui;
use mge_format::MapKind;

use super::{Action, Launcher, heading};
use crate::{
    templates::{self, Template},
    theme::{self, icon},
};

/// Cards in a row.
const COLUMNS: usize = 4;
const GAP: f32 = 12.0;

pub fn show(ui: &mut egui::Ui, launcher: &mut Launcher, action: &mut Option<Action>) {
    heading(ui, "New Project");
    ui.add_space(12.0);

    let width = ((ui.available_width() - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32).floor();
    ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
    for row in Template::ALL.chunks(COLUMNS) {
        ui.horizontal(|ui| {
            for &template in row {
                let picture = launcher.picture(ui.ctx(), template);
                let badge = match template.kind() {
                    MapKind::D3 => "3D",
                    MapKind::D2 => "2D",
                };
                let card = theme::template_card(
                    ui,
                    width,
                    launcher.form.template == template,
                    picture,
                    template.label(),
                    badge,
                );
                if card.clicked() {
                    launcher.form.template = template;
                }
                if card.double_clicked() {
                    *action = Some(Action::Create);
                }
            }
        });
    }
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
    ui.add_space(2.0);
    ui.weak(launcher.form.template.description());
    ui.add_space(10.0);

    let form = &mut launcher.form;
    let browse = 90.0;
    let name = 200.0;
    let location = ui.available_width() - name - browse - 16.0 - 2.0 * 16.0;
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new("Name").small().color(theme::TEXT_WEAK));
            changed |= theme::text_field(ui, &mut form.name, "My Game", name).changed();
        });
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new("Location")
                    .small()
                    .color(theme::TEXT_WEAK),
            );
            ui.horizontal(|ui| {
                changed |=
                    theme::text_field(ui, &mut form.location, "Folder", location).changed();
                if ui
                    .button(theme::with_icon(icon::FOLDER_OPEN, "Browse", theme::TEXT))
                    .clicked()
                {
                    *action = Some(Action::Browse);
                }
            });
        });
    });
    if changed {
        form.error.clear();
    }

    let root = form.root();
    ui.add_space(2.0);
    let crate_folder = crate::game_crate::folder(&root);
    if ui
        .checkbox(&mut form.game, "Create a game crate")
        .on_hover_text(format!(
            "Writes a Rust crate that loads the project to {}, the play button of the editor builds and starts it.",
            crate_folder.display()
        ))
        .changed()
    {
        form.error.clear();
    }
    let problem = if templates::folder_name(&form.name).is_empty() {
        Some("The name needs at least one letter or digit".to_owned())
    } else if !form.error.is_empty() {
        Some(form.error.clone())
    } else {
        templates::check(&root).err().or_else(|| {
            form.game
                .then(|| crate::game_crate::check(&root).err())
                .flatten()
        })
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(problem.is_none(), |ui| {
                if theme::primary_button(ui, icon::PLUS, "Create Project").clicked() {
                    *action = Some(Action::Create);
                }
            });
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let line = match &problem {
                    Some(problem) => egui::RichText::new(problem).color(theme::WARN),
                    None => egui::RichText::new(root.display().to_string())
                        .color(theme::TEXT_WEAK),
                };
                ui.add(egui::Label::new(line.small()).truncate());
            });
        });
    });
    if problem.is_some() && matches!(action, Some(Action::Create)) {
        *action = None;
    }
}
