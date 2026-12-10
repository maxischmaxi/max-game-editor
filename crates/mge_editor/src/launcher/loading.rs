//! Progress of the editor that loads a project, and what went wrong.

use bevy_egui::egui;

use super::{Action, Failed, Loading, View};
use crate::theme::{self, icon};

/// Width of the column in the middle of the window.
const COLUMN: f32 = 420.0;

fn column(ui: &mut egui::Ui, top: f32, add: impl FnOnce(&mut egui::Ui)) {
    let area = ui.available_rect_before_wrap();
    let rect = egui::Rect::from_min_size(
        egui::pos2(
            area.center().x - COLUMN / 2.0,
            area.top() + area.height() * top,
        ),
        egui::vec2(COLUMN, area.height()),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add);
}

fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(egui::FontId::new(22.0, theme::strong_family()))
            .color(theme::TEXT_STRONG),
    );
}

pub fn show(ui: &mut egui::Ui, loading: &Loading, action: &mut Option<Action>) {
    column(ui, 0.3, |ui| {
        ui.label(
            egui::RichText::new("OPENING PROJECT")
                .font(egui::FontId::new(10.5, theme::strong_family()))
                .color(theme::TEXT_WEAK),
        );
        title(ui, &loading.name);
        let path = egui::RichText::new(loading.path.display().to_string())
            .small()
            .color(theme::TEXT_WEAK);
        ui.add(egui::Label::new(path).truncate());
        ui.add_space(28.0);
        theme::progress_bar(ui, loading.progress);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&loading.label).color(theme::TEXT));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let percent = (loading.progress * 100.0).round() as u32;
                ui.label(egui::RichText::new(format!("{percent} %")).color(theme::TEXT_WEAK));
            });
        });
        ui.add_space(28.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if ui
                .button(theme::with_icon(icon::X, "Cancel", theme::TEXT))
                .clicked()
            {
                *action = Some(Action::Show(View::Home));
            }
        });
    });
}

pub fn show_failed(ui: &mut egui::Ui, failed: &Failed, action: &mut Option<Action>) {
    column(ui, 0.24, |ui| {
        ui.label(
            egui::RichText::new(icon::WARNING)
                .font(theme::icon_font(30.0))
                .color(theme::WARN),
        );
        ui.add_space(6.0);
        title(ui, &format!("Could not open {}", failed.name));
        let path = egui::RichText::new(failed.path.display().to_string())
            .small()
            .color(theme::TEXT_WEAK);
        ui.add(egui::Label::new(path).truncate());
        ui.add_space(14.0);
        egui::ScrollArea::vertical()
            .max_height(120.0)
            .show(ui, |ui| super::show_status(ui, &failed.message));
        ui.add_space(22.0);
        ui.horizontal(|ui| {
            if theme::primary_button(ui, icon::ARROW_CLOCKWISE, "Retry").clicked() {
                *action = Some(Action::Retry);
            }
            if ui
                .button(theme::with_icon(icon::ARROW_LEFT, "Back", theme::TEXT))
                .clicked()
            {
                *action = Some(Action::Show(View::Home));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(theme::with_icon(
                        icon::X,
                        "Remove from List",
                        theme::TEXT_WEAK,
                    ))
                    .clicked()
                {
                    *action = Some(Action::Forget(failed.path.clone()));
                }
            });
        });
    });
}
