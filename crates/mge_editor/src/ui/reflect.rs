//! Engine components shown through reflection: a row per field, its doc
//! comment as the hint and the attributes of `mge_format::inspect` for the
//! widget.

use bevy::math::{Vec2, Vec3};
use bevy::reflect::{
    NamedField, PartialReflect, ReflectMut, TypeInfo,
    enums::{DynamicEnum, DynamicVariant, VariantType},
    structs::Struct,
};
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    Rgba,
    inspect::{Choices, Label, Min, Slider, Speed, Unit},
};

use super::inspector::{color, fill, row_hint, vec2, vec3};
use crate::theme;

/// A row for every field of `value` but those named in `hide`.
pub(super) fn reflect_ui(ui: &mut egui::Ui, value: &mut dyn Struct, hide: &[&str]) {
    let Some(info) = value.get_represented_struct_info() else {
        return;
    };
    for index in 0..value.field_len() {
        let (Some(field), Some(target)) = (info.field_at(index), value.field_at_mut(index)) else {
            continue;
        };
        if hide.contains(&field.name()) {
            continue;
        }
        let label = field.get_attribute::<Label>().map_or_else(
            || field.name().replace('_', " "),
            |label| label.0.to_owned(),
        );
        let hint = tidy(field.docs());
        row_hint(ui, &label, &hint, |ui| field_ui(ui, field, target));
    }
}

/// Doc comments keep the space after `///` and break where the source did.
fn tidy(docs: Option<&str>) -> String {
    let lines = docs.unwrap_or_default().lines().map(str::trim);
    lines.collect::<Vec<_>>().join(" ").trim().to_owned()
}

fn field_ui(ui: &mut egui::Ui, field: &NamedField, target: &mut dyn PartialReflect) {
    let min = field.get_attribute::<Min>().map(|min| min.0);
    let speed = field.get_attribute::<Speed>().map(|speed| speed.0);
    if let Some(value) = target.try_downcast_mut::<f32>() {
        number(ui, field, value, min, speed);
    } else if let Some(value) = target.try_downcast_mut::<u32>() {
        match field.get_attribute::<Choices>() {
            Some(choices) => pick_number(ui, field.name(), value, choices.0),
            None => {
                fill(ui, DragValue::new(value));
            }
        }
    } else if let Some(value) = target.try_downcast_mut::<bool>() {
        theme::switch(ui, value);
    } else if let Some(value) = target.try_downcast_mut::<String>() {
        fill(ui, egui::TextEdit::singleline(value));
    } else if let Some(value) = target.try_downcast_mut::<Vec<String>>() {
        words(ui, value);
    } else if let Some(value) = target.try_downcast_mut::<Vec3>() {
        vec3(ui, value, f64::from(speed.unwrap_or(0.05)));
        if let Some(min) = min {
            *value = value.max(Vec3::splat(min));
        }
    } else if let Some(value) = target.try_downcast_mut::<Vec2>() {
        vec2(ui, value, f64::from(speed.unwrap_or(0.05)));
        if let Some(min) = min {
            *value = value.max(Vec2::splat(min));
        }
    } else if let Some(value) = target.try_downcast_mut::<Rgba>() {
        color(ui, value);
    } else if !unit_enum(ui, field.name(), target) {
        ui.weak("can not be shown");
    }
}

fn number(
    ui: &mut egui::Ui,
    field: &NamedField,
    value: &mut f32,
    min: Option<f32>,
    speed: Option<f32>,
) {
    let unit = field.get_attribute::<Unit>();
    if let Some(Slider(low, high)) = field.get_attribute::<Slider>().copied() {
        let mut slider = theme::Slider::new(value, low..=high).fixed_decimals(2);
        if let Some(unit) = unit {
            slider = slider.suffix(unit.suffix);
        }
        fill(ui, slider);
        return;
    }
    let scale = unit.map_or(1.0, |unit| unit.scale);
    let mut shown = *value * scale;
    let mut drag = DragValue::new(&mut shown)
        .speed(speed.unwrap_or(0.05))
        .range(min.map_or(f32::MIN, |min| min * scale)..=f32::MAX);
    if let Some(unit) = unit {
        drag = drag.suffix(unit.suffix);
    }
    if fill(ui, drag).changed() {
        *value = shown / scale;
    }
}

