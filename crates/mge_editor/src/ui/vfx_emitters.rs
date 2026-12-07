//! The emitters of the open effect.

use bevy_egui::egui::{self, Align2, Sense, Stroke, Vec2};

use super::tree;
use crate::state::Editor;
use crate::theme::{self, icon};
use crate::vfx_edit;

enum Wish {
    Add,
    Select(usize),
    /// Shows or hides an emitter on the stage.
    Show(usize),
    Rename(usize),
    Renamed(usize, String),
    Duplicate(usize),
    Delete(usize),
    /// Puts one in front of another, or behind all.
    Move(usize, usize),
}

/// An emitter that is dragged to another place.
struct Moved(usize);

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut renaming = editor.vfx.renaming.take();
    let Some(doc) = editor.effect_doc() else {
        ui.add_space(8.0);
        ui.vertical_centered(|ui| ui.weak("open an effect from the assets"));
        return;
    };
    let mut wishes = Vec::new();
    let selected = editor.vfx.emitter;
    let count = doc.def.emitters.len();

    ui.horizontal(|ui| {
        let text = match count {
            1 => "1 emitter".to_owned(),
            count => format!("{count} emitters"),
        };
        tree::status(ui, text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, icon::PLUS, "Add an emitter").clicked() {
                wishes.push(Wish::Add);
            }
        });
    });
    ui.add_space(4.0);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            for (index, emitter) in doc.def.emitters.iter().enumerate() {
                if let Some((old, text, fresh)) = &mut renaming
                    && *old == index
                {
                    match theme::rename_row(ui, 0, text, fresh) {
                        Some(true) => wishes.push(Wish::Renamed(index, text.clone())),
                        Some(false) => {}
                        None => continue,
                    }
                    renaming = None;
                    continue;
                }
                let hidden = editor.vfx.hidden.contains(&index);
                let name = if emitter.name.is_empty() {
                    "emitter"
                } else {
                    &emitter.name
                };
                let response = theme::list_row_detail(
                    ui,
                    index == selected,
                    0,
                    icon::SPARKLE,
                    name,
                    "",
                    hidden,
                );
                let rect = response.rect;

                // the eye sits at the right end and takes its own clicks
                let eye = egui::Rect::from_center_size(
                    rect.right_center() - Vec2::new(14.0, 0.0),
                    Vec2::splat(20.0),
                );
                let eye_id = ui.id().with(("eye", index));
                let eye_response = ui
                    .interact(eye, eye_id, Sense::click())
                    .on_hover_text("Show on the stage");
                let glyph = if hidden { icon::EYE_SLASH } else { icon::EYE };
                let color = if eye_response.hovered() {
                    theme::TEXT_STRONG
                } else {
                    theme::TEXT_WEAK
                };
                ui.painter().text(
                    eye.center(),
                    Align2::CENTER_CENTER,
                    glyph,
                    theme::icon_font(14.0),
                    color,
                );
                if eye_response.clicked() {
                    wishes.push(Wish::Show(index));
                } else if response.double_clicked() {
                    wishes.push(Wish::Rename(index));
                } else if response.clicked() {
                    wishes.push(Wish::Select(index));
                }

                let drag = response.interact(Sense::drag());
                drag.dnd_set_drag_payload(Moved(index));
                if let Some(moved) = drag.dnd_hover_payload::<Moved>()
                    && moved.0 != index
                {
                    let below = (ui.ctx().pointer_interact_pos())
                        .is_some_and(|pointer| pointer.y > rect.center().y);
                    let y = if below { rect.bottom() } else { rect.top() };
                    ui.painter()
                        .hline(rect.x_range(), y, Stroke::new(2.0, theme::ACCENT));
                    if drag.dnd_release_payload::<Moved>().is_some() {
                        wishes.push(Wish::Move(moved.0, index + usize::from(below)));
                    }
                }

                response.context_menu(|ui| {
                    if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Rename") {
                        wishes.push(Wish::Rename(index));
                        ui.close();
                    }
                    if theme::menu_item(ui, icon::COPY, "Duplicate") {
                        wishes.push(Wish::Duplicate(index));
                        ui.close();
                    }
                    if theme::menu_item_enabled(ui, count > 1, icon::TRASH, "Delete") {
                        wishes.push(Wish::Delete(index));
                        ui.close();
                    }
                });
            }
        });
    editor.vfx.renaming = renaming;

    for wish in wishes {
        match wish {
            Wish::Select(index) => editor.vfx.emitter = index,
            Wish::Show(index) => {
                if !editor.vfx.hidden.remove(&index) {
                    editor.vfx.hidden.insert(index);
                }
            }
            Wish::Rename(index) => {
                let name = (editor.effect_doc())
                    .and_then(|doc| doc.def.emitters.get(index))
                    .map(|emitter| emitter.name.clone());
                editor.vfx.emitter = index;
                editor.vfx.renaming = name.map(|name| (index, name, true));
            }
            Wish::Renamed(index, name) => {
                let name = name.trim().to_owned();
                if let Some(doc) = editor.effect_doc_mut()
                    && !name.is_empty()
                    && doc.def.emitters.get(index).is_some_and(|e| e.name != name)
                {
                    doc.checkpoint(false);
                    doc.def.emitters[index].name = name;
                    doc.touch();
                }
            }
            Wish::Add => {
                if let Some(doc) = editor.effect_doc_mut() {
                    editor.vfx.emitter = vfx_edit::add_emitter(doc);
                }
            }
            Wish::Duplicate(index) => {
                // what is shown goes by the place in the list, which shifts
                editor.vfx.hidden.clear();
                if let Some(doc) = editor.effect_doc_mut()
                    && let Some(copy) = vfx_edit::duplicate_emitter(doc, index)
                {
                    editor.vfx.emitter = copy;
                }
            }
            Wish::Delete(index) => {
                if let Some(doc) = editor.effect_doc_mut()
                    && vfx_edit::delete_emitter(doc, index)
                {
                    let last = doc.def.emitters.len() - 1;
                    editor.vfx.hidden.clear();
                    editor.vfx.emitter = editor.vfx.emitter.min(last);
                }
            }
            Wish::Move(from, to) => {
                if let Some(doc) = editor.effect_doc_mut()
                    && let Some(now) = vfx_edit::move_emitter(doc, from, to)
                {
                    editor.vfx.hidden.clear();
                    editor.vfx.emitter = now;
                }
            }
        }
    }
}
