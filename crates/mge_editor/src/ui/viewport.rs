//! Things drawn over the map: camera position and the notice of a changed setting.

use bevy_egui::egui::{self, Align2, Color32, FontId, Pos2, Rect, Vec2};
use mge_format::MapKind;

use crate::{state::Editor, theme, workspace::Workspace};

/// Seconds a notice stays after the last change.
const HUD_TIME: f64 = 1.1;
const HUD_SIZE: Vec2 = Vec2::new(220.0, 46.0);
const MARGIN: f32 = 10.0;

pub fn overlay(ctx: &egui::Context, editor: &mut Editor) {
    let Some(viewport) = editor.viewport else {
        return;
    };
    let rect = Rect::from_min_max(
        Pos2::new(viewport.min.x, viewport.min.y),
        Pos2::new(viewport.max.x, viewport.max.y),
    );
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::new("viewport overlay"));
    let painter = ctx.layer_painter(layer).with_clip_rect(rect);
    if editor.settings.show_coordinates {
        position(&painter, rect, editor);
    }
    turning(ctx, &painter, editor);
    hud(ctx, &painter, rect, editor);
    if let Some((from, to)) = editor.box_select {
        let span = Rect::from_two_pos(Pos2::new(from.x, from.y), Pos2::new(to.x, to.y));
        painter.rect_filled(span, 0.0, crate::theme::ACCENT.gamma_multiply(0.12));
        let stroke = egui::Stroke::new(1.0, crate::theme::ACCENT);
        painter.rect_stroke(span, 0.0, stroke, egui::StrokeKind::Inside);
    }
    match editor.workspace {
        Workspace::Lod => super::lod::distance_slider(ctx, rect, editor),
        Workspace::Scene => super::sky::time_slider(ctx, rect, editor),
        Workspace::Terraform => {
            super::sky::time_slider(ctx, rect, editor);
            super::terraform::tool_strip(ctx, rect, editor);
        }
        _ => {}
    }
}

/// Stands in for the hidden pointer while the camera is turned.
fn turning(ctx: &egui::Context, painter: &egui::Painter, editor: &Editor) {
    let id = egui::Id::new("turning at");
    if !editor.looking {
        ctx.data_mut(|data| data.remove::<Pos2>(id));
        return;
    }
    // the pointer is locked, where it was when turning began is where it stays
    let seen: Option<Pos2> = ctx.data(|data| data.get_temp(id));
    let Some(at) = seen.or_else(|| ctx.pointer_latest_pos()) else {
        return;
    };
    ctx.data_mut(|data| data.insert_temp(id, at));
    ctx.set_cursor_icon(egui::CursorIcon::None);
    let font = theme::icon_font(20.0);
    for offset in [Vec2::new(1.0, 1.0), Vec2::new(-1.0, -1.0)] {
        painter.text(
            at + offset,
            egui::Align2::CENTER_CENTER,
            theme::icon::ARROWS_CLOCKWISE,
            font.clone(),
            theme::BG,
        );
    }
    painter.text(
        at,
        egui::Align2::CENTER_CENTER,
        theme::icon::ARROWS_CLOCKWISE,
        font,
        theme::TEXT_STRONG,
    );
}

/// Camera position in the top right corner, with the frame rate below it.
fn position(painter: &egui::Painter, rect: Rect, editor: &Editor) {
    let at = editor.camera_position;
    let text = match editor.view_kind() {
        MapKind::D3 => format!("X {:.1}   Y {:.1}   Z {:.1}", at.x, at.y, at.z),
        MapKind::D2 => format!("X {:.1}   Y {:.1}", at.x, at.y),
    };
    let (fps, millis) = editor.frame_rate;
    let rate = format!("{fps:.0} fps   {millis:.1} ms");
    let color = if fps >= 50.0 {
        theme::TEXT_WEAK
    } else if fps >= 25.0 {
        theme::WARN
    } else {
        theme::DANGER
    };
    let font = FontId::monospace(12.0);
    let galley = painter.layout_no_wrap(text, font.clone(), theme::TEXT);
    let rate = painter.layout_no_wrap(rate, font, color);
    let padding = Vec2::new(8.0, 4.0);
    let gap = 2.0;
    let inner = Vec2::new(
        galley.size().x.max(rate.size().x),
        galley.size().y + gap + rate.size().y,
    );
    let size = inner + padding * 2.0;
    let min = Pos2::new(rect.max.x - MARGIN - size.x, rect.min.y + MARGIN);
    let frame = Rect::from_min_size(min, size);
    painter.rect_filled(frame, 4.0, theme::BG.gamma_multiply(0.8));
    let right = frame.max.x - padding.x;
    let top = min.y + padding.y;
    let below = top + galley.size().y + gap;
    painter.galley(Pos2::new(right - galley.size().x, top), galley, theme::TEXT);
    painter.galley(Pos2::new(right - rate.size().x, below), rate, color);
}

/// Changed setting, slides in at the bottom and fades out again.
fn hud(ctx: &egui::Context, painter: &egui::Painter, rect: Rect, editor: &mut Editor) {
    let Some(hud) = editor.hud.clone() else {
        return;
    };
    let now = ctx.input(|input| input.time);
    let id = egui::Id::new("hud until");
    let seen: Option<(u32, f64)> = ctx.data(|data| data.get_temp(id));
    let until = match seen {
        Some((serial, until)) if serial == hud.serial => until,
        _ => {
            let until = now + HUD_TIME;
            ctx.data_mut(|data| data.insert_temp(id, (hud.serial, until)));
            until
        }
    };
    let shown = ctx.animate_bool_with_time(egui::Id::new("hud shown"), now < until, 0.15);
    if shown <= 0.0 {
        if now >= until {
            editor.hud = None;
        }
        return;
    }
    ctx.request_repaint();

    let fade = |color: Color32| color.gamma_multiply(shown);
    let center = Pos2::new(
        rect.center().x,
        rect.max.y - MARGIN - HUD_SIZE.y * 0.5 + (1.0 - shown) * 14.0,
    );
    let frame = Rect::from_center_size(center, HUD_SIZE);
    painter.rect_filled(frame, 6.0, fade(theme::BG.gamma_multiply(0.92)));
    let inner = frame.shrink2(Vec2::new(12.0, 8.0));
    painter.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        hud.label,
        FontId::proportional(13.0),
        fade(theme::TEXT_WEAK),
    );
    painter.text(
        inner.right_top(),
        Align2::RIGHT_TOP,
        &hud.value,
        FontId::proportional(13.0),
        fade(theme::TEXT_STRONG),
    );
    let track = Rect::from_min_max(
        Pos2::new(inner.min.x, inner.max.y - 4.0),
        Pos2::new(inner.max.x, inner.max.y),
    );
    painter.rect_filled(track, 2.0, fade(theme::SURFACE_ACTIVE));
    let mut filled = track;
    filled.max.x = track.min.x + track.width() * hud.fraction;
    painter.rect_filled(filled, 2.0, fade(theme::ACCENT));
}