fn pick_number(ui: &mut egui::Ui, salt: &str, value: &mut u32, choices: &[u32]) {
    // a value from an older file shows as the choice it is used as
    let now = choices
        .iter()
        .copied()
        .find(|choice| choice >= value)
        .or(choices.last().copied());
    let now = now.unwrap_or(*value);
    egui::ComboBox::from_id_salt(salt)
        .selected_text(now.to_string())
        .show_ui(ui, |ui| {
            for &choice in choices {
                if ui
                    .selectable_label(choice == now, choice.to_string())
                    .clicked()
                {
                    *value = choice;
                }
            }
        });
}

/// Words with commas between them.
fn words(ui: &mut egui::Ui, words: &mut Vec<String>) {
    let mut text = words.join(", ");
    if fill(ui, egui::TextEdit::singleline(&mut text)).changed() {
        // the comma that was just typed stays until something follows it
        let ends_open = text.trim_end().ends_with(',');
        *words = (text.split(','))
            .map(|word| word.trim().to_owned())
            .filter(|word| !word.is_empty())
            .collect();
        if ends_open {
            words.push(String::new());
        }
    }
}

/// A dropdown over the variants of an enum without data, false for other types.
fn unit_enum(ui: &mut egui::Ui, salt: &str, target: &mut dyn PartialReflect) -> bool {
    let Some(TypeInfo::Enum(info)) = target.get_represented_type_info() else {
        return false;
    };
    if !info
        .iter()
        .all(|variant| variant.variant_type() == VariantType::Unit)
    {
        return false;
    }
    let ReflectMut::Enum(current) = target.reflect_mut() else {
        return false;
    };
    let now = current.variant_name().to_owned();
    let mut chosen = None;
    egui::ComboBox::from_id_salt(salt)
        .selected_text(now.to_lowercase())
        .show_ui(ui, |ui| {
            for variant in info.iter() {
                let name = variant.name();
                let item = ui.selectable_label(name == now, name.to_lowercase());
                let item = match tidy(variant.docs()) {
                    hint if hint.is_empty() => item,
                    hint => item.on_hover_text(hint),
                };
                if item.clicked() {
                    chosen = Some(name);
                }
            }
        });
    if let Some(name) = chosen {
        let _ = current.try_apply(&DynamicEnum::new(name, DynamicVariant::Unit));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::reflect::Typed;
    use mge_format::{DepthOfFieldDef, PerceptionDef, ReflectionProbeDef};

    fn field<T: Typed>(name: &str) -> &'static NamedField {
        let TypeInfo::Struct(info) = T::type_info() else {
            panic!("not a struct");
        };
        info.field(name).unwrap()
    }

    #[test]
    fn fields_carry_their_docs_and_widgets() {
        let sensor = field::<DepthOfFieldDef>("sensor_height");
        assert_eq!(sensor.get_attribute::<Unit>().unwrap().suffix, " mm");
        assert!(
            !tidy(sensor.docs()).is_empty(),
            "docs need reflect_documentation"
        );
        let angle = field::<PerceptionDef>("angle");
        assert_eq!(angle.get_attribute::<Slider>(), Some(&Slider(0.0, 360.0)));
        let side = field::<ReflectionProbeDef>("resolution");
        assert_eq!(
            side.get_attribute::<Choices>().unwrap().0,
            &[16, 32, 64, 128]
        );
    }

    #[test]
    fn unit_enums_change_through_reflection() {
        let mut dof = DepthOfFieldDef::default();
        let target = dof.field_mut("mode").unwrap();
        let ReflectMut::Enum(mode) = target.reflect_mut() else {
            panic!("mode is an enum");
        };
        mode.try_apply(&DynamicEnum::new("Bokeh", DynamicVariant::Unit))
            .unwrap();
        assert_eq!(dof.mode, mge_format::DofMode::Bokeh);
    }
}
