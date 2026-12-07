//! Widgets for the curves and gradients of an effect.

use std::ops::RangeInclusive;

use bevy_egui::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Vec2,
};
use mge_format::{EffectCurve, EffectGradient, Rgba};

use crate::theme::{self, icon};

const HEIGHT: f32 = 100.0;
/// Room around the curve, keys at the edge stay whole.
const INSET: f32 = 7.0;
const KEY: f32 = 4.0;
/// How close the pointer has to be to take a key or a stop.
const GRAB: f32 = 9.0;
const BAR: f32 = 20.0;
const HANDLES: f32 = 13.0;
/// A stop dragged this far below the bar is removed.
const DROP: f32 = 30.0;

const PRESETS: [(&str, &[(f32, f32)]); 5] = [
    ("Constant", &[(0.0, 1.0), (1.0, 1.0)]),
    ("Fade out", &[(0.0, 1.0), (1.0, 0.0)]),
    ("Fade in", &[(0.0, 0.0), (1.0, 1.0)]),
    ("Bell", &[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)]),
    (
        "Ease out",
        &[
            (0.0, 1.0),
            (0.25, 0.56),
            (0.5, 0.25),
            (0.75, 0.06),
            (1.0, 0.0),
        ],
    ),
];

/// Where a key is drawn.
pub fn place(rect: Rect, range: &RangeInclusive<f32>, (t, value): (f32, f32)) -> Pos2 {
    let span = (range.end() - range.start()).max(f32::EPSILON);
    let share = (value - range.start()) / span;
    Pos2::new(
        rect.left() + t * rect.width(),
        rect.bottom() - share * rect.height(),
    )
}

/// The key a point of the widget stands for, kept inside the range.
pub fn key_at(rect: Rect, range: &RangeInclusive<f32>, pos: Pos2) -> (f32, f32) {
    let span = range.end() - range.start();
    let t = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    let share = ((rect.bottom() - pos.y) / rect.height().max(1.0)).clamp(0.0, 1.0);
    (t, range.start() + share * span)
}

/// The key under the pointer, the nearest one when several are.
pub fn hit(
    curve: &EffectCurve,
    rect: Rect,
    range: &RangeInclusive<f32>,
    pos: Pos2,
) -> Option<usize> {
    let distance = |key: &(f32, f32)| place(rect, range, *key).distance(pos);
    (curve.keys.iter().enumerate())
        .map(|(index, key)| (index, distance(key)))
        .filter(|(_, distance)| *distance <= GRAB)
        .min_by(|one, other| one.1.total_cmp(&other.1))
        .map(|(index, _)| index)
}

/// The stop whose handle is under the pointer.
pub fn stop_hit(gradient: &EffectGradient, bar: Rect, pos: Pos2) -> Option<usize> {
    let distance = |stop: &(f32, Rgba)| (bar.left() + stop.0 * bar.width() - pos.x).abs();
    (gradient.stops.iter().enumerate())
        .map(|(index, stop)| (index, distance(stop)))
        .filter(|(_, distance)| *distance <= GRAB)
        .min_by(|one, other| one.1.total_cmp(&other.1))
        .map(|(index, _)| index)
}

