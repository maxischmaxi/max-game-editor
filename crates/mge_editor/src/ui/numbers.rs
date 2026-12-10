//! Fields for the big numbers, growth curves and modifiers of a game.

use bevy_egui::egui;
use mge_format::num::{Big, Growth, ModOp, Modifier};

use crate::theme;

/// The number as it is typed: plain while that is short, else with an exponent.
pub fn written(value: Big) -> String {
    if (-4..15).contains(&value.exponent()) || value.is_zero() {
        value.to_f64().to_string()
    } else {
        value.exact()
    }
}

/// A text field for a big number. It shows the short form and takes what was
/// typed when the field is left. Returns whether the number changed.
pub fn big_field(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    value: &mut Big,
    width: f32,
) -> bool {
    let id = ui.id().with(("big", salt));
    let typed: Option<String> = ui.data(|data| data.get_temp(id));
    let editing = typed.is_some();
    let mut text = typed.unwrap_or_else(|| value.short());
    let wrong = editing && text.trim().parse::<Big>().is_err();
    let response = ui
        .scope(|ui| {
            if wrong {
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.bg_stroke = egui::Stroke::new(1.0, theme::DANGER);
                widgets.hovered.bg_stroke = egui::Stroke::new(1.0, theme::DANGER);
                ui.visuals_mut().selection.stroke = egui::Stroke::new(1.0, theme::DANGER);
            }
            ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(id.with("edit"))
                    .desired_width(width)
                    .background_color(theme::SURFACE)
                    .margin(egui::Margin::symmetric(8, 5)),
            )
        })
        .inner;
    let mut changed = false;
    if response.gained_focus() {
        // every digit is there to edit
        ui.data_mut(|data| data.insert_temp(id, written(*value)));
    } else if response.lost_focus() {
        if let Ok(number) = text.trim().parse::<Big>()
            && number != *value
            && editing
        {
            *value = number;
            changed = true;
        }
        ui.data_mut(|data| data.remove::<String>(id));
    } else if editing {
        ui.data_mut(|data| data.insert_temp(id, text));
    }
    changed
}

pub const GROWTHS: [&str; 4] = ["constant", "linear", "exponential", "polynomial"];

pub fn growth_index(growth: &Growth) -> usize {
    match growth {
        Growth::Constant { .. } => 0,
        Growth::Linear { .. } => 1,
        Growth::Exponential { .. } => 2,
        Growth::Polynomial { .. } => 3,
    }
}

/// The start value of a curve, whatever its kind.
fn base(growth: &Growth) -> Big {
    match *growth {
        Growth::Constant { value } => value,
        Growth::Linear { base, .. }
        | Growth::Exponential { base, .. }
        | Growth::Polynomial { base, .. } => base,
    }
}

/// The curve of another kind that starts at the same value.
pub fn growth_as(growth: &Growth, index: usize) -> Growth {
    let base = base(growth);
    match index {
        0 => Growth::Constant { value: base },
        1 => Growth::Linear { base, step: base },
        2 => Growth::Exponential { base, rate: 1.15 },
        _ => Growth::Polynomial { base, power: 2.0 },
    }
}

/// A curve in a few words, for cells that only show it.
pub fn growth_summary(growth: &Growth) -> String {
    match growth {
        Growth::Constant { value } => value.short(),
        Growth::Linear { base, step } => format!("{} + {} / level", base.short(), step.short()),
        Growth::Exponential { base, rate } => format!("{} × {rate}^level", base.short()),
        Growth::Polynomial { base, power } => format!("{} × level^{power}", base.short()),
    }
}

/// Kind and numbers of a curve with what it gives at a few levels.
/// Returns whether it changed.
pub fn growth_ui(ui: &mut egui::Ui, growth: &mut Growth) -> bool {
    let mut changed = false;
    let current = growth_index(growth);
    egui::ComboBox::from_id_salt("growth kind")
        .selected_text(GROWTHS[current])
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (index, name) in GROWTHS.iter().enumerate() {
                if ui.selectable_label(index == current, *name).clicked() && index != current {
                    *growth = growth_as(growth, index);
                    changed = true;
                }
            }
        });
    let mut number = |ui: &mut egui::Ui, label: &str, value: &mut Big| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(label).color(theme::TEXT_WEAK));
            let width = ui.available_width() - 16.0;
            changed |= big_field(ui, label, value, width);
        });
    };
    let mut factor = None;
    match growth {
        Growth::Constant { value } => number(ui, "value", value),
        Growth::Linear { base, step } => {
            number(ui, "base", base);
            number(ui, "step", step);
        }
        Growth::Exponential { base, rate } => {
            number(ui, "base", base);
            factor = Some(("rate", rate, 0.001));
        }
        Growth::Polynomial { base, power } => {
            number(ui, "base", base);
            factor = Some(("power", power, 0.01));
        }
    }
    if let Some((label, value, speed)) = factor {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(label).color(theme::TEXT_WEAK));
            let drag = egui::DragValue::new(value).speed(speed).range(0.0..=1000.0);
            changed |= ui.add(drag).changed();
        });
    }
    for level in [1, 10, 100] {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("level {level}")).color(theme::TEXT_WEAK));
            ui.label(growth.at(level).short());
        });
    }
    changed
}

