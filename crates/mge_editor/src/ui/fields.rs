//! Widgets for the components a game registered, built from its schema.

use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AssetRef, ComponentSchema, EntityId, FieldKind, FieldSchema, GameComponentDef, PropertyValue,
};

use super::hierarchy::Moved;
use super::inspector::{Catalog, Wish, color, grid, readout, row_hint, vec2, vec3};
use crate::theme;

/// Entries a search popup shows at most.
const SHOWN: usize = 200;
const POPUP_WIDTH: f32 = 260.0;
const POPUP_HEIGHT: f32 = 240.0;

/// The component as it is added: every field at the default of the game.
pub(super) fn new_game(schema: &ComponentSchema) -> GameComponentDef {
    GameComponentDef {
        name: schema.name.clone(),
        fields: schema
            .fields
            .iter()
            .map(|field| (field.name.clone(), field.default.clone()))
            .collect(),
    }
}

pub(super) fn game_ui(ui: &mut egui::Ui, game: &mut GameComponentDef, catalog: &Catalog) {
    let Some(schema) = catalog.schema.and_then(|s| s.component(&game.name)) else {
        ui.label(
            egui::RichText::new("Not registered by the game. Refresh the components?")
                .color(theme::WARN),
        );
        grid(ui, "stored", |ui| {
            for (name, value) in &game.fields {
                row_hint(ui, name, "", |ui| readout(ui, summary(value)));
            }
        });
        return;
    };
    if !schema.doc.is_empty() {
        ui.label(egui::RichText::new(&schema.doc).color(theme::TEXT_WEAK));
    }
    if !schema.hidden.is_empty() {
        let text = format!("Not editable here: {}", schema.hidden.join(", "));
        ui.label(egui::RichText::new(text).small().color(theme::WARN))
            .on_hover_text("These fields are of a type the editor cannot show, they keep the default of the component.");
    }
    grid(ui, "game", |ui| {
        for field in &schema.fields {
            // what is stored wins while it still is of the field's kind
            let stored = game.fields.get(&field.name);
            let mut value = stored
                .filter(|value| field.kind.fits(value))
                .cloned()
                .unwrap_or_else(|| field.default.clone());
            let before = value.clone();
            field_ui(ui, field, &field.name, &mut value, catalog, None);
            // only a change is written, looking at an entity must not edit it
            if value != before {
                game.fields.insert(field.name.clone(), value);
            }
        }
    });

    let unknown: Vec<String> = game
        .fields
        .keys()
        .filter(|name| !schema.fields.iter().any(|field| &field.name == *name))
        .cloned()
        .collect();
    if unknown.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new("Unknown fields")
            .small()
            .color(theme::WARN),
    )
    .on_hover_text("The game no longer has these fields.");
    for name in unknown {
        ui.push_id(("unknown", &name), |ui| {
            ui.horizontal(|ui| {
                if theme::icon_button(ui, theme::icon::TRASH, "Remove").clicked() {
                    game.fields.remove(&name);
                    return;
                }
                let text = game.fields.get(&name).map(summary).unwrap_or_default();
                ui.vertical(|ui| row_hint(ui, &name, "", |ui| readout(ui, text)));
            });
        });
    }
}

/// One field with its label. `trailing` draws buttons that belong to the
/// field, like the one removing it from a list.
fn field_ui(
    ui: &mut egui::Ui,
    field: &FieldSchema,
    label: &str,
    value: &mut PropertyValue,
    catalog: &Catalog,
    trailing: Option<&mut dyn FnMut(&mut egui::Ui)>,
) {
    match (&field.kind, &mut *value) {
        (FieldKind::List(kind), PropertyValue::List(items)) => {
            let item = FieldSchema {
                name: String::new(),
                doc: String::new(),
                kind: (**kind).clone(),
                default: kind.default_value(),
                min: field.min,
                max: field.max,
            };
            let title = format!("{} ({})", theme::title(label), items.len());
            let mut add = false;
            let mut remove = None;
            let header = theme::fold(
                ui,
                label,
                &title,
                |ui| {
                    if let Some(trailing) = trailing {
                        trailing(ui);
                    }
                    add = theme::icon_button(ui, theme::icon::PLUS, "Add item").clicked();
                },
                |ui| {
                    ui.indent("items", |ui| {
                        for (index, value) in items.iter_mut().enumerate() {
                            ui.push_id(index, |ui| {
                                let mut trash = |ui: &mut egui::Ui| {
                                    if theme::icon_button(ui, theme::icon::TRASH, "Remove item")
                                        .clicked()
                                    {
                                        remove = Some(index);
                                    }
                                };
                                let label = index.to_string();
                                field_ui(ui, &item, &label, value, catalog, Some(&mut trash));
                            });
                        }
                    });
                },
            );
            if !field.doc.is_empty() {
                header.on_hover_text(&field.doc);
            }
            if let Some(index) = remove {
                items.remove(index);
            }
            if add {
                items.push(item.default.clone());
            }
        }
        (FieldKind::Struct(fields), PropertyValue::Struct(values)) => {
            let header = theme::fold(
                ui,
                label,
                &theme::title(label),
                |ui| {
                    if let Some(trailing) = trailing {
                        trailing(ui);
                    }
                },
                |ui| {
                    ui.indent("fields", |ui| {
                        for field in fields {
                            let stored = values.get(&field.name);
                            let mut value = stored
                                .filter(|value| field.kind.fits(value))
                                .cloned()
                                .unwrap_or_else(|| field.default.clone());
                            let before = value.clone();
                            field_ui(ui, field, &field.name, &mut value, catalog, None);
                            if value != before {
                                values.insert(field.name.clone(), value);
                            }
                        }
                    });
                },
            );
            if !field.doc.is_empty() {
                header.on_hover_text(&field.doc);
            }
        }
        _ => match trailing {
            Some(trailing) => {
                ui.horizontal(|ui| {
                    trailing(ui);
                    ui.vertical(|ui| {
                        row_hint(ui, label, &field.doc, |ui| {
                            scalar(ui, field, value, catalog)
                        });
                    });
                });
            }
            None => row_hint(ui, label, &field.doc, |ui| {
                scalar(ui, field, value, catalog)
            }),
        },
    }
}

