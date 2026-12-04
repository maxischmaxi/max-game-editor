//! Picks a color from anywhere in the window, viewport included.
//!
//! Starting takes a screenshot. Until it arrives and while the user aims,
//! an overlay above everything shows a loupe of the pixels under the pointer.

use std::sync::Arc;

use bevy::{
    prelude::*,
    render::view::window::screenshot::{Screenshot, ScreenshotCaptured},
};
use bevy_egui::{
    EguiContexts,
    egui::{self, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Vec2, pos2},
};

use super::convert;
use crate::theme;

/// Pixels on each side of the one under the pointer.
const REACH: i32 = 5;
const CELL: f32 = 10.0;

#[derive(Clone)]
struct Pick {
    /// The color field that receives the color.
    target: Id,
    requested: bool,
    image: Option<Arc<Image>>,
    /// Picked or cancelled this pass, removed before the next one so the
    /// finishing click does not reach anything else.
    done: bool,
}

fn key() -> Id {
    Id::new("eyedropper")
}

pub fn start(ctx: &egui::Context, target: Id) {
    let pick = Pick {
        target,
        requested: false,
        image: None,
        done: false,
    };
    ctx.data_mut(|data| data.insert_temp(key(), pick));
}

pub fn active(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<Pick>(key())).is_some()
}

/// Asks for the screenshot of a new pick and drops finished ones.
pub fn capture(mut contexts: EguiContexts, mut commands: Commands) -> Result {
    let ctx = contexts.ctx_mut()?;
    let Some(mut pick) = ctx.data(|data| data.get_temp::<Pick>(key())) else {
        return Ok(());
    };
    if pick.done {
        ctx.data_mut(|data| data.remove::<Pick>(key()));
        return Ok(());
    }
    if !pick.requested {
        pick.requested = true;
        ctx.data_mut(|data| data.insert_temp(key(), pick));
        commands.spawn(Screenshot::primary_window()).observe(store);
    }
    Ok(())
}

fn store(captured: On<ScreenshotCaptured>, mut contexts: EguiContexts) -> Result {
    let ctx = contexts.ctx_mut()?;
    ctx.data_mut(|data| {
        if let Some(mut pick) = data.get_temp::<Pick>(key()) {
            pick.image = Some(Arc::new(captured.image.clone()));
            data.insert_temp(key(), pick);
        }
    });
    ctx.request_repaint();
    Ok(())
}

/// Color of a screenshot pixel, srgb for display and linear for the field.
fn pixel(image: &Image, x: i32, y: i32) -> Option<(Color32, [f32; 3])> {
    let size = image.size();
    if x < 0 || y < 0 || x as u32 >= size.x || y as u32 >= size.y {
        return None;
    }
    let color = image.get_color_at(x as u32, y as u32).ok()?;
    let srgb = color.to_srgba();
    let linear = color.to_linear();
    let shown = Color32::from_rgb(
        (srgb.red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgb.green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgb.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    Some((shown, [linear.red, linear.green, linear.blue]))
}

/// Draws the overlay of an active pick. Call it before other ui so it gets
/// escape and the click first.
pub fn overlay(ctx: &egui::Context) {
    let Some(mut pick) = ctx.data(|data| data.get_temp::<Pick>(key())) else {
        return;
    };
    if pick.done {
        return;
    }
    let cancel = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape));
    let screen = ctx.content_rect();
    let response = egui::Area::new(key().with("overlay"))
        .order(egui::Order::Debug)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
            if let Some(image) = &pick.image
                && let Some(pointer) = response.hover_pos()
            {
                loupe(ui.painter(), image, screen, rect, pointer);
            }
            response
        })
        .inner
        .on_hover_cursor(egui::CursorIcon::Crosshair);

    let mut picked = None;
    if response.clicked()
        && let Some(image) = &pick.image
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let (x, y) = position(image, screen, pointer);
        picked = pixel(image, x, y).map(|(_, linear)| linear);
    }
    if let Some(linear) = picked {
        ctx.data_mut(|data| data.insert_temp(pick.target.with("picked"), linear));
    }
    if picked.is_some() || cancel || response.secondary_clicked() {
        pick.done = true;
        ctx.request_repaint();
    }
    ctx.data_mut(|data| data.insert_temp(key(), pick));
}

/// Screenshot pixel under a point of the screen.
fn position(image: &Image, screen: Rect, point: egui::Pos2) -> (i32, i32) {
    let scale = image.size().x as f32 / screen.width();
    (
        ((point.x - screen.min.x) * scale).floor() as i32,
        ((point.y - screen.min.y) * scale).floor() as i32,
    )
}

fn loupe(painter: &egui::Painter, image: &Image, screen: Rect, area: Rect, pointer: egui::Pos2) {
    let (x, y) = position(image, screen, pointer);
    let cells = (REACH * 2 + 1) as f32;
    let size = Vec2::new(cells * CELL, cells * CELL + 22.0);
    // beside the pointer, flipped near the edges
    let mut min = pointer + Vec2::splat(20.0);
    if min.x + size.x > area.right() {
        min.x = pointer.x - 20.0 - size.x;
    }
    if min.y + size.y > area.bottom() {
        min.y = pointer.y - 20.0 - size.y;
    }
    let frame = Rect::from_min_size(min, size);
    painter.rect_filled(
        frame.expand(3.0),
        CornerRadius::same(theme::RADIUS),
        theme::PANEL,
    );
    for row in -REACH..=REACH {
        for column in -REACH..=REACH {
            let cell = Rect::from_min_size(
                pos2(
                    min.x + (column + REACH) as f32 * CELL,
                    min.y + (row + REACH) as f32 * CELL,
                ),
                Vec2::splat(CELL),
            );
            let fill = pixel(image, x + column, y + row).map_or(Color32::BLACK, |(shown, _)| shown);
            painter.rect_filled(cell, CornerRadius::ZERO, fill);
        }
    }
    let center = Rect::from_min_size(
        pos2(min.x + REACH as f32 * CELL, min.y + REACH as f32 * CELL),
        Vec2::splat(CELL),
    );
    painter.rect_stroke(
        center,
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::BLACK),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        center.expand(1.0),
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::WHITE),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        frame.expand(3.0),
        CornerRadius::same(theme::RADIUS),
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    if let Some((_, linear)) = pixel(image, x, y) {
        painter.text(
            pos2(frame.center().x, frame.bottom() - 10.0),
            egui::Align2::CENTER_CENTER,
            convert::hex([linear[0], linear[1], linear[2], 1.0], false),
            egui::FontId::monospace(12.0),
            theme::TEXT,
        );
    }
}