pub const OPS: [(ModOp, &str); 3] = [
    (ModOp::Add, "add"),
    (ModOp::Increase, "increase"),
    (ModOp::More, "more"),
];

fn op_name(op: ModOp) -> &'static str {
    OPS.iter()
        .find(|(known, _)| *known == op)
        .map_or("", |(_, name)| name)
}

/// A modifier in a few words, for cells that only show it.
pub fn modifier_summary(modifier: &Modifier) -> String {
    let stat = match modifier.stat.as_str() {
        "" => "no stat",
        stat => stat,
    };
    let value = modifier.value;
    let sign = if value.is_negative() { "" } else { "+" };
    match modifier.op {
        ModOp::Add => format!("{stat} {sign}{}", value.short()),
        ModOp::Increase => format!("{stat} {sign}{}%", (value * 100.0).short()),
        ModOp::More => format!("{stat} × {}", value.short()),
    }
}

/// Stat, kind and value of a modifier. Returns whether it changed.
pub fn modifier_ui(ui: &mut egui::Ui, modifier: &mut Modifier) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("stat").color(theme::TEXT_WEAK));
        let width = ui.available_width() - 16.0;
        let field = theme::text_field(ui, &mut modifier.stat, "production/cursor", width);
        changed |= field.changed();
    });
    egui::ComboBox::from_id_salt("modifier op")
        .selected_text(op_name(modifier.op))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (op, name) in OPS {
                if ui.selectable_label(op == modifier.op, name).clicked() && op != modifier.op {
                    modifier.op = op;
                    changed = true;
                }
            }
        });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("value").color(theme::TEXT_WEAK));
        let width = ui.available_width() - 16.0;
        changed |= big_field(ui, "value", &mut modifier.value, width);
    });
    changed
}

/// Points of the curve from level 0 to `levels`, at most `samples` of them.
/// The value is the logarithm to base ten, the numbers outgrow everything else.
pub fn series(growth: &Growth, levels: u64, samples: usize) -> Vec<[f64; 2]> {
    let count = (levels as usize + 1).min(samples.max(2));
    (0..count)
        .map(|step| {
            let level = if count < 2 {
                0
            } else {
                (step as u128 * levels as u128 / (count as u128 - 1)) as u64
            };
            [level as f64, growth.at(level).log10()]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_follow_the_growth() {
        let growth = Growth::Exponential {
            base: Big::from(10.0),
            rate: 10.0,
        };
        let points = series(&growth, 100, 11);
        assert_eq!(points.len(), 11);
        assert_eq!(points[0][0], 0.0);
        assert_eq!(points[10][0], 100.0);
        for point in &points {
            let wanted = growth.at(point[0] as u64).log10();
            assert!((point[1] - wanted).abs() < 1e-9);
        }
        // fewer levels than samples give one point per level
        assert_eq!(series(&growth, 3, 64).len(), 4);
    }

    #[test]
    fn changing_the_kind_keeps_the_start() {
        let growth = Growth::Linear {
            base: Big::from(25.0),
            step: Big::from(5.0),
        };
        for index in 0..4 {
            let other = growth_as(&growth, index);
            assert_eq!(growth_index(&other), index);
            assert_eq!(base(&other), Big::from(25.0));
        }
    }

    #[test]
    fn numbers_are_written_to_be_read_back() {
        for value in [0.0, 12.5, 1500.0, 1e20, 2.5e-7] {
            let number = Big::from(value);
            let read: Big = written(number).parse().unwrap();
            assert!(read.approx_eq(number, 1e-12), "{value}");
        }
        let huge = Big::new(1.5, 600);
        assert_eq!(written(huge).parse::<Big>().unwrap(), huge);
    }
}