/// The widget of a value that takes one row.
fn scalar(ui: &mut egui::Ui, field: &FieldSchema, value: &mut PropertyValue, catalog: &Catalog) {
    let range = field.min.unwrap_or(f64::NEG_INFINITY)..=field.max.unwrap_or(f64::INFINITY);
    match (&field.kind, value) {
        (_, PropertyValue::Bool(value)) => {
            theme::switch(ui, value);
        }
        (_, PropertyValue::Int(value)) => {
            let low = field.min.map_or(i64::MIN, |min| min.ceil() as i64);
            let high = field.max.map_or(i64::MAX, |max| max.floor() as i64);
            let drag = DragValue::new(value).range(low..=high.max(low));
            ui.add_sized(ui.available_size(), drag);
        }
        (_, PropertyValue::Float(value)) => {
            if field.min.is_some() && field.max.is_some() {
                ui.add(theme::Slider::new(value, range));
            } else {
                let drag = DragValue::new(value).speed(0.05).range(range);
                ui.add_sized(ui.available_size(), drag);
            }
        }
        (_, PropertyValue::String(value)) => {
            let width = ui.available_width();
            theme::text_field(ui, value, "", width);
        }
        (_, PropertyValue::Big(value)) => {
            let width = ui.available_width();
            super::numbers::big_field(ui, &field.name, value, width);
        }
        (_, PropertyValue::Growth(value)) => {
            ui.vertical(|ui| super::numbers::growth_ui(ui, value));
        }
        (_, PropertyValue::Modifier(value)) => {
            ui.vertical(|ui| super::numbers::modifier_ui(ui, value));
        }
        (_, PropertyValue::Vec2(value)) => vec2(ui, value, 0.05),
        (_, PropertyValue::Vec3(value)) => vec3(ui, value, 0.05),
        (_, PropertyValue::Color(value)) => color(ui, value),
        (_, PropertyValue::Asset(value)) => file_field(ui, value, catalog),
        (_, PropertyValue::Entity(value)) => entity_field(ui, value, catalog),
        (FieldKind::Enum(names), PropertyValue::Enum(value)) => {
            egui::ComboBox::from_id_salt("variant")
                .selected_text(value.as_str())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for name in names {
                        if ui.selectable_label(name == value, name).clicked() {
                            *value = name.clone();
                        }
                    }
                });
        }
        (_, value) => readout(ui, summary(value)),
    }
}

/// A button that opens a list to search. `entries` are asked for while the
/// list is open, with the lowercase text typed so far. Returns the entry that
/// was clicked.
pub(super) fn search_popup<T>(
    button: &egui::Response,
    none: &str,
    entries: impl FnOnce(&str) -> Vec<(T, String)>,
) -> Option<Option<T>> {
    let id = button.id.with("search");
    let mut picked = None;
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(POPUP_WIDTH);
            let mut text = ui
                .data_mut(|data| data.get_temp::<String>(id))
                .unwrap_or_default();
            theme::text_field(ui, &mut text, "Search", POPUP_WIDTH).request_focus();
            let entries = entries(&text.to_lowercase());
            ui.data_mut(|data| data.insert_temp(id, text));
            egui::ScrollArea::vertical()
                .max_height(POPUP_HEIGHT)
                .show(ui, |ui| {
                    ui.set_width(POPUP_WIDTH);
                    let weak = egui::RichText::new(none).color(theme::TEXT_WEAK);
                    if ui.selectable_label(false, weak).clicked() {
                        picked = Some(None);
                    }
                    let more = entries.len().saturating_sub(SHOWN);
                    for (entry, label) in entries.into_iter().take(SHOWN) {
                        let label = egui::Button::selectable(false, label).truncate();
                        if ui.add(label).clicked() {
                            picked = Some(Some(entry));
                        }
                    }
                    if more > 0 {
                        ui.weak(format!("{more} more, search to narrow them down"));
                    }
                });
            if picked.is_some() {
                ui.close();
            }
        });
    picked
}

