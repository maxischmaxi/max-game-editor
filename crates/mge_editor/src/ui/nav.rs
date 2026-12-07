//! The navigation settings of the open map.

use bevy_egui::egui;
use mge_format::NavAreaDef;

use super::inspector::{drag, grid, row_hint};
use crate::nav::{self, Status};
use crate::nav_bake::MANY_CELLS;
use crate::state::Editor;
use crate::theme::{self, icon};

pub fn settings(ui: &mut egui::Ui, editor: &mut Editor) {
    let before = editor.map().def.nav.clone();
    let mut after = before.clone();
    let mut bake = false;
    let mut cancel = false;
    let state = nav::status(editor);
    let trailing = |ui: &mut egui::Ui| {
        theme::switch(ui, &mut after.enabled)
            .on_hover_text("Bake a mesh that agents find their way on");
    };
    theme::fold(ui, "navigation", "Navigation", trailing, |ui| {
        if !before.enabled {
            ui.label(
                egui::RichText::new("off, nothing is baked or loaded").color(theme::TEXT_WEAK),
            );
            return;
        }
        grid(ui, "navigation", |ui| {
            row_hint(
                ui,
                "agent radius",
                "How far the mesh stays away from walls",
                |ui| {
                    drag(ui, &mut after.agent_radius, 0.01, 0.05);
                },
            );
            row_hint(ui, "agent height", "Lower passages are closed", |ui| {
                drag(ui, &mut after.agent_height, 0.01, 0.1);
            });
            row_hint(
                ui,
                "max slope",
                "Degrees, steeper ground is not walked",
                |ui| {
                    drag(ui, &mut after.max_slope, 0.5, 0.0);
                    after.max_slope = after.max_slope.min(89.0);
                },
            );
            row_hint(ui, "step height", "Ledges up to this are climbed", |ui| {
                drag(ui, &mut after.step_height, 0.01, 0.0);
            });
            row_hint(
                ui,
                "cell size",
                "Finer cells follow the world closer and take longer",
                |ui| {
                    drag(ui, &mut after.cell_size, 0.01, 0.05);
                },
            );
        });
        ui.add_space(4.0);
        ui.label(egui::RichText::new("Areas").color(theme::TEXT_WEAK));
        let mut removed = None;
        for (index, area) in after.areas.iter_mut().enumerate() {
            ui.push_id(("area", index), |ui| {
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 110.0).max(60.0);
                    theme::text_field(ui, &mut area.name, "name", width);
                    ui.add(
                        egui::DragValue::new(&mut area.cost)
                            .speed(0.05)
                            .range(0.01..=1000.0)
                            .prefix("cost "),
                    )
                    .on_hover_text("What a metre costs, plain ground costs 1");
                    if theme::icon_button(ui, icon::TRASH, "Remove the area").clicked() {
                        removed = Some(index);
                    }
                });
            });
        }
        if let Some(index) = removed {
            after.areas.remove(index);
        }
        if after.areas.len() < 254 && ui.button("Add area").clicked() {
            let name = format!("area {}", after.areas.len() + 1);
            after.areas.push(NavAreaDef { name, cost: 2.0 });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| match state {
            Status::Baking(share) => {
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                ui.add(egui::ProgressBar::new(share).desired_width(ui.available_width()));
            }
            _ => {
                bake = theme::primary_button(ui, icon::POLYGON, "Bake").clicked();
                let (text, color) = match state {
                    Status::NotBaked => ("not baked", theme::WARN),
                    Status::Stale => ("out of date", theme::WARN),
                    _ => ("baked, up to date", theme::TEXT_WEAK),
                };
                ui.label(egui::RichText::new(text).color(color));
            }
        });
        if editor.nav.cells > MANY_CELLS {
            let text = "the map is large for this cell size, the bake takes long";
            ui.label(egui::RichText::new(text).color(theme::WARN));
        }
        if editor.nav.skipped > 0 {
            let text = format!(
                "{} colliders made of a model are not read",
                editor.nav.skipped
            );
            ui.label(egui::RichText::new(text).color(theme::WARN))
                .on_hover_text("Use a collider asset or a simple shape for what blocks the way");
        }
    });
    if after != before {
        editor.set_nav(after);
    }
    if cancel {
        editor.nav.cancel();
    }
    if bake {
        nav::bake(editor);
    }
}
