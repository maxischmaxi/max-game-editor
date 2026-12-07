//! The message log and the questions of the editor, each in a window of its own.

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};

use crate::{
    state::{Doomed, Editor},
    theme,
};

use super::windows::{self, Canvas, Kind, Pass};

pub fn plugin(app: &mut App) {
    app.add_systems(Pass(Kind::Messages), messages)
        .add_systems(Pass(Kind::Confirm), confirm)
        .add_systems(Pass(Kind::Leave), leave);
}

/// A question with its answers along the bottom, from right to left.
fn question(ui: &mut egui::Ui, title: &str, detail: &str, answers: impl FnOnce(&mut egui::Ui)) {
    ui.label(theme::strong(title));
    ui.add_space(2.0);
    ui.weak(detail);
    let rest = ui.available_height() - theme::CONTROL;
    ui.add_space(rest.max(0.0));
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), answers);
}

fn escaped(ui: &egui::Ui) -> bool {
    ui.input(|input| input.key_pressed(egui::Key::Escape))
}

/// Log of everything the status bar showed, with text that can be selected and copied.
fn messages(mut canvases: Query<(&mut Canvas, &mut EguiContext)>, mut editor: ResMut<Editor>) {
    let editor = &mut *editor;
    windows::show(Kind::Messages, &mut canvases, 10, |ui| {
        ui.horizontal(|ui| {
            let all = editor
                .messages
                .iter()
                .map(|message| message.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let enabled = !editor.messages.is_empty();
            let copy =
                egui::Button::new(theme::with_icon(theme::icon::COPY, "Copy All", theme::TEXT));
            if ui.add_enabled(enabled, copy).clicked() {
                ui.ctx().copy_text(all);
            }
            let clear =
                egui::Button::new(theme::with_icon(theme::icon::TRASH, "Clear", theme::TEXT));
            if ui.add_enabled(enabled, clear).clicked() {
                editor.messages.clear();
            }
        });
        ui.separator();
        if editor.messages.is_empty() {
            ui.weak("No messages");
        }
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for (index, message) in editor.messages.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal_top(|ui| {
                            if theme::icon_button(ui, theme::icon::COPY, "Copy").clicked() {
                                ui.ctx().copy_text(message.text.clone());
                            }
                            let color = if message.error {
                                theme::DANGER
                            } else {
                                theme::TEXT
                            };
                            let text = egui::RichText::new(&message.text).color(color);
                            ui.add(egui::Label::new(text).wrap().selectable(true));
                        });
                    });
                }
            });
        if escaped(ui) {
            editor.show_messages = false;
        }
    });
}

/// Asks before something is deleted from disk.
fn confirm(mut canvases: Query<(&mut Canvas, &mut EguiContext)>, mut editor: ResMut<Editor>) {
    let editor = &mut *editor;
    let Some(doomed) = editor.confirm.clone() else {
        return;
    };
    let Some(name) = editor.doomed_name(&doomed) else {
        return;
    };
    let detail = match doomed {
        Doomed::Material(_) => "Meshes and sprites using it fall back to the default material.",
        Doomed::Prefab(_) => "Its file is removed from the project.",
        Doomed::Table(_) => "Its file is removed, games that read it find nothing.",
        Doomed::Interface(_) => "Its file is removed, games that show it show nothing.",
        Doomed::Effect(_) => "Its file is removed, emitters that play it show nothing.",
        Doomed::Sheet(_) => "Its file is removed, sprites that use it show nothing.",
        Doomed::Text(_) => "Its file is removed, what shows its keys shows them in brackets.",
        Doomed::Cue(_) => "Its file is removed, whatever plays it stays silent.",
        Doomed::File(_) => "The file is removed from the project folder.",
        Doomed::Paths(_) => "Their files are removed from the project folder.",
    };
    windows::show(Kind::Confirm, &mut canvases, 16, |ui| {
        let title = format!("Delete {name}?");
        let detail = format!("{detail} This cannot be undone.");
        question(ui, &title, &detail, |ui| {
            if theme::danger_button(ui, theme::icon::TRASH, "Delete").clicked() {
                editor.confirm = None;
                editor.delete_doomed(doomed.clone());
            }
            if ui.button("Cancel").clicked() {
                editor.confirm = None;
            }
        });
        if escaped(ui) {
            editor.confirm = None;
        }
    });
}

/// Asks what to do with unsaved changes before the project is left.
fn leave(mut canvases: Query<(&mut Canvas, &mut EguiContext)>, mut editor: ResMut<Editor>) {
    let editor = &mut *editor;
    windows::show(Kind::Leave, &mut canvases, 16, |ui| {
        let detail = "The project has changes that are not saved yet.";
        question(ui, "Unsaved changes", detail, |ui| {
            if theme::primary_button(ui, theme::icon::FLOPPY_DISK, "Save").clicked() {
                editor.save_now();
                // a failed save keeps the project open
                if editor.project.is_dirty() {
                    editor.leave = None;
                }
            }
            if ui.button("Discard").clicked() {
                editor.leave_confirmed = true;
            }
            if ui.button("Cancel").clicked() {
                editor.leave = None;
            }
        });
        if escaped(ui) {
            editor.leave = None;
        }
    });
}