/// A file of the project, any kind.
fn file_field(ui: &mut egui::Ui, value: &mut AssetRef, catalog: &Catalog) {
    let text = if value.0.is_empty() {
        egui::RichText::new("none").color(theme::TEXT_WEAK)
    } else {
        egui::RichText::new(&value.0)
    };
    let size = ui.available_size();
    let button = ui.add_sized(size, egui::Button::new(text).truncate());
    let button = if value.0.is_empty() {
        button
    } else {
        button.on_hover_text(&value.0)
    };
    let picked = search_popup(&button, "none", |search| {
        let files = catalog.files.iter();
        let found = files.filter(|file| file.to_lowercase().contains(search));
        found.map(|file| (file.clone(), file.clone())).collect()
    });
    if let Some(picked) = picked {
        value.0 = picked.unwrap_or_default();
    }
}

/// Another entity of the same map: pick it from a list, drop it from the
/// hierarchy, or jump to it.
pub(super) fn entity_field(ui: &mut egui::Ui, value: &mut Option<EntityId>, catalog: &Catalog) {
    entity_field_among(ui, value, &catalog.entities, catalog);
}

/// An entity field that only takes some of the entities.
pub(super) fn entity_field_among(
    ui: &mut egui::Ui,
    value: &mut Option<EntityId>,
    among: &[(EntityId, &str)],
    catalog: &Catalog,
) {
    let name = |id: EntityId| {
        let found = among.iter().find(|(other, _)| *other == id);
        found.map(|(_, name)| *name)
    };
    let text = match *value {
        None => egui::RichText::new("none").color(theme::TEXT_WEAK),
        Some(id) => match name(id) {
            Some(name) => egui::RichText::new(name),
            None => egui::RichText::new(format!("missing ({})", id.0)).color(theme::WARN),
        },
    };
    ui.horizontal(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let width = (ui.available_width() - theme::CONTROL - gap).max(24.0);
        let size = egui::vec2(width, ui.spacing().interact_size.y);
        let button = ui.add_sized(size, egui::Button::new(text).truncate());
        // an entity dragged out of the hierarchy
        if let Some(moved) = button.dnd_release_payload::<Moved>()
            && let Some(id) = moved.0.first()
            && name(*id).is_some()
        {
            *value = Some(*id);
        }
        let picked = search_popup(&button, "none", |search| {
            let entities = among.iter();
            let found = entities.filter(|(_, name)| name.to_lowercase().contains(search));
            found.map(|(id, name)| (*id, (*name).to_owned())).collect()
        });
        if let Some(picked) = picked {
            *value = picked;
        }
        let there = value.is_some_and(|id| name(id).is_some());
        ui.add_enabled_ui(there, |ui| {
            if theme::icon_button(ui, theme::icon::CROSSHAIR, "Select this entity").clicked()
                && let Some(id) = *value
            {
                catalog.wish.set(Some(Wish::Select(id)));
            }
        });
    });
}

/// A value in a few words, for rows that only show it.
pub(super) fn summary(value: &PropertyValue) -> String {
    match value {
        PropertyValue::Bool(value) => value.to_string(),
        PropertyValue::Int(value) => value.to_string(),
        PropertyValue::Float(value) => value.to_string(),
        PropertyValue::String(value) => value.clone(),
        PropertyValue::Vec2(value) => format!("{}, {}", value.x, value.y),
        PropertyValue::Vec3(value) => format!("{}, {}, {}", value.x, value.y, value.z),
        PropertyValue::Color(value) => format!("{:?}", value.0),
        PropertyValue::Asset(value) => value.0.clone(),
        PropertyValue::Entity(None) => "none".to_owned(),
        PropertyValue::Entity(Some(id)) => format!("entity {}", id.0),
        PropertyValue::Enum(value) => value.clone(),
        PropertyValue::List(items) => format!("{} items", items.len()),
        PropertyValue::Struct(fields) => format!("{} fields", fields.len()),
        PropertyValue::Big(value) => value.short(),
        PropertyValue::Growth(value) => super::numbers::growth_summary(value),
        PropertyValue::Modifier(value) => super::numbers::modifier_summary(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_a_game_component_fills_defaults() {
        let field = |name: &str, kind: FieldKind, default: PropertyValue| FieldSchema {
            name: name.to_owned(),
            doc: String::new(),
            kind,
            default,
            min: None,
            max: None,
        };
        let schema = ComponentSchema {
            name: "Generator".to_owned(),
            path: "game::Generator".to_owned(),
            doc: String::new(),
            hidden: Vec::new(),
            fields: vec![
                field("rate", FieldKind::Float, PropertyValue::Float(2.5)),
                field("target", FieldKind::Entity, PropertyValue::Entity(None)),
            ],
        };
        let game = new_game(&schema);
        assert_eq!(game.name, "Generator");
        assert_eq!(game.fields.len(), 2);
        assert_eq!(game.fields["rate"], PropertyValue::Float(2.5));
        assert_eq!(game.fields["target"], PropertyValue::Entity(None));
        for field in &schema.fields {
            assert!(field.kind.fits(&game.fields[&field.name]));
        }
    }
}
