//! The undo panel: every step of the open map or prefab and of the project,
//! a click goes back or forward to it.

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};

use super::windows::{self, Canvas, Kind, Pass};
use crate::{history::Step, state::Editor, theme};

pub fn plugin(app: &mut App) {
    app.add_systems(Pass(Kind::History), show);
}

fn show(mut canvases: Query<(&mut Canvas, &mut EguiContext)>, mut editor: ResMut<Editor>) {
    let (done, undone) = editor.timeline();
    // the stamp of the step to make the newest, `Some(None)` is before all of them
    let mut wanted: Option<Option<u64>> = None;
    windows::show(Kind::History, &mut canvases, 12, |ui| {
        ui.label(
            egui::RichText::new(
                "Steps of the open document and of the project, newest at the bottom.",
            )
            .weak(),
        );
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                let start = ui.selectable_label(done.is_empty(), "Opened");
                if start.clicked() {
                    wanted = Some(None);
                }
                for (index, step) in done.iter().enumerate() {
                    let newest = index + 1 == done.len();
                    if row(ui, step, newest, false).clicked() {
                        wanted = Some(Some(step.stamp));
                    }
                }
                for step in &undone {
                    if row(ui, step, false, true).clicked() {
                        wanted = Some(Some(step.stamp));
                    }
                }
            });
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            editor.show_history = false;
        }
    });
    if let Some(stamp) = wanted {
        editor.step_to(stamp);
    }
}

/// A step; those taken back are greyed out.
fn row(ui: &mut egui::Ui, step: &Step, newest: bool, undone: bool) -> egui::Response {
    let mut text = egui::RichText::new(&step.label);
    if undone {
        text = text.color(theme::TEXT_WEAK).italics();
    }
    let response = ui.selectable_label(newest, text);
    if step.project {
        response.on_hover_text("A step of the project, not only of this document")
    } else {
        response
    }
}
