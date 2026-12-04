//! The curves of one bone, drawn over time and shaped by hand.

use std::f32::consts::PI;

use bevy_egui::egui::{
    self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Sense, Stroke, Vec2,
};
use mge_anim::{
    Channel, CurveId, CurveKey, SAME_TIME, curve_of, eval, has_sampled, set_tangent,
    shift_curve_keys,
};
use mge_format::{BoneTrackDef, Interp, ScalarKey, TangentMode};

use crate::{
    anim::{curve_track_of, on_curve_track},
    state::Editor,
    theme::{self, icon},
};

const NAMES: f32 = 190.0;
const RULER: f32 = 22.0;
const ROW: f32 = 20.0;
/// How near the pointer has to be to a key or a handle, in pixels.
const REACH: f32 = 7.0;
/// How far a tangent handle sits from its key, in pixels.
const HANDLE: f32 = 44.0;
/// Wheel travel to zoom factor.
const ZOOM: f32 = 0.005;

const LABELS: [&str; 9] = [
    "Position X",
    "Position Y",
    "Position Z",
    "Rotation X",
    "Rotation Y",
    "Rotation Z",
    "Scale X",
    "Scale Y",
    "Scale Z",
];

const COLORS: [Color32; 9] = [
    Color32::from_rgb(240, 90, 90),
    Color32::from_rgb(110, 210, 90),
    Color32::from_rgb(90, 150, 250),
    Color32::from_rgb(250, 160, 120),
    Color32::from_rgb(190, 230, 120),
    Color32::from_rgb(130, 200, 250),
    Color32::from_rgb(200, 110, 200),
    Color32::from_rgb(220, 200, 90),
    Color32::from_rgb(90, 210, 200),
];

#[derive(Clone)]
enum Drag {
    /// Keys follow the pointer, from the track as it was when they were grabbed.
    Keys {
        origin: Box<BoneTrackDef>,
        start: Pos2,
        keys: Vec<CurveKey>,
    },
    /// A handle of a key, the leaving one when set.
    Tangent(CurveKey, bool),
    Box(Pos2),
}

/// Rotations are stored in radians and shown in degrees.
fn unit(id: CurveId) -> f32 {
    if matches!(id.channel, Channel::Rotation) {
        180.0 / PI
    } else {
        1.0
    }
}

/// Maps times and values to the screen.
#[derive(Clone, Copy)]
struct Map {
    plot: Rect,
    /// First and last time, lowest and highest value.
    view: [f32; 4],
}

impl Map {
    fn per_second(&self) -> f32 {
        self.plot.width() / (self.view[1] - self.view[0])
    }

    fn per_unit(&self) -> f32 {
        self.plot.height() / (self.view[3] - self.view[2])
    }

    fn x(&self, time: f32) -> f32 {
        self.plot.left() + (time - self.view[0]) * self.per_second()
    }

    fn y(&self, value: f32) -> f32 {
        self.plot.bottom() - (value - self.view[2]) * self.per_unit()
    }

    fn time(&self, x: f32) -> f32 {
        self.view[0] + (x - self.plot.left()) / self.per_second()
    }

    fn value(&self, y: f32) -> f32 {
        self.view[2] + (self.plot.bottom() - y) / self.per_unit()
    }

    fn key(&self, id: CurveId, key: &ScalarKey) -> Pos2 {
        Pos2::new(self.x(key.t), self.y(key.v * unit(id)))
    }

    /// Where the handle of a key with this slope sits.
    fn handle(&self, id: CurveId, at: Pos2, slope: f32, out: bool) -> Pos2 {
        let along = Vec2::new(self.per_second(), -slope * unit(id) * self.per_unit());
        let along = along.normalized() * HANDLE;
        if out { at + along } else { at - along }
    }
}

/// A view that shows all keys of the shown curves.
fn fit(track: Option<&BoneTrackDef>, shown: &[bool; 9], duration: f32) -> [f32; 4] {
    let span = duration.max(0.01);
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for id in CurveId::ALL {
        let Some(curve) = track.and_then(|track| curve_of(track, id)) else {
            continue;
        };
        if !shown[id.index()] {
            continue;
        }
        for key in &curve.keys {
            low = low.min(key.v * unit(id));
            high = high.max(key.v * unit(id));
        }
    }
    if low > high {
        (low, high) = (-1.0, 1.0);
    }
    if high - low < 1e-3 {
        (low, high) = (low - 1.0, high + 1.0);
    }
    let pad = (high - low) * 0.12;
    [-span * 0.04, span * 1.04, low - pad, high + pad]
}

