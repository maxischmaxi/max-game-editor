//! The styles of the open interface.

use bevy_egui::egui::{self, Color32, Sense};
use mge_format::{Rgba, UiFill};

use super::tree;
use crate::state::Editor;
use crate::theme::{self, icon};
use crate::ui_edit;

enum Wish {
    Add,
    Select(String),
    Rename(String),
    Renamed(String, String),
    Delete(String),
}

fn color32(rgba: Rgba) -> Color32 {
    let [r, g, b, a] = rgba
        .0
        .map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut renaming = editor.ui_edit.renaming_style.take();
    let Some(doc) = editor.ui_doc() else {
        return;
    };
    let mut wishes = Vec::new();
    let selected = editor.ui_edit.style.clone();

    ui.horizontal(|ui| {
        let count = match doc.def.styles.len() {
            1 => "1 style".to_owned(),
            count => format!("{count} styles"),
        };
        tree::status(ui, count);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, icon::PLUS, "Add a style").clicked() {
                wishes.push(Wish::Add);
            }
        });
    });
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if doc.def.styles.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| ui.weak("looks shared by many nodes"));
            }
            for style in &doc.def.styles {
                if let Some((old, text, fresh)) = &mut renaming
                    && *old == style.name
                {
                    match theme::rename_row(ui, 0, text, fresh) {
                        Some(true) => wishes.push(Wish::Renamed(old.clone(), text.clone())),
                        Some(false) => {}
                        None => continue,
                    }
                    renaming = None;
                    continue;
                }
                let detail = match style.look.style.as_str() {
                    "" => String::new(),
                    base => format!("based on {base}"),
                };
                let active = selected.as_deref() == Some(style.name.as_str());
                let response = theme::list_row_detail(
                    ui,
                    active,
                    0,
                    icon::PAINT_BRUSH,
                    &style.name,
                    &detail,
                    false,
                );
                // what the style looks like, at the end of the row
                let look = doc.def.resolved(&style.look, None);
                let rect = egui::Rect::from_center_size(
                    response.rect.right_center() - egui::vec2(16.0, 0.0),
                    egui::Vec2::splat(16.0),
                );
                if ui.is_rect_visible(rect) {
                    let back = match look.background {
                        Some(UiFill::Color(rgba)) => color32(rgba),
                        Some(UiFill::Image { tint, .. }) => color32(tint),
                        None => theme::SURFACE,
                    };
                    let front = look.text.map_or(theme::TEXT, |text| color32(text.color));
                    let painter = ui.painter();
                    painter.rect_filled(rect, 3.0, back);
                    painter.rect_stroke(
                        rect,
                        3.0,
                        egui::Stroke::new(1.0, theme::BORDER),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "a",
                        egui::FontId::proportional(11.0),
                        front,
                    );
                }
                if response.clicked() {
                    wishes.push(Wish::Select(style.name.clone()));
                }
                if response.double_clicked() {
                    wishes.push(Wish::Rename(style.name.clone()));
                }
                response.context_menu(|ui| {
                    if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Rename") {
                        wishes.push(Wish::Rename(style.name.clone()));
                    }
                    let users = ui_edit::style_users(&doc.def, &style.name);
                    let label = match users {
                        0 => "Delete".to_owned(),
                        1 => "Delete, 1 use loses its style".to_owned(),
                        users => format!("Delete, {users} uses lose their style"),
                    };
                    if theme::menu_item(ui, icon::TRASH, &label) {
                        wishes.push(Wish::Delete(style.name.clone()));
                    }
                });
            }
            let rest = ui.available_rect_before_wrap();
            if ui.allocate_rect(rest, Sense::click()).clicked() {
                wishes.push(Wish::Select(String::new()));
            }
        });

    editor.ui_edit.renaming_style = renaming;
    for wish in wishes {
        match wish {
            Wish::Select(name) => {
                editor
                    .ui_edit
                    .select_style((!name.is_empty()).then_some(name));
            }
            Wish::Rename(name) => {
                editor.ui_edit.renaming_style = Some((name.clone(), name, true));
            }
            Wish::Add => {
                let Some(doc) = editor.ui_doc_mut() else {
                    continue;
                };
                let name = ui_edit::add_style(doc);
                editor.ui_edit.select_style(Some(name.clone()));
                editor.ui_edit.renaming_style = Some((name.clone(), name, true));
            }
            Wish::Renamed(old, new) => {
                let Some(doc) = editor.ui_doc_mut() else {
                    continue;
                };
                if ui_edit::rename_style(doc, &old, &new)
                    && editor.ui_edit.style.as_deref() == Some(old.as_str())
                {
                    editor.ui_edit.style = Some(new.trim().to_owned());
                }
            }
            Wish::Delete(name) => {
                let Some(doc) = editor.ui_doc_mut() else {
                    continue;
                };
                ui_edit::delete_style(doc, &name);
                if editor.ui_edit.style.as_deref() == Some(name.as_str()) {
                    editor.ui_edit.style = None;
                }
            }
        }
    }
}
