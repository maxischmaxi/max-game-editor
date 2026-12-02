//! Dialog that shows what an import is going to do.

use bevy_egui::egui;

use crate::{
    import_plan::{Item, Kind, Plan, Step},
    state::Editor,
    theme::{self, icon},
};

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
                        ui.checkbox(&mut item.enabled, text).on_hover_text(path);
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
            ui.checkbox(&mut plan.sets[set].create_material, label);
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

pub(super) fn dialog(ctx: &egui::Context, editor: &mut Editor) {
    let Some(mut plan) = editor.import_plan.take() else {
        return;
    };
    let mut keep = true;
    let mut run = false;
    let area = ctx.content_rect();
    let response = egui::Modal::new("import".into()).show(ctx, |ui| {
        ui.set_width((area.width() - 80.0).clamp(320.0, 1100.0));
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
        egui::ScrollArea::both()
            .max_height((area.height() - 220.0).max(120.0))
            .auto_shrink([false, true])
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
    });
    if response.should_close() {
        keep = false;
    }
    if run {
        crate::import::run(editor, &plan);
    } else if keep {
        editor.import_plan = Some(plan);
    }
}