fn color32(rgba: Rgba) -> Color32 {
    // colours are stored linear
    let encode = |part: f32| part.clamp(0.0, 1.0).powf(1.0 / 2.2);
    let [r, g, b, a] = rgba.0;
    let byte = |part: f32| (part * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(
        byte(encode(r)),
        byte(encode(g)),
        byte(encode(b)),
        byte(a.clamp(0.0, 1.0)),
    )
}

/// Edits a curve over the life of a particle. Drag a key to move it, double
/// click adds one, the menu or Delete removes the one under the pointer.
pub fn curve_edit(
    ui: &mut egui::Ui,
    salt: &str,
    curve: &mut EffectCurve,
    range: RangeInclusive<f32>,
) -> Response {
    let id = ui.id().with(salt);
    let (held_id, menu_id) = (id.with("held"), id.with("menu"));
    let size = Vec2::new(ui.available_width(), HEIGHT);
    let (outer, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let rect = outer.shrink(INSET);
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let over = (response.hover_pos()).and_then(|pos| hit(curve, rect, &range, pos));
    let mut held: Option<usize> = ui.data(|data| data.get_temp(held_id)).flatten();
    let mut changed = false;

    if response.drag_started() {
        let origin = ui.input(|input| input.pointer.press_origin());
        held = origin.and_then(|pos| hit(curve, rect, &range, pos));
    }
    if response.dragged()
        && let (Some(index), Some(pos)) = (held, pointer)
        && let Some(before) = curve.keys.get(index).copied()
    {
        let (t, value) = key_at(rect, &range, pos);
        curve.set(index, t, value);
        changed |= curve.keys[index] != before;
    }
    if response.drag_stopped() {
        held = None;
    }
    if response.double_clicked()
        && over.is_none()
        && let Some(pos) = pointer
    {
        let (t, _) = key_at(rect, &range, pos);
        changed |= curve.insert(t, curve.sample(t)).is_some();
    }
    if let Some(index) = over
        && ui.input(|input| input.key_pressed(egui::Key::Delete))
    {
        changed |= curve.remove(index);
    }
    if response.secondary_clicked() {
        ui.data_mut(|data| data.insert_temp(menu_id, over));
    }
    response.context_menu(|ui| {
        let target: Option<usize> = ui.data(|data| data.get_temp(menu_id)).flatten();
        if let Some(index) = target {
            let more = curve.keys.len() > 2;
            if theme::menu_item_enabled(ui, more, icon::TRASH, "Remove key") {
                changed |= curve.remove(index);
                ui.close();
            }
            ui.separator();
        }
        for (name, keys) in PRESETS {
            if theme::menu_item(ui, icon::CHART_LINE, name) {
                let before = curve.keys.clone();
                curve.keys = keys.to_vec();
                changed |= curve.keys != before;
                ui.close();
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(held_id, held));

    let painter = ui.painter_at(outer);
    let corner = CornerRadius::same(theme::RADIUS);
    painter.rect_filled(outer, corner, theme::SURFACE);
    let line = Stroke::new(1.0, theme::BORDER);
    for quarter in 1..4 {
        let share = quarter as f32 / 4.0;
        painter.vline(rect.left() + share * rect.width(), rect.y_range(), line);
        painter.hline(rect.x_range(), rect.top() + share * rect.height(), line);
    }
    painter.rect_stroke(outer, corner, line, StrokeKind::Inside);
    let small = FontId::proportional(9.5);
    for (value, corner, anchor) in [
        (*range.end(), outer.left_top(), Align2::LEFT_TOP),
        (*range.start(), outer.left_bottom(), Align2::LEFT_BOTTOM),
    ] {
        let at = corner
            + Vec2::new(
                4.0,
                if anchor == Align2::LEFT_TOP {
                    2.0
                } else {
                    -2.0
                },
            );
        painter.text(
            at,
            anchor,
            format!("{value}"),
            small.clone(),
            theme::TEXT_WEAK,
        );
    }
    let points: Vec<Pos2> = (curve.keys.iter())
        .map(|key| place(rect, &range, *key))
        .collect();
    painter.add(Shape::line(points.clone(), Stroke::new(1.5, theme::ACCENT)));
    for (index, point) in points.iter().enumerate() {
        let lit = held == Some(index) || (held.is_none() && over == Some(index));
        let color = if lit {
            theme::TEXT_STRONG
        } else {
            theme::ACCENT
        };
        painter.circle(*point, KEY, color, Stroke::new(1.5, theme::SURFACE));
    }

    if changed {
        response.mark_changed();
    }
    match held.or(over).and_then(|index| curve.keys.get(index)) {
        Some((t, value)) => {
            response.on_hover_text(format!("{value:.2} at {:.0} % of the life", t * 100.0))
        }
        None => response,
    }
}

/// Edits the colours over the life of a particle. Click a stop to pick its
/// colour, drag moves it, double click adds one, dragged far down it goes.
pub fn gradient_edit(ui: &mut egui::Ui, salt: &str, gradient: &mut EffectGradient) -> Response {
    let id = ui.id().with(salt);
    let (held_id, stop_id) = (id.with("held"), id.with("stop"));
    let size = Vec2::new(ui.available_width(), BAR + HANDLES);
    let (outer, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let bar = Rect::from_min_size(
        outer.min + Vec2::new(INSET, 0.0),
        Vec2::new(outer.width() - INSET * 2.0, BAR),
    );
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let share = |pos: Pos2| ((pos.x - bar.left()) / bar.width().max(1.0)).clamp(0.0, 1.0);
    let last = gradient.stops.len().saturating_sub(1);
    let mut selected = ui.data(|data| data.get_temp::<usize>(stop_id)).unwrap_or(0);
    selected = selected.min(last);
    let mut held: Option<usize> = ui.data(|data| data.get_temp(held_id)).flatten();
    let mut changed = false;

    if response.drag_started() {
        let origin = ui.input(|input| input.pointer.press_origin());
        held = origin.and_then(|pos| stop_hit(gradient, bar, pos));
        selected = held.unwrap_or(selected);
    }
    let away = held.is_some()
        && gradient.stops.len() > 2
        && pointer.is_some_and(|pos| pos.y > outer.bottom() + DROP);
    if response.dragged()
        && let (Some(index), Some(pos)) = (held, pointer)
        && let Some(before) = gradient.stops.get(index).map(|stop| stop.0)
    {
        let now = gradient.slide(index, share(pos));
        changed |= gradient.stops[now].0 != before || now != index;
        held = Some(now);
        selected = now;
    }
    if response.drag_stopped() {
        if let Some(index) = held
            && away
        {
            changed |= gradient.remove(index);
        }
        held = None;
    }
    if response.double_clicked()
        && let Some(pos) = pointer
        && stop_hit(gradient, bar, pos).is_none()
    {
        if let Some(index) = gradient.insert(share(pos)) {
            selected = index;
            changed = true;
        }
    } else if response.clicked()
        && let Some(index) = pointer.and_then(|pos| stop_hit(gradient, bar, pos))
    {
        selected = index;
    }
    selected = selected.min(gradient.stops.len().saturating_sub(1));

    let painter = ui.painter_at(outer.expand(1.0));
    // a checker shows through where the colours are clear
    let cell = BAR / 4.0;
    let columns = (bar.width() / cell).ceil() as usize;
    let clipped = painter.with_clip_rect(bar);
    clipped.rect_filled(bar, 0.0, Color32::from_gray(70));
    for column in 0..columns {
        for line in 0..4 {
            if (column + line) % 2 == 0 {
                let min = bar.min + Vec2::new(column as f32, line as f32) * cell;
                let square = Rect::from_min_size(min, Vec2::splat(cell));
                clipped.rect_filled(square, 0.0, Color32::from_gray(110));
            }
        }
    }
    let mut mesh = egui::Mesh::default();
    const STEPS: u32 = 48;
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        let color = color32(gradient.sample(t));
        let x = bar.left() + t * bar.width();
        mesh.colored_vertex(Pos2::new(x, bar.top()), color);
        mesh.colored_vertex(Pos2::new(x, bar.bottom()), color);
        if step > 0 {
            let at = step * 2;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(
        bar,
        0.0,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Outside,
    );
    for (index, (t, color)) in gradient.stops.iter().enumerate() {
        let x = bar.left() + t * bar.width();
        let top = bar.bottom() + 2.0;
        let points = vec![
            Pos2::new(x, top),
            Pos2::new(x - 5.0, top + 10.0),
            Pos2::new(x + 5.0, top + 10.0),
        ];
        let edge = if held == Some(index) && away {
            theme::DANGER
        } else if index == selected {
            theme::TEXT_STRONG
        } else {
            theme::TEXT_WEAK
        };
        let fill = color32(Rgba([color.0[0], color.0[1], color.0[2], 1.0]));
        painter.add(Shape::convex_polygon(points, fill, Stroke::new(1.5, edge)));
    }
    ui.data_mut(|data| {
        data.insert_temp(held_id, held);
        data.insert_temp(stop_id, selected);
    });

    if let Some(stop) = gradient.stops.get_mut(selected) {
        let before = stop.1;
        ui.push_id(id, |ui| {
            ui.add(super::color::ColorField::new(&mut stop.1));
        });
        changed |= stop.1 != before;
    }
    if changed {
        response.mark_changed();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(200.0, 100.0))
    }

    #[test]
    fn a_key_is_found_where_it_is_drawn() {
        let curve = EffectCurve {
            keys: vec![(0.0, 0.0), (0.5, 2.0), (1.0, 1.0)],
        };
        let range = 0.0..=2.0;
        let middle = place(rect(), &range, curve.keys[1]);
        assert_eq!(middle, Pos2::new(110.0, 20.0));
        assert_eq!(hit(&curve, rect(), &range, middle), Some(1));
        let near = middle + Vec2::new(GRAB - 1.0, 0.0);
        assert_eq!(hit(&curve, rect(), &range, near), Some(1));
        assert_eq!(hit(&curve, rect(), &range, Pos2::new(60.0, 110.0)), None);
        // and a point gives the key back
        let (t, value) = key_at(rect(), &range, middle);
        assert!((t - 0.5).abs() < 1e-5 && (value - 2.0).abs() < 1e-5);
    }

    #[test]
    fn points_outside_stay_in_the_range() {
        let range = 0.0..=1.0;
        assert_eq!(key_at(rect(), &range, Pos2::new(-50.0, 500.0)), (0.0, 0.0));
        assert_eq!(key_at(rect(), &range, Pos2::new(900.0, -90.0)), (1.0, 1.0));
    }

    #[test]
    fn adding_a_key_keeps_them_sorted() {
        let mut curve = EffectCurve::line(0.0, 1.0);
        assert_eq!(curve.insert(0.75, 0.2), Some(1));
        assert_eq!(curve.insert(0.25, 0.9), Some(1));
        let times: Vec<f32> = curve.keys.iter().map(|key| key.0).collect();
        assert_eq!(times, [0.0, 0.25, 0.75, 1.0]);
    }

    #[test]
    fn end_keys_stay_at_the_ends() {
        let mut curve = EffectCurve::line(0.0, 1.0);
        curve.insert(0.5, 0.5);
        curve.set(0, 0.4, 0.3);
        curve.set(2, 0.1, 0.7);
        assert_eq!(curve.keys[0], (0.0, 0.3));
        assert_eq!(curve.keys[2], (1.0, 0.7));
        // one in between does not pass its neighbours
        curve.set(1, 2.0, 0.5);
        assert_eq!(curve.keys[1].0, 1.0);
        assert!(curve.remove(1));
        assert!(!curve.remove(0));
    }

    #[test]
    fn the_nearest_stop_is_taken() {
        let gradient = EffectGradient {
            stops: vec![(0.0, Rgba::WHITE), (0.05, Rgba::WHITE), (1.0, Rgba::WHITE)],
        };
        let bar = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, BAR));
        assert_eq!(stop_hit(&gradient, bar, Pos2::new(8.0, 25.0)), Some(1));
        assert_eq!(stop_hit(&gradient, bar, Pos2::new(1.0, 25.0)), Some(0));
        assert_eq!(stop_hit(&gradient, bar, Pos2::new(100.0, 25.0)), None);
    }
}
