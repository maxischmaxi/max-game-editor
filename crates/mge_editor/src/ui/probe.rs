//! The reflection probe of an entity.

use bevy::math::Vec3;
use bevy_egui::egui;
use mge_format::ReflectionProbeDef;

use super::inspector::{fill, row_hint, vec3};
use crate::theme;

/// The sides a picture can be kept at.
const SIDES: [u32; 4] = [16, 32, 64, 128];

pub(super) fn probe_ui(ui: &mut egui::Ui, probe: &mut ReflectionProbeDef) {
    row_hint(
        ui,
        "size",
        "Metres along the axes of the entity, the entity is not scaled. \
         Inside this box surfaces mirror what is seen from its middle",
        |ui| {
            vec3(ui, &mut probe.size, 0.1);
            probe.size = probe.size.max(Vec3::splat(0.1));
        },
    );
    row_hint(
        ui,
        "falloff",
        "How much of the box, from its walls inwards, fades over to what is around it",
        |ui| {
            fill(ui, theme::Slider::new(&mut probe.falloff, 0.0..=1.0));
        },
    );
    row_hint(
        ui,
        "intensity",
        "1 is as bright as it was seen from the middle",
        |ui| {
            fill(ui, theme::Slider::new(&mut probe.intensity, 0.0..=4.0));
        },
    );
    row_hint(
        ui,
        "resolution",
        "Side of the picture in pixels. Higher mirrors sharper and takes longer to take; \
         the picture is taken when the map loads and when the probe or the time of day changes",
        |ui| {
            let now = probe.side();
            egui::ComboBox::from_id_salt("probe resolution")
                .selected_text(now.to_string())
                .show_ui(ui, |ui| {
                    for side in SIDES {
                        if ui.selectable_label(side == now, side.to_string()).clicked() {
                            probe.resolution = side;
                        }
                    }
                });
        },
    );
}
