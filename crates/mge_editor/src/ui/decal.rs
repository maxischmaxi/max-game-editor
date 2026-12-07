//! The decal of an entity.

use bevy_egui::egui;
use mge_format::{DecalBlend, DecalDef};

use super::inspector::{Catalog, Wish, color, fill, pick, row, row_hint, vec2};
use crate::theme::{self, icon};

/// Side of the picture beside the image field.
const PREVIEW: f32 = 48.0;

pub(super) fn decal_ui(ui: &mut egui::Ui, decal: &mut DecalDef, catalog: &Catalog) {
    let picture = decal.image.as_ref().and_then(|image| {
        let found = catalog
            .decal_pictures
            .iter()
            .find(|(path, _)| path == image);
        found.map(|(_, picture)| *picture)
    });
    row(ui, "image", |ui| {
        ui.horizontal(|ui| {
            if let Some(picture) = picture {
                let size = picture.size * (PREVIEW / picture.size.max_elem().max(1.0));
                ui.add(egui::Image::new((picture.texture, size)));
            }
            pick(ui, "decal image", &mut decal.image, &catalog.images);
        });
    });
    if decal.image.is_none() {
        row(ui, "", |ui| {
            ui.colored_label(theme::WARN, "nothing is drawn without an image");
        });
    }
    row_hint(
        ui,
        "size",
        "Metres across and along, the entity is not scaled",
        |ui| {
            ui.horizontal(|ui| {
                let key = ui.id().with("decal aspect");
                let mut locked = ui.data(|data| data.get_temp::<bool>(key)).unwrap_or(true);
                let tip = "Keep the ratio of the sides";
                if theme::icon_toggle(ui, &mut locked, icon::LINK, tip).changed() {
                    ui.data_mut(|data| data.insert_temp(key, locked));
                }
                let before = decal.size;
                vec2(ui, &mut decal.size, 0.05);
                decal.size = decal.size.max(bevy::math::Vec2::splat(0.01));
                if locked && before.x > 0.0 && before.y > 0.0 {
                    if decal.size.x != before.x {
                        decal.size.y = decal.size.x * before.y / before.x;
                    } else if decal.size.y != before.y {
                        decal.size.x = decal.size.y * before.x / before.y;
                    }
                }
            });
        },
    );
    row_hint(
        ui,
        "colour",
        "Tints the image, its alpha fades the decal",
        |ui| color(ui, &mut decal.color),
    );
    row_hint(ui, "emissive", "How much it glows by itself", |ui| {
        fill(ui, theme::Slider::new(&mut decal.emissive, 0.0..=10.0));
    });
    let shown = [
        (icon::CIRCLE_HALF, "Alpha: lies over the ground"),
        (
            icon::X,
            "Multiply: darkens the ground, for dirt and shadows",
        ),
        (icon::PLUS, "Additive: brightens the ground, for light"),
    ];
    let blends = [
        DecalBlend::Alpha,
        DecalBlend::Multiply,
        DecalBlend::Additive,
    ];
    row(ui, "blend", |ui| {
        let now = blends
            .iter()
            .position(|blend| *blend == decal.blend)
            .unwrap_or(0);
        if let Some(picked) = theme::segmented(ui, "decal blend", now, &shown) {
            decal.blend = blends[picked];
        }
    });
    row_hint(
        ui,
        "depth fade",
        "Metres below the decal it still reaches. Higher covers steps and slopes, \
         lower bleeds less onto walls. Decals also show on water and effects in front of the ground",
        |ui| {
            fill(
                ui,
                theme::Slider::new(&mut decal.depth_fade, 0.5..=32.0).logarithmic(true),
            );
        },
    );
    row_hint(ui, "order", "Higher lies on top of other decals", |ui| {
        fill(ui, egui::DragValue::new(&mut decal.order).speed(0.1));
    });
    row(ui, "", |ui| {
        let button = ui
            .button(format!("{} Drop to surface", icon::ARROW_LINE_DOWN))
            .on_hover_text("Moves it onto what lies below and turns it to face away from it");
        if button.clicked() {
            catalog.wish.set(Some(Wish::DropToSurface));
        }
    });
    if !catalog.water_depth {
        row(ui, "", |ui| {
            ui.weak("hidden while the water depth effects are off in the settings");
        });
    }
}
