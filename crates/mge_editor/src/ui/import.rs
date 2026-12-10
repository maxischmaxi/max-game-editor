//! Window that shows what an import is going to do.

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};

use crate::{
    import_plan::{Item, Kind, Plan, Step},
    state::Editor,
    theme::{self, icon},
};

use super::windows::{self, Canvas};

fn kind_label(item: &Item) -> &'static str {
    match (item.role, item.kind) {
        (Some(role), _) => role.label(),
        (None, Kind::Texture) => "Texture",
        (None, Kind::Model) => "Model",
        (None, Kind::Shader) => "Shader",
        (None, Kind::Other) => "Other",
    }
}

fn file_icon(item: &Item) -> &'static str {
    match item.kind {
        Kind::Texture => icon::FILE_IMAGE,
        Kind::Model => icon::CUBE,
        Kind::Shader => icon::FILE_CODE,
        Kind::Other => icon::FILE,
    }
}

/// One table of files: what, as what, where to, why.
fn table(ui: &mut egui::Ui, salt: (&str, usize), plan: &mut Plan, set: Option<usize>) {
    egui::Grid::new(salt)
        .num_columns(4)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for (index, item) in plan.items.iter_mut().enumerate() {
                if item.set != set {
                    continue;
                }
                let name = item
                    .source
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ui.push_id(index, |ui| {
                    // files of a model cannot be picked on their own
                    ui.add_enabled_ui(item.step != Step::WithModel, |ui| {
                        let color = if item.enabled {
                            theme::TEXT
                        } else {
                            theme::TEXT_WEAK
                        };
                        let text = theme::with_icon(file_icon(item), &name, color);
                        let path = item.source.display().to_string();
                        theme::labeled_switch(ui, &mut item.enabled, text).on_hover_text(path);
                    });
                });
                ui.label(egui::RichText::new(kind_label(item)).color(theme::TEXT_WEAK));
                if item.step == Step::WithModel {
                    ui.weak("next to its model");
                } else if item.enabled {
                    ui.label(&item.target);
                } else {
                    ui.weak("not imported");
                }
                ui.weak(&item.reason);
                ui.end_row();
                if let Some((look, options)) = item.motion.as_mut().filter(|_| item.enabled) {
                    ui.push_id((index, "motion"), |ui| motion(ui, *look, options));
                    ui.end_row();
                }
            }
        });
}

/// What a motion capture file leaves open: its unit, where it starts and how dense it is.
fn motion(ui: &mut egui::Ui, look: crate::bvh::Look, options: &mut crate::bvh::Options) {
    use crate::bvh::{UNIT_NAMES, UNITS};
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        let named = |unit: f32| {
            let at = UNITS.iter().position(|known| *known == unit);
            at.map_or("?", |at| UNIT_NAMES[at])
        };
        let picked = match options.unit {
            Some(unit) => named(unit).to_owned(),
            None => format!("{} (guessed)", named(look.unit)),
        };
        egui::ComboBox::from_id_salt("unit")
            .selected_text(picked)
            .show_ui(ui, |ui| {
                let guess = format!("{} (guessed)", named(look.unit));
                ui.selectable_value(&mut options.unit, None, guess);
                for (unit, name) in UNITS.into_iter().zip(UNIT_NAMES) {
                    ui.selectable_value(&mut options.unit, Some(unit), name);
                }
            })
            .response
            .on_hover_text("Unit the file is in, it does not name one");
        theme::labeled_switch(ui, &mut options.at_origin, "start at the origin")
            .on_hover_text("Moves the take so its root starts above the origin");
        let mut rate = options.frame_rate.unwrap_or(look.frame_rate);
        let drag = egui::DragValue::new(&mut rate)
            .range(1.0..=look.frame_rate.max(1.0))
            .speed(1.0)
            .suffix(" fps");
        let changed = ui
            .add(drag)
            .on_hover_text(format!("The file has {} frames a second", look.frame_rate))
            .changed();
        if changed {
            options.frame_rate = (rate < look.frame_rate).then_some(rate.round());
        }
    });
}

/// Everything between the title and the buttons.
pub(super) fn body(ui: &mut egui::Ui, plan: &mut Plan) {
    for set in 0..plan.sets.len() {
        ui.push_id(("set", set), |ui| {
            ui.horizontal(|ui| {
                let title = format!("{}  ·  texture set", plan.sets[set].name);
                ui.label(theme::with_icon(icon::STACK, &title, theme::TEXT_STRONG));
            });
            let label = format!(
                "Create material \"{}\" from these textures",
                plan.sets[set].material
            );
            theme::labeled_switch(ui, &mut plan.sets[set].create_material, label);
            ui.add_space(2.0);
            table(ui, ("set files", set), plan, Some(set));
        });
        ui.add_space(12.0);
    }
    if plan.items.iter().any(|item| item.set.is_none()) {
        if !plan.sets.is_empty() {
            theme::section(ui, "Other files");
            ui.add_space(2.0);
        }
        table(ui, ("other files", 0), plan, None);
    }
}

/// Window that asks before an import runs.
pub(super) fn window(
    mut canvases: Query<(&mut Canvas, &mut EguiContext)>,
    mut editor: ResMut<Editor>,
) {
    let editor = &mut *editor;
    let Some(mut plan) = editor.import_plan.take() else {
        return;
    };
    let mut keep = true;
    let mut run = false;
    windows::show(windows::Kind::Import, &mut canvases, 16, |ui| {
        ui.label(theme::strong("Import"));
        ui.weak(format!(
            "{} of {} files are imported into {}. Untick what you do not want.",
            plan.enabled(),
            plan.items.len(),
            editor.project.root.display()
        ));
        if plan.truncated {
            ui.colored_label(
                theme::WARN,
                "The folder holds more files than one import looks at.",
            );
        }
        ui.add_space(10.0);
        // the buttons keep their place at the bottom
        let footer = theme::CONTROL + 14.0;
        egui::ScrollArea::both()
            .max_height((ui.available_height() - footer).max(40.0))
            .auto_shrink(false)
            .show(ui, |ui| body(ui, &mut plan));
        ui.add_space(14.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let count = plan.enabled();
            let label = format!("Import {count} Files");
            ui.add_enabled_ui(count > 0, |ui| {
                if theme::primary_button(ui, icon::DOWNLOAD_SIMPLE, &label).clicked() {
                    run = true;
                }
            });
            if ui.button("Cancel").clicked() {
                keep = false;
            }
        });
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            keep = false;
        }
    });
    if run {
        crate::import::run(editor, &plan);
    } else if keep {
        editor.import_plan = Some(plan);
    }
}