/// The smallest round step that is at least `least` wide.
fn round_step(least: f32) -> f32 {
    let power = 10f32.powf(least.max(1e-6).log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|times| times * power)
        .find(|step| *step >= least)
        .unwrap_or(power * 10.0)
}

fn toolbar(ui: &mut egui::Ui, editor: &mut Editor, track: Option<&BoneTrackDef>) {
    ui.horizontal(|ui| {
        let picked = !editor.anim.curve_keys.is_empty();
        ui.label(egui::RichText::new("Tangents").color(theme::TEXT_WEAK));
        for (name, mode) in [
            ("Auto", TangentMode::Auto),
            ("Flat", TangentMode::Flat),
            ("Free", TangentMode::Free),
            ("Broken", TangentMode::Broken),
        ] {
            if ui.add_enabled(picked, egui::Button::new(name)).clicked() {
                editor.set_curve_tangents(mode);
            }
        }
        theme::divider(ui);
        ui.label(egui::RichText::new("To the next key").color(theme::TEXT_WEAK));
        for (name, interp) in [
            ("Step", Interp::Step),
            ("Linear", Interp::Linear),
            ("Curve", Interp::Cubic),
        ] {
            if ui.add_enabled(picked, egui::Button::new(name)).clicked() {
                editor.set_curve_interp(interp);
            }
        }
        theme::divider(ui);
        if theme::icon_button(ui, icon::BROOM, "Remove the keys the curves do not need").clicked() {
            editor.reduce_curves();
        }
        if theme::icon_button(ui, icon::CORNERS_OUT, "Show all of the curves").clicked() {
            editor.anim.curve_view = None;
        }
        let dense = editor
            .clip()
            .is_some_and(|clip| clip.tracks.iter().any(has_sampled));
        if dense {
            theme::divider(ui);
            if track.is_some_and(has_sampled)
                && ui
                    .button("Convert to curves")
                    .on_hover_text("Replaces the dense keys of this bone by curves with few keys")
                    .clicked()
            {
                editor.convert_to_curves(false);
            }
            if ui
                .button("Convert all bones")
                .on_hover_text("Replaces the dense keys of every bone by curves")
                .clicked()
            {
                editor.convert_to_curves(true);
            }
        }
    });
}

fn picked(keys: &[CurveKey], id: CurveId, time: f32) -> bool {
    keys.iter()
        .any(|(other, at)| *other == id && (at - time).abs() <= SAME_TIME)
}

