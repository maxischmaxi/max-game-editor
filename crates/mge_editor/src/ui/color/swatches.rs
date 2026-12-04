//! Recently used colors and the saved palette, shared by all color fields.

use bevy_egui::egui::{self, Id};
use mge_format::Rgba;

const RECENT: usize = 16;
const PALETTE: usize = 64;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Swatches {
    pub recent: Vec<Rgba>,
    pub palette: Vec<Rgba>,
}

fn key() -> Id {
    Id::new("color swatches")
}

pub fn get(ctx: &egui::Context) -> Swatches {
    ctx.data(|data| data.get_temp::<Swatches>(key()))
        .unwrap_or_default()
}

pub fn set(ctx: &egui::Context, swatches: Swatches) {
    ctx.data_mut(|data| data.insert_temp(key(), swatches));
}

fn edit(ctx: &egui::Context, change: impl FnOnce(&mut Swatches)) {
    let mut swatches = get(ctx);
    change(&mut swatches);
    set(ctx, swatches);
}

/// Puts `color` in front of the recent colors.
pub fn remember(ctx: &egui::Context, color: Rgba) {
    edit(ctx, |swatches| {
        swatches.recent.retain(|known| *known != color);
        swatches.recent.insert(0, color);
        swatches.recent.truncate(RECENT);
    });
}

pub fn save(ctx: &egui::Context, color: Rgba) {
    edit(ctx, |swatches| {
        if !swatches.palette.contains(&color) && swatches.palette.len() < PALETTE {
            swatches.palette.push(color);
        }
    });
}

pub fn forget(ctx: &egui::Context, index: usize) {
    edit(ctx, |swatches| {
        if index < swatches.palette.len() {
            swatches.palette.remove(index);
        }
    });
}
