//! Water of an entity and the sea of the open map.

use bevy_egui::egui;
use mge_format::{SeaDef, WaterDef, WaterLook, WaterShape};

use super::inspector::{Catalog, color, color_opaque, drag, fill, grid, pick, row, row_hint, vec2};
use crate::state::Editor;
use crate::theme::{self, icon};
use crate::water_presets::Preset;

pub(super) fn water_ui(ui: &mut egui::Ui, water: &mut WaterDef, catalog: &Catalog) {
    let shown = [
        (icon::RECTANGLE, "Rect: a pond with straight sides"),
        (icon::CIRCLE, "Circle: a round pond"),
    ];
    row(ui, "shape", |ui| {
        let now = usize::from(matches!(water.shape, WaterShape::Circle { .. }));
        if let Some(picked) = theme::segmented(ui, "water shape", now, &shown) {
            let reach = water.shape.reach();
            water.shape = match picked {
                0 => WaterShape::Rect { size: reach * 2.0 },
                _ => WaterShape::Circle {
                    radius: reach.max_element(),
                },
            };
        }
    });
    match &mut water.shape {
        WaterShape::Rect { size } => row(ui, "size", |ui| {
            vec2(ui, size, 0.1);
            *size = size.max(bevy::math::Vec2::splat(0.1));
        }),
        WaterShape::Circle { radius } => row(ui, "radius", |ui| drag(ui, radius, 0.05, 0.1)),
    }
    look_ui(ui, &mut water.look, &catalog.images, catalog.water_depth);
}

/// The rows of a look, for a pond and for the sea.
fn look_ui(ui: &mut egui::Ui, look: &mut WaterLook, images: &[&str], depth: bool) {
    row_hint(ui, "preset", "Replaces colours, waves and shore", |ui| {
        ui.horizontal_wrapped(|ui| {
            for preset in Preset::ALL {
                if ui.button(preset.label()).clicked() {
                    // the normal map is not part of a preset
                    *look = WaterLook {
                        normal_map: look.normal_map.take(),
                        ..preset.look()
                    };
                }
            }
        });
    });
    row_hint(
        ui,
        "shallow",
        "Colour at the shore, its alpha is how clear it is",
        |ui| color(ui, &mut look.shallow),
    );
    row_hint(ui, "deep", "Colour where the ground is far below", |ui| {
        color(ui, &mut look.deep)
    });
    row_hint(
        ui,
        "depth range",
        "Metres of water until it has its deep colour",
        |ui| {
            drag(ui, &mut look.depth_range, 0.05, 0.01);
        },
    );
    row_hint(ui, "roughness", "Low mirrors the sky sharply", |ui| {
        fill(ui, egui::Slider::new(&mut look.roughness, 0.02..=1.0));
    });
    row_hint(
        ui,
        "wave size",
        "Metres from one large wave to the next",
        |ui| {
            drag(ui, &mut look.wave_scale, 0.05, 0.1);
        },
    );
    row_hint(
        ui,
        "wave strength",
        "How much the waves bend the light",
        |ui| {
            fill(ui, egui::Slider::new(&mut look.wave_strength, 0.0..=1.0));
        },
    );
    row(ui, "wave speed", |ui| {
        drag(ui, &mut look.wave_speed, 0.01, 0.0)
    });
    row_hint(ui, "direction", "Degrees the waves run to", |ui| {
        fill(
            ui,
            egui::Slider::new(&mut look.wave_direction, 0.0..=360.0).suffix("°"),
        );
    });
    row_hint(ui, "bob", "Metres the surface rises and falls", |ui| {
        drag(ui, &mut look.bob_height, 0.005, 0.0);
    });
    row_hint(
        ui,
        "foam width",
        "Metres of foam at the shore, 0 is none",
        |ui| {
            drag(ui, &mut look.foam_width, 0.01, 0.0);
        },
    );
    row(ui, "foam colour", |ui| {
        color_opaque(ui, &mut look.foam_color)
    });
    row_hint(
        ui,
        "edge fade",
        "Metres over which the shore line gets soft",
        |ui| {
            drag(ui, &mut look.edge_fade, 0.01, 0.0);
        },
    );
    row_hint(
        ui,
        "normal map",
        "Ripples from a texture instead of the built in waves",
        |ui| {
            pick(ui, "water normal map", &mut look.normal_map, images);
        },
    );
    if !depth {
        row(ui, "", |ui| {
            ui.weak("shore effects are off (graphics setting)");
        });
    }
}

/// The sea of the open map.
pub fn sea(ui: &mut egui::Ui, editor: &mut Editor) {
    let before = editor.map().def.sea.clone();
    let mut on = before.is_some();
    let trailing = |ui: &mut egui::Ui| {
        theme::switch(ui, &mut on).on_hover_text("Water at one height, as far as the eye reaches");
    };
    let mut after = before.clone();
    let depth = editor.settings.graphics.effects.water_depth;
    let images = editor.project.kinds.images.clone();
    let images: Vec<&str> = images.iter().map(String::as_str).collect();
    theme::fold(ui, "sea", "Sea", trailing, |ui| {
        let Some(sea) = &mut after else {
            ui.label(egui::RichText::new("off, the map has no sea").color(theme::TEXT_WEAK));
            return;
        };
        grid(ui, "sea", |ui| {
            row_hint(ui, "level", "Height of the surface", |ui| {
                ui.add_sized(
                    egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                    egui::DragValue::new(&mut sea.level).speed(0.05),
                );
            });
            look_ui(ui, &mut sea.look, &images, depth);
        });
    });
    match (before.is_some(), on) {
        (false, true) => editor.set_sea(Some(SeaDef::default()), false),
        (true, false) => editor.set_sea(None, false),
        _ if after != before => editor.set_sea(after, true),
        _ => {}
    }
}