/// The curve view of the timeline.
pub fn curves(ui: &mut egui::Ui, editor: &mut Editor, duration: f32, frame_rate: f32) {
    let track_index = editor.curve_track();
    let track: Option<BoneTrackDef> =
        track_index.and_then(|index| curve_track_of(editor.clip()?, index));
    // a shape has one curve, its weight
    let shape = editor.anim.selected.is_none() && editor.anim.shape.is_some();
    toolbar(ui, editor, track.as_ref());
    ui.add_space(4.0);

    let area = ui.available_rect_before_wrap();
    if area.width() < NAMES + 80.0 || area.height() < RULER + 40.0 {
        return;
    }
    ui.allocate_rect(area, Sense::hover());
    let painter = ui.painter_at(area);
    let id = ui.id().with("curves");
    let small = FontId::proportional(10.0);

    // the curves there are, each can be hidden
    for (index, label) in LABELS.iter().enumerate() {
        let row = Rect::from_min_size(
            Pos2::new(area.left(), area.top() + RULER + index as f32 * ROW),
            Vec2::new(NAMES - 6.0, ROW),
        );
        if row.bottom() > area.bottom() || (shape && index > 0) {
            break;
        }
        let label = if shape { "Weight" } else { *label };
        let there = track
            .as_ref()
            .is_some_and(|track| curve_of(track, CurveId::ALL[index]).is_some());
        let response = ui
            .interact(row, id.with(("row", index)), Sense::click())
            .on_hover_text("Click to show or hide the curve");
        if response.clicked() {
            editor.anim.curve_shown[index] = !editor.anim.curve_shown[index];
        }
        if response.hovered() {
            painter.rect_filled(row, 3.0, theme::SURFACE_HOVER);
        }
        let on = editor.anim.curve_shown[index];
        let dot = Pos2::new(row.left() + 12.0, row.center().y);
        if on && there {
            painter.circle_filled(dot, 4.0, COLORS[index]);
        } else {
            painter.circle_stroke(dot, 4.0, Stroke::new(1.0, COLORS[index]));
        }
        painter.text(
            Pos2::new(row.left() + 26.0, row.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            if there { theme::TEXT } else { theme::TEXT_WEAK },
        );
    }

    let ruler = Rect::from_min_max(
        Pos2::new(area.left() + NAMES, area.top()),
        Pos2::new(area.right(), area.top() + RULER),
    );
    let plot = Rect::from_min_max(ruler.left_bottom(), area.right_bottom());
    painter.rect_filled(plot, 0.0, theme::BG);
    painter.rect_filled(ruler, 0.0, theme::SURFACE);

    let bone = editor.anim.selected.or(track_index).unwrap_or(usize::MAX);
    let mut view = match editor.anim.curve_view {
        Some((of, view)) if of == bone => view,
        _ => fit(track.as_ref(), &editor.anim.curve_shown, duration),
    };
    let response = ui.interact(plot, id.with("plot"), Sense::click_and_drag());

    // the wheel zooms about the pointer, sideways only the time, pinching only the values
    if let Some(pointer) = response.hover_pos() {
        let (scroll, pinch) = ui.input(|input| (input.smooth_scroll_delta, input.zoom_delta()));
        let wide = (-(scroll.y + scroll.x) * ZOOM).exp();
        let tall = (-scroll.y * ZOOM).exp() / pinch;
        if wide != 1.0 || tall != 1.0 {
            let map = Map { plot, view };
            let (time, value) = (map.time(pointer.x), map.value(pointer.y));
            if (view[1] - view[0]) * wide > 1e-3 {
                view[0] = time + (view[0] - time) * wide;
                view[1] = time + (view[1] - time) * wide;
            }
            if (view[3] - view[2]) * tall > 1e-4 {
                view[2] = value + (view[2] - value) * tall;
                view[3] = value + (view[3] - value) * tall;
            }
        }
    }
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        let map = Map { plot, view };
        let by = response.drag_delta();
        let (time, value) = (-by.x / map.per_second(), by.y / map.per_unit());
        view = [
            view[0] + time,
            view[1] + time,
            view[2] + value,
            view[3] + value,
        ];
    }
    editor.anim.curve_view = Some((bone, view));
    let map = Map { plot, view };

    // grid, times along the ruler and values along the left edge
    let grid = Stroke::new(1.0, theme::SURFACE);
    let step = round_step(70.0 / map.per_second());
    let mut tick = (view[0] / step).ceil() * step;
    while tick <= view[1] {
        let x = map.x(tick);
        painter.vline(x, plot.y_range(), grid);
        painter.vline(
            x,
            ruler.bottom() - 5.0..=ruler.bottom(),
            Stroke::new(1.0, theme::TEXT_WEAK),
        );
        painter.text(
            Pos2::new(x + 3.0, ruler.top() + 3.0),
            Align2::LEFT_TOP,
            format!("{:.2}", tick + 0.0),
            small.clone(),
            theme::TEXT_WEAK,
        );
        tick += step;
    }
    let step = round_step(36.0 / map.per_unit());
    let mut tick = (view[2] / step).ceil() * step;
    while tick <= view[3] {
        let y = map.y(tick);
        painter.hline(plot.x_range(), y, grid);
        painter.text(
            Pos2::new(plot.left() + 4.0, y - 1.0),
            Align2::LEFT_BOTTOM,
            format!("{}", (tick * 1000.0).round() / 1000.0 + 0.0),
            small.clone(),
            theme::TEXT_WEAK,
        );
        tick += step;
    }
    // where the clip ends
    for edge in [0.0, duration] {
        painter.vline(map.x(edge), plot.y_range(), Stroke::new(1.0, theme::BORDER));
    }

    let scrub = ui.interact(ruler, id.with("ruler"), Sense::click_and_drag());
    if (scrub.dragged() || scrub.clicked())
        && let Some(pointer) = scrub.interact_pointer_pos()
    {
        editor.anim.playing = false;
        editor.seek_clip(editor.clip_frame(map.time(pointer.x)));
    }

    let Some((track_index, track)) = track_index.zip(track) else {
        let text = if shape {
            "This shape has no keys in the clip. Double click its row in the keys to set one."
        } else if editor.anim.selected.is_none() {
            "Select a bone or a shape to see its curves."
        } else {
            "This bone has no keys in the clip. Pose it or press K to set one."
        };
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(12.0),
            theme::TEXT_WEAK,
        );
        playhead(&painter, &map, ruler, editor.anim.time);
        return;
    };

    let shown: Vec<CurveId> = CurveId::ALL
        .into_iter()
        .filter(|id| editor.anim.curve_shown[id.index()] && curve_of(&track, *id).is_some())
        .collect();
    if shown.is_empty() && has_sampled(&track) {
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            "The keys of this bone are dense samples. Convert them to curves to shape them.",
            FontId::proportional(12.0),
            theme::TEXT_WEAK,
        );
    }

    // every key that can be grabbed, and the handles of the selected ones
    let mut points: Vec<(CurveId, ScalarKey, Pos2)> = Vec::new();
    let mut handles: Vec<(CurveKey, bool, Pos2, Pos2)> = Vec::new();
    for id in &shown {
        let Some(curve) = curve_of(&track, *id) else {
            continue;
        };
        for (index, key) in curve.keys.iter().enumerate() {
            let at = map.key(*id, key);
            points.push((*id, *key, at));
            if !picked(&editor.anim.curve_keys, *id, key.t) {
                continue;
            }
            if index > 0 {
                let handle = map.handle(*id, at, key.tan_in, false);
                handles.push(((*id, key.t), false, handle, at));
            }
            if index + 1 < curve.keys.len() {
                let handle = map.handle(*id, at, key.tan_out, true);
                handles.push(((*id, key.t), true, handle, at));
            }
        }
    }
    let nearest = |to: Pos2| {
        points
            .iter()
            .map(|point| (point, point.2.distance(to)))
            .filter(|(_, distance)| *distance <= REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(point, _)| (point.0, point.1.t))
    };
    let adds = ui.input(|input| input.modifiers.command || input.modifiers.shift);

    let drag_id = id.with("drag");
    if response.drag_started_by(PointerButton::Primary)
        && let Some(press) = ui.input(|input| input.pointer.press_origin())
    {
        let grabbed = handles
            .iter()
            .find(|handle| handle.2.distance(press) <= REACH);
        let drag = if let Some(handle) = grabbed {
            editor.begin_clip_change();
            Drag::Tangent(handle.0, handle.1)
        } else if let Some(key) = nearest(press) {
            if !picked(&editor.anim.curve_keys, key.0, key.1) {
                if !adds {
                    editor.anim.curve_keys.clear();
                }
                editor.anim.curve_keys.push(key);
            }
            editor.begin_clip_change();
            Drag::Keys {
                origin: Box::new(track.clone()),
                start: press,
                keys: editor.anim.curve_keys.clone(),
            }
        } else {
            Drag::Box(press)
        };
        ui.data_mut(|data| data.insert_temp(drag_id, drag));
    }

    let mut boxed = None;
    if let Some(drag) = ui.data(|data| data.get_temp::<Drag>(drag_id)) {
        let (pointer, down) =
            ui.input(|input| (input.pointer.interact_pos(), input.pointer.primary_down()));
        match &drag {
            Drag::Tangent(key, out) => {
                let at = points
                    .iter()
                    .find(|point| point.0 == key.0 && (point.1.t - key.1).abs() <= SAME_TIME);
                if let (Some(pointer), Some(at)) = (pointer, at) {
                    let by = pointer - at.2;
                    // a handle stays on its side of the key
                    let across = if *out { by.x.max(1.0) } else { by.x.min(-1.0) };
                    let slope = (-by.y / map.per_unit()) / (across / map.per_second());
                    let (key, out, slope) = (*key, *out, slope / unit(key.0));
                    editor.change_clip(|clip| {
                        on_curve_track(clip, track_index, |track| {
                            set_tangent(track, key, out, slope)
                        });
                    });
                }
            }
            Drag::Keys {
                origin,
                start,
                keys,
            } => {
                if let Some(pointer) = pointer {
                    let by = pointer - *start;
                    let frames = (by.x / map.per_second() * frame_rate).round() / frame_rate;
                    let first = keys.iter().map(|key| key.1).fold(f32::MAX, f32::min);
                    let last = keys.iter().map(|key| key.1).fold(f32::MIN, f32::max);
                    let time = frames.clamp(-first, (duration - last).max(-first));
                    let value = -by.y / map.per_unit();
                    editor.change_clip(|clip| {
                        on_curve_track(clip, track_index, |track| {
                            *track = (**origin).clone();
                            shift_curve_keys(track, keys, time, |id| value / unit(id));
                        });
                    });
                    editor.anim.curve_keys = keys.iter().map(|(id, at)| (*id, at + time)).collect();
                }
            }
            Drag::Box(start) => {
                if let Some(pointer) = pointer {
                    boxed = Some(Rect::from_two_pos(*start, pointer));
                }
            }
        }
        if !down {
            match drag {
                Drag::Box(_) => {
                    if !adds {
                        editor.anim.curve_keys.clear();
                    }
                    for point in &points {
                        let inside = boxed.is_some_and(|boxed| boxed.contains(point.2));
                        if inside && !picked(&editor.anim.curve_keys, point.0, point.1.t) {
                            editor.anim.curve_keys.push((point.0, point.1.t));
                        }
                    }
                    boxed = None;
                }
                _ => editor.end_clip_change(),
            }
            ui.data_mut(|data| data.remove::<Drag>(drag_id));
        }
    }

    if response.clicked_by(PointerButton::Primary)
        && let Some(pointer) = response.interact_pointer_pos()
    {
        match nearest(pointer) {
            Some(key) if adds => {
                let keys = &mut editor.anim.curve_keys;
                match keys
                    .iter()
                    .position(|other| other.0 == key.0 && (other.1 - key.1).abs() <= SAME_TIME)
                {
                    Some(at) => {
                        keys.remove(at);
                    }
                    None => keys.push(key),
                }
            }
            Some(key) => editor.anim.curve_keys = vec![key],
            None if adds => {}
            None => editor.anim.curve_keys.clear(),
        }
    }
    // a double click on a curve puts a key there
    if response.double_clicked_by(PointerButton::Primary)
        && let Some(pointer) = response.interact_pointer_pos()
        && nearest(pointer).is_none()
    {
        let time = map.time(pointer.x);
        let on = shown
            .iter()
            .filter_map(|id| {
                let value = eval(curve_of(&track, *id)?, time)? * unit(*id);
                Some((*id, (map.y(value) - pointer.y).abs()))
            })
            .filter(|(_, distance)| *distance <= REACH + 2.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((id, _)) = on
            && (0.0..=duration).contains(&time)
        {
            editor.insert_curve_key(id, time);
        }
    }

    let plot_painter = ui.painter_at(plot);
    for id in &shown {
        let Some(curve) = curve_of(&track, *id) else {
            continue;
        };
        let color = COLORS[id.index()];
        let mut line = Vec::with_capacity(plot.width() as usize / 2 + 2);
        let mut x = plot.left();
        while x <= plot.right() + 2.0 {
            if let Some(value) = eval(curve, map.time(x)) {
                line.push(Pos2::new(x, map.y(value * unit(*id))));
            }
            x += 2.0;
        }
        plot_painter.line(line, Stroke::new(1.5, color));
    }
    for (_, _, handle, at) in &handles {
        plot_painter.line_segment([*at, *handle], Stroke::new(1.0, theme::TEXT_WEAK));
        plot_painter.circle_filled(*handle, 3.5, theme::TEXT);
    }
    for (id, key, at) in &points {
        let square = Rect::from_center_size(*at, Vec2::splat(7.0));
        if picked(&editor.anim.curve_keys, *id, key.t) {
            plot_painter.rect_filled(square.expand(1.0), 1.0, theme::TEXT_STRONG);
        } else {
            plot_painter.rect_filled(square, 1.0, COLORS[id.index()]);
        }
    }
    if let Some(boxed) = boxed {
        plot_painter.rect_stroke(
            boxed,
            0.0,
            Stroke::new(1.0, theme::ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    playhead(&painter, &map, ruler, editor.anim.time);
}

fn playhead(painter: &egui::Painter, map: &Map, ruler: Rect, time: f32) {
    let x = map.x(time);
    if x < map.plot.left() || x > map.plot.right() {
        return;
    }
    painter.vline(
        x,
        ruler.top()..=map.plot.bottom(),
        Stroke::new(1.5, theme::ACCENT),
    );
    let handle = Rect::from_center_size(Pos2::new(x, ruler.top() + 4.0), Vec2::new(9.0, 8.0));
    painter.rect_filled(handle, 2.0, theme::ACCENT);
}
