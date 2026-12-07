//! The sample values the canvas shows the open interface with.

use bevy_egui::egui;
use mge_format::num::Big;
use mge_format::{PropertyValue, UiBinding, UiUsage};

use super::inspector::{grid, row};
use super::numbers;
use crate::state::Editor;
use crate::theme::{self, icon};
use crate::ui_edit;

/// Most items a sample list holds.
const ITEMS: usize = 200;

const KINDS: [&str; 4] = ["flag", "number", "text", "big"];

fn kind_of(value: &PropertyValue) -> usize {
    match value {
        PropertyValue::Bool(_) => 0,
        PropertyValue::Big(_) => 3,
        PropertyValue::String(_) => 2,
        _ => 1,
    }
}

/// A sample with a small choice of what kind of value it is.
fn value(ui: &mut egui::Ui, value: &mut PropertyValue) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let kind = kind_of(value);
    let mut wanted = kind;
    egui::ComboBox::from_id_salt("kind")
        .width(58.0)
        .selected_text(KINDS[kind])
        .show_ui(ui, |ui| {
            for (index, label) in KINDS.iter().enumerate() {
                ui.selectable_value(&mut wanted, index, *label);
            }
        });
    if wanted != kind {
        *value = match wanted {
            0 => PropertyValue::Bool(true),
            1 => PropertyValue::Float(1.0),
            2 => PropertyValue::String(String::new()),
            _ => PropertyValue::Big(Big::from_f64(1.0)),
        };
    }
    let width = ui.available_width();
    match value {
        PropertyValue::Bool(on) => {
            theme::switch(ui, on);
        }
        PropertyValue::Float(number) => {
            let field = egui::DragValue::new(number).speed(0.01);
            ui.add_sized([width, theme::CONTROL - 4.0], field);
        }
        PropertyValue::Int(number) => {
            ui.add_sized([width, theme::CONTROL - 4.0], egui::DragValue::new(number));
        }
        PropertyValue::String(text) => {
            theme::text_field(ui, text, "", width - 16.0);
        }
        PropertyValue::Big(number) => {
            numbers::big_field(ui, "big", number, width - 16.0);
        }
        _ => {
            ui.weak("not a sample");
        }
    }
}

fn list(ui: &mut egui::Ui, name: &str, fields: &[UiBinding], items: &mut Vec<PropertyValue>) {
    let mut count = items.len();
    theme::fold(
        ui,
        ("ui sample list", name),
        &format!("{name} ({count})"),
        |ui| {
            ui.add(egui::DragValue::new(&mut count).range(0..=ITEMS).speed(0.1))
                .on_hover_text("how many items the list is shown with");
        },
        |ui| {
            for (index, item) in items.iter_mut().enumerate() {
                let PropertyValue::Struct(values) = item else {
                    continue;
                };
                ui.push_id(index, |ui| {
                    grid(ui, "item", |ui| {
                        for (field, sample) in values.iter_mut() {
                            row(ui, field, |ui| value(ui, sample));
                        }
                    });
                });
                ui.add_space(4.0);
            }
        },
    );
    while items.len() < count {
        items.push(ui_edit::sample_item(items.len(), fields));
    }
    items.truncate(count);
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.ui_doc() else {
        return;
    };
    // what an input action is bound to comes from the game
    let mut shown = ui_edit::preview_values(&doc.def);
    shown.retain(|(binding, _)| !binding.name.starts_with('@'));
    let mut stored = doc.def.preview.values.clone();
    let stale: Vec<String> = (stored.keys())
        .filter(|name| !shown.iter().any(|(binding, _)| binding.name == **name))
        .cloned()
        .collect();

    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if shown.is_empty() && stale.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| ui.weak("nothing here reads a value yet"));
            }
            let single = |(binding, _): &&(UiBinding, PropertyValue)| {
                !matches!(binding.usage, UiUsage::List { .. })
            };
            if shown.iter().any(|entry| single(&entry)) {
                theme::section(ui, "Values");
                grid(ui, "values", |ui| {
                    for (binding, sample) in shown.iter().filter(single) {
                        let mut edited = sample.clone();
                        row(ui, &binding.name, |ui| value(ui, &mut edited));
                        if edited != *sample {
                            stored.insert(binding.name.clone(), edited);
                        }
                    }
                });
            }
            for (binding, sample) in &shown {
                let (UiUsage::List { fields }, PropertyValue::List(items)) =
                    (&binding.usage, sample)
                else {
                    continue;
                };
                let mut edited = items.clone();
                list(ui, &binding.name, fields, &mut edited);
                if edited != *items {
                    stored.insert(binding.name.clone(), PropertyValue::List(edited));
                }
            }
            if !stale.is_empty() {
                theme::section(ui, "No longer read");
                for name in &stale {
                    ui.horizontal(|ui| {
                        if theme::icon_button(ui, icon::TRASH, "Forget this sample").clicked() {
                            stored.remove(name);
                        }
                        ui.weak(name);
                    });
                }
            }
            ui.add_space(8.0);
        });

    if let Some(doc) = editor.ui_doc_mut()
        && stored != doc.def.preview.values
    {
        doc.checkpoint(true);
        doc.def.preview.values = stored;
        doc.touch();
    }
}
