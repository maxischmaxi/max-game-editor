//! The timeline of the animation workspace: transport, events and the keys of all bones.

use bevy_egui::egui::{
    self, Align2, Color32, FontId, PointerButton, Pos2, Rect, Sense, Stroke, Vec2,
};
use std::sync::Arc;

use mge_anim::{SAME_TIME, key_times};
use mge_format::AssetRef;

use crate::{
    anim::{MORPH, Shape},
    project::Disk,
    state::Editor,
    theme::{self, icon},
};

const NAMES: f32 = 190.0;
const RULER: f32 = 22.0;
const LANE: f32 = 16.0;
const ROW: f32 = 20.0;
const OVERVIEW: f32 = 10.0;
const INDENT: f32 = 8.0;
const KEY_REACH: f32 = 6.0;
const EVENT_REACH: f32 = 7.0;
/// Dragging this close to an edge moves the view along.
const EDGE: f32 = 24.0;
/// Frames that stay in view at the closest zoom.
const MIN_FRAMES: f32 = 4.0;
/// Pixels between two labels of the ruler, at least.
const LABEL_GAP: f32 = 64.0;

/// The span of time in view and where it lies on screen.
#[derive(Clone, Copy)]
struct View {
    start: f32,
    end: f32,
    left: f32,
    width: f32,
}

impl View {
    fn per_second(&self) -> f32 {
        self.width / (self.end - self.start).max(1e-6)
    }

    fn x_of(&self, time: f32) -> f32 {
        self.left + (time - self.start) * self.per_second()
    }

    fn time_at(&self, x: f32) -> f32 {
        self.start + (x - self.left) / self.per_second()
    }
}

/// The time worth showing: the clip and keys that lie after its end.
fn extent(duration: f32, last_key: f32) -> f32 {
    let extent = duration.max(last_key);
    if extent.is_finite() && extent > 0.0 {
        extent
    } else {
        1.0
    }
}

/// Keeps a span near the clip and not closer than `min_len`.
fn limited((start, end): (f32, f32), extent: f32, min_len: f32) -> (f32, f32) {
    let most = extent + extent.max(1.0);
    let mut len = end - start;
    if !len.is_finite() || len <= 0.0 {
        len = most;
    }
    let len = len.clamp(min_len.min(most), most * 1.05);
    let low = -0.05 * len;
    let start = if start.is_finite() {
        start.clamp(low, (most - len).max(low))
    } else {
        low
    };
    (start, start + len)
}

/// The whole clip with a little air on both sides.
fn fit(extent: f32) -> (f32, f32) {
    (-0.02 * extent, 1.03 * extent)
}

/// Zooms by `factor`, the time `around` stays where it is on screen.
fn zoomed(
    (start, end): (f32, f32),
    around: f32,
    factor: f32,
    extent: f32,
    min_len: f32,
) -> (f32, f32) {
    if !factor.is_finite() || factor <= 0.0 {
        return (start, end);
    }
    let len = ((end - start) / factor).max(min_len);
    let part = if end > start {
        (around - start) / (end - start)
    } else {
        0.5
    };
    let start = around - part * len;
    limited((start, start + len), extent, min_len)
}

fn panned((start, end): (f32, f32), by: f32, extent: f32, min_len: f32) -> (f32, f32) {
    limited((start + by, end + by), extent, min_len)
}

/// Moves a span as little as it takes to show `time`.
fn revealing((start, end): (f32, f32), time: f32, extent: f32, min_len: f32) -> (f32, f32) {
    let margin = (end - start) * 0.05;
    let by = if time < start + margin {
        time - start - margin
    } else if time > end - margin {
        time - end + margin
    } else {
        return (start, end);
    };
    panned((start, end), by, extent, min_len)
}

/// Time between two labels of the ruler.
fn label_step(per_second: f32, frame_rate: f32, in_frames: bool) -> f32 {
    const SECONDS: [f32; 18] = [
        0.01, 0.02, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
        600.0, 1800.0, 3600.0,
    ];
    const FRAMES: [f32; 12] = [
        1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0,
    ];
    let steps = if in_frames {
        FRAMES.map(|frames| frames / frame_rate).to_vec()
    } else {
        SECONDS.to_vec()
    };
    let wide = |step: &f32| *step * per_second >= LABEL_GAP;
    steps
        .iter()
        .copied()
        .find(|step| wide(step))
        .unwrap_or(steps[steps.len() - 1])
}

fn label(time: f32, step: f32, frame_rate: f32, in_frames: bool) -> String {
    if in_frames {
        format!("{}", (time * frame_rate).round() as i64)
    } else if step >= 1.0 {
        format!("{time:.0}s")
    } else if step >= 0.1 {
        format!("{time:.1}s")
    } else {
        format!("{time:.2}s")
    }
}

/// The key next to `x`, when one is within reach.
fn nearest(keys: &[f32], view: &View, x: f32, reach: f32) -> Option<f32> {
    keys.iter()
        .copied()
        .map(|key| (key, (view.x_of(key) - x).abs()))
        .filter(|(_, away)| *away <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(key, _)| key)
}

fn snap(time: f32, frame_rate: f32) -> f32 {
    (time * frame_rate).round() / frame_rate
}

#[derive(Clone, Copy)]
enum Drag {
    /// Moves the selected keys, from the time of the key that was taken.
    Move { from: f32 },
    /// Selects keys, from a time and a height within the rows.
    Box { time: f32, y: f32 },
}

/// What a right click was on.
#[derive(Clone)]
struct Menu {
    bone: Option<(usize, String)>,
    /// Mesh and target when the row is a shape.
    shape: Option<(String, String)>,
    time: f32,
}

#[derive(Clone, Copy)]
struct EventDrag {
    index: usize,
    from: f32,
    live: bool,
}

struct Row {
    track: usize,
    name: String,
    depth: usize,
    /// Whether the staged model has a bone of this name.
    known: bool,
    /// Mesh and target of a row that is a shape and no bone.
    shape: Option<(String, String)>,
    keys: Vec<f32>,
}

/// Keys what a row shows at a time: the bone, or the shape.
fn key_row(editor: &mut Editor, name: &str, shape: Option<&(String, String)>, time: f32) {
    match shape {
        Some((mesh, target)) => editor.key_morph_at(mesh, target, time),
        None => editor.key_bone_at(name, time),
    }
}

/// What the rows are made from, they are kept until it changes.
#[derive(Clone, PartialEq)]
struct Source {
    clip: Option<usize>,
    revision: u32,
    filter: String,
    model: Option<AssetRef>,
    scene: u32,
    bones: usize,
    shapes: usize,
}

/// The rows of the open clip and the keys of all of them.
struct Shown {
    source: Source,
    rows: Vec<Row>,
    hidden: usize,
    /// Every time that has a key, with how many.
    all: Vec<(f32, usize)>,
    all_times: Vec<f32>,
}

/// The rows as they were made last, made again when the clip, the filter or the model changed.
fn shown(ui: &egui::Ui, editor: &Editor) -> Arc<Shown> {
    let source = Source {
        clip: editor.anim.open,
        revision: editor.clip_doc().map_or(0, |doc| doc.revision),
        filter: editor.anim.track_filter.clone(),
        model: editor.anim.model.clone(),
        scene: editor.anim.scene,
        bones: editor.anim.bones.len(),
        shapes: editor.anim.shapes.len(),
    };
    let id = egui::Id::new("timeline rows");
    let kept = ui.data(|data| data.get_temp::<Arc<Shown>>(id));
    if let Some(kept) = kept.filter(|kept| kept.source == source) {
        return kept;
    }
    let (rows, hidden) = rows(editor);
    let all = summary(&rows);
    let all_times = all.iter().map(|(time, _)| *time).collect();
    let made = Arc::new(Shown {
        source,
        rows,
        hidden,
        all,
        all_times,
    });
    ui.data_mut(|data| data.insert_temp(id, made.clone()));
    made
}

/// The key of a row at a time, its keys are in order.
fn key_at(keys: &[f32], time: f32) -> Option<f32> {
    let from = keys.partition_point(|key| *key < time - SAME_TIME);
    keys.get(from)
        .copied()
        .filter(|key| (*key - time).abs() <= SAME_TIME)
}

/// The tracks that pass the filter, in the order of the bones, and how many it hides.
fn rows(editor: &Editor) -> (Vec<Row>, usize) {
    let Some(clip) = editor.clip() else {
        return (Vec::new(), 0);
    };
    let filter = editor.anim.track_filter.trim().to_lowercase();
    let bones = &editor.anim.bones;
    let mut hidden = 0;
    let mut rows: Vec<(usize, Row)> = Vec::new();
    for (track, def) in clip.tracks.iter().enumerate() {
        if !filter.is_empty() && !def.bone.to_lowercase().contains(&filter) {
            hidden += 1;
            continue;
        }
        let bone = bones.iter().position(|bone| bone.name == def.bone);
        let row = Row {
            track,
            name: def.bone.clone(),
            depth: bone.map_or(0, |bone| bones[bone].depth),
            known: bone.is_some() || bones.is_empty(),
            shape: None,
            keys: key_times(def),
        };
        rows.push((bone.unwrap_or(usize::MAX), row));
    }
    rows.sort_by_key(|(bone, row)| (*bone, row.track));
    // shapes come after the bones, in the order of the clip
    let shapes = &editor.anim.shapes;
    for (index, def) in clip.morphs.iter().enumerate() {
        let name = format!("{} · {}", def.mesh, def.target);
        if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
            hidden += 1;
            continue;
        }
        let found = |shape: &Shape| shape.mesh == def.mesh && shape.target == def.target;
        let row = Row {
            track: MORPH + index,
            name,
            depth: 0,
            known: shapes.is_empty() || shapes.iter().any(found),
            shape: Some((def.mesh.clone(), def.target.clone())),
            keys: def.weight.keys.iter().map(|key| key.t).collect(),
        };
        rows.push((usize::MAX, row));
    }
    let top = rows
        .iter()
        .filter(|(bone, _)| *bone != usize::MAX)
        .map(|(_, row)| row.depth)
        .min()
        .unwrap_or(0);
    let rows = rows
        .into_iter()
        .map(|(_, mut row)| {
            row.depth = row.depth.saturating_sub(top);
            row
        })
        .collect();
    (rows, hidden)
}

/// Every time that has a key in one of the rows, with how many.
fn summary(rows: &[Row]) -> Vec<(f32, usize)> {
    let mut times: Vec<f32> = rows
        .iter()
        .flat_map(|row| row.keys.iter().copied())
        .collect();
    times.sort_by(f32::total_cmp);
    let mut all: Vec<(f32, usize)> = Vec::new();
    for time in times {
        match all.last_mut() {
            Some((last, count)) if (time - *last).abs() <= SAME_TIME => *count += 1,
            _ => all.push((time, 1)),
        }
    }
    all
}

fn has(keys: &[(usize, f32)], track: usize, time: f32) -> bool {
    keys.iter()
        .any(|(other, at)| *other == track && (at - time).abs() <= SAME_TIME)
}

/// Selects keys: alone, on top of the selection, or switching each.
fn select(editor: &mut Editor, keys: Vec<(usize, f32)>, add: bool, toggle: bool) {
    let picked = &mut editor.anim.keys;
    if toggle {
        let all = keys.iter().all(|(track, time)| has(picked, *track, *time));
        if all {
            picked.retain(|(track, time)| !has(&keys, *track, *time));
        } else {
            let new: Vec<_> = keys
                .into_iter()
                .filter(|(track, time)| !has(picked, *track, *time))
                .collect();
            picked.extend(new);
        }
    } else if add {
        let new: Vec<_> = keys
            .into_iter()
            .filter(|(track, time)| !has(picked, *track, *time))
            .collect();
        picked.extend(new);
    } else {
        *picked = keys;
    }
    editor.anim.event = None;
}

/// Selects the bone of a row, or chooses its shape for the curve view.
fn select_row(editor: &mut Editor, row: &Row) {
    if let Some(shape) = &row.shape {
        editor.anim.shape = Some(shape.clone());
        editor.anim.selected = None;
        editor.anim.curve_keys.clear();
    } else if let Some(bone) = editor
        .anim
        .bones
        .iter()
        .position(|bone| bone.name == row.name)
    {
        editor.anim.selected = Some(bone);
    }
}

fn diamond(painter: &egui::Painter, center: Pos2, reach: f32, color: Color32) {
    let corners = vec![
        center + Vec2::new(0.0, -reach),
        center + Vec2::new(reach, 0.0),
        center + Vec2::new(0.0, reach),
        center + Vec2::new(-reach, 0.0),
    ];
    painter.add(egui::Shape::convex_polygon(corners, color, Stroke::NONE));
}

pub fn timeline(ui: &mut egui::Ui, editor: &mut Editor) {
    let cancelled = std::mem::take(&mut editor.anim.cancel_drag)
        || ui.input(|input| input.key_pressed(egui::Key::Escape));
    let Some(clip) = editor.clip() else {
        editor.anim.key_drag = false;
        ui.weak("Open a clip to see its keys.");
        return;
    };
    let duration = if clip.duration.is_finite() {
        clip.duration.max(0.0)
    } else {
        0.0
    };
    let frame_rate = if clip.frame_rate.is_finite() {
        clip.frame_rate.clamp(1.0, 240.0)
    } else {
        30.0
    };
    editor.prune_keys();
    let made = shown(ui, editor);
    let (rows, hidden) = (&made.rows, made.hidden);
    let last_key = rows
        .iter()
        .filter_map(|row| row.keys.last().copied())
        .fold(0.0, f32::max);
    let extent = extent(duration, last_key);
    let min_len = (MIN_FRAMES / frame_rate).min(extent);

    transport(ui, editor, duration, frame_rate, extent, min_len);
    banner(ui, editor);
    if editor.clip().is_none() {
        editor.anim.key_drag = false;
        return;
    }
    if editor.anim.graph {
        editor.anim.key_drag = false;
        super::curves::curves(ui, editor, duration, frame_rate);
        return;
    }

    let area = ui.available_rect_before_wrap();
    if area.width() < NAMES + 80.0 || area.height() < RULER + LANE + ROW * 2.0 + OVERVIEW {
        editor.anim.key_drag = false;
        return;
    }
    ui.allocate_rect(area, Sense::hover());
    let times = Rect::from_min_max(Pos2::new(area.left() + NAMES, area.top()), area.max);
    let ruler = Rect::from_min_size(times.min, Vec2::new(times.width(), RULER));
    let lane = Rect::from_min_size(ruler.left_bottom(), Vec2::new(times.width(), LANE));
    let sums = Rect::from_min_size(lane.left_bottom(), Vec2::new(times.width(), ROW));
    let bar = Rect::from_min_max(Pos2::new(times.left(), area.bottom() - OVERVIEW), area.max);
    let body = Rect::from_min_max(
        Pos2::new(area.left(), sums.bottom()),
        Pos2::new(area.right(), bar.top()),
    );

    let drag_id = ui.id().with("key drag");
    let menu_id = ui.id().with("key menu");
    let time_id = ui.id().with("last time");
    let pan_id = ui.id().with("panning");
    let mut drag = ui.data(|data| data.get_temp::<Drag>(drag_id));
    let (pointer, down, modifiers, dt) = ui.input(|input| {
        (
            input.pointer.latest_pos(),
            input.pointer.primary_down(),
            input.modifiers,
            input.stable_dt.min(0.1),
        )
    });

    // the view: what is kept, then what this frame asks of it
    let mut span = editor.anim.view.map(|span| limited(span, extent, min_len));
    let now = span.unwrap_or_else(|| limited(fit(extent), extent, min_len));
    let at = |span: (f32, f32)| View {
        start: span.0,
        end: span.1,
        left: times.left(),
        width: times.width(),
    };
    let hovered = ui.rect_contains_pointer(area);
    if hovered && let Some(pointer) = pointer {
        let (zoom, scroll) = ui.input(|input| (input.zoom_delta(), input.smooth_scroll_delta.x));
        if (zoom - 1.0).abs() > 1e-4 {
            let around = at(now).time_at(pointer.x.max(times.left()));
            span = Some(zoomed(span.unwrap_or(now), around, zoom, extent, min_len));
        } else if scroll.abs() > 0.0 {
            let by = -scroll / at(now).per_second();
            span = Some(panned(span.unwrap_or(now), by, extent, min_len));
        }
    }
    // the middle button takes the view along
    let (pressed, held, moved) = ui.input(|input| {
        (
            input.pointer.button_pressed(PointerButton::Middle),
            input.pointer.button_down(PointerButton::Middle),
            input.pointer.delta().x,
        )
    });
    let mut panning = ui
        .data(|data| data.get_temp::<bool>(pan_id))
        .unwrap_or(false);
    panning = held && (panning || (pressed && hovered));
    ui.data_mut(|data| data.insert_temp(pan_id, panning));
    if panning && moved != 0.0 {
        let by = -moved / at(span.unwrap_or(now)).per_second();
        span = Some(panned(span.unwrap_or(now), by, extent, min_len));
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    // a drag near an edge moves the view along
    if drag.is_some()
        && down
        && let Some(pointer) = pointer
    {
        let over = if pointer.x > times.right() - EDGE {
            pointer.x - (times.right() - EDGE)
        } else if pointer.x < times.left() + EDGE {
            pointer.x - (times.left() + EDGE)
        } else {
            0.0
        };
        if over != 0.0 {
            let by = over.clamp(-60.0, 60.0) * 10.0 * dt / at(span.unwrap_or(now)).per_second();
            span = Some(panned(span.unwrap_or(now), by, extent, min_len));
            ui.ctx().request_repaint();
        }
    }
    // the playhead stays in sight when it goes somewhere
    let time = editor.anim.time;
    let last = ui.data(|data| data.get_temp::<f32>(time_id));
    ui.data_mut(|data| data.insert_temp(time_id, time));
    let went = last.is_some_and(|last| (last - time).abs() > 1e-6);
    if went && let Some(shown) = span {
        let out = time < shown.0 || time > shown.1;
        if editor.anim.playing {
            if editor.anim.follow && out {
                let len = shown.1 - shown.0;
                let start = time - len * 0.1;
                span = Some(limited((start, start + len), extent, min_len));
            }
        } else if out {
            span = Some(revealing(shown, time, extent, min_len));
        }
    }
    editor.anim.view = span;
    let view = at(span.unwrap_or(now));

    // a drag of keys, they only move when it ends
    let first = editor
        .anim
        .keys
        .iter()
        .map(|(_, time)| *time)
        .fold(f32::INFINITY, f32::min);
    let mut shift = 0.0;
    if let Some(Drag::Move { from }) = drag {
        if let Some(pointer) = pointer
            && first.is_finite()
        {
            shift = snap(view.time_at(pointer.x) - from, frame_rate).max(-first);
        }
        if cancelled {
            drag = None;
            shift = 0.0;
        } else if !down {
            if modifiers.alt {
                editor.duplicate_keys(shift);
            } else {
                editor.move_keys(shift);
            }
            drag = None;
            shift = 0.0;
        } else {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
    }
    let copying = shift != 0.0 && modifiers.alt;
    let picked = editor.anim.keys.clone();

    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, theme::BG);
    let grid = painter.with_clip_rect(times);
    // what lies outside the clip
    let shade = Color32::from_black_alpha(70);
    let zero = view.x_of(0.0);
    if zero > times.left() {
        let before = Rect::from_min_max(times.min, Pos2::new(zero, times.bottom()));
        grid.rect_filled(before, 0.0, shade);
    }
    let end = view.x_of(duration);
    if end < times.right() {
        let after = Rect::from_min_max(Pos2::new(end.max(times.left()), ruler.bottom()), times.max);
        grid.rect_filled(after, 0.0, shade);
    }

    // ruler
    painter.rect_filled(ruler, 0.0, theme::SURFACE);
    let step = label_step(view.per_second(), frame_rate, editor.anim.in_frames);
    let frame = view.per_second() / frame_rate;
    if frame >= 5.0 {
        let from = (view.start * frame_rate).floor().max(0.0) as i64;
        let to = (view.end * frame_rate).ceil() as i64;
        for index in from..=to.min(from + 4000) {
            let x = view.x_of(index as f32 / frame_rate);
            let tick = Stroke::new(1.0, theme::BORDER);
            grid.vline(x, ruler.bottom() - 4.0..=ruler.bottom(), tick);
        }
    }
    let from = (view.start / step).floor() as i64;
    let to = (view.end / step).ceil() as i64;
    for index in from..=to.min(from + 2000) {
        let time = index as f32 * step;
        if time < -1e-4 {
            continue;
        }
        let x = view.x_of(time);
        let line = Stroke::new(1.0, theme::BORDER);
        grid.vline(x, ruler.bottom() - 8.0..=ruler.bottom(), line);
        grid.vline(
            x,
            lane.bottom()..=bar.top(),
            Stroke::new(1.0, theme::BORDER.gamma_multiply(0.4)),
        );
        grid.text(
            Pos2::new(x + 3.0, ruler.top() + 3.0),
            Align2::LEFT_TOP,
            label(time, step, frame_rate, editor.anim.in_frames),
            FontId::proportional(10.5),
            theme::TEXT_WEAK,
        );
    }
    if (times.left()..=times.right()).contains(&end) {
        grid.vline(
            end,
            ruler.top()..=bar.top(),
            Stroke::new(1.0, theme::TEXT_WEAK),
        );
    }
    let scrub = ui
        .interact(ruler, ui.id().with("ruler"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if (scrub.dragged() || scrub.clicked())
        && let Some(pointer) = scrub.interact_pointer_pos()
    {
        editor.anim.playing = false;
        editor.seek_clip(editor.clip_frame(view.time_at(pointer.x)));
    }

    // the corner: which bones have a row
    let corner = Rect::from_min_size(area.min, Vec2::new(NAMES, RULER));
    ui.put(
        corner.shrink2(Vec2::new(4.0, 1.0)),
        egui::TextEdit::singleline(&mut editor.anim.track_filter)
            .hint_text(format!("{}  Filter bones", icon::MAGNIFYING_GLASS))
            .desired_width(NAMES - 8.0),
    );

    events(ui, editor, &painter, lane, &view, cancelled);
    painter.text(
        Pos2::new(area.left() + 8.0, lane.center().y),
        Align2::LEFT_CENTER,
        "Events",
        FontId::proportional(10.5),
        theme::TEXT_WEAK,
    );

    // one row for the keys of all bones
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(area.left(), sums.top()), sums.max),
        0.0,
        theme::SURFACE.gamma_multiply(0.7),
    );
    let shown = if hidden > 0 {
        format!("All keys  ·  {hidden} hidden")
    } else {
        "All keys".to_owned()
    };
    painter.text(
        Pos2::new(area.left() + 8.0, sums.center().y),
        Align2::LEFT_CENTER,
        shown,
        FontId::proportional(11.5),
        theme::TEXT_WEAK,
    );
    let (all, all_times) = (&made.all, &made.all_times);
    let at_time = |time: f32| -> Vec<(usize, f32)> {
        rows.iter()
            .filter_map(|row| Some((row.track, key_at(&row.keys, time)?)))
            .collect()
    };
    let sum = ui.interact(sums, ui.id().with("all keys"), Sense::click_and_drag());
    let over_sum = sum
        .hover_pos()
        .and_then(|pointer| nearest(all_times, &view, pointer.x, KEY_REACH));
    {
        let keys = painter.with_clip_rect(sums);
        for (time, count) in all {
            // a time is selected when every key at it is
            let on = !picked.is_empty() && {
                let whole = at_time(*time);
                !whole.is_empty() && whole.iter().all(|(track, at)| has(&picked, *track, *at))
            };
            let x = view.x_of(if on { *time + shift } else { *time });
            if x < sums.left() - 8.0 || x > sums.right() + 8.0 {
                continue;
            }
            let hot = over_sum.is_some_and(|over| (over - *time).abs() <= SAME_TIME);
            let color = if on {
                theme::ACCENT
            } else if hot {
                theme::TEXT_STRONG
            } else {
                theme::TEXT
            };
            let reach = if hot || *count > 1 { 4.5 } else { 3.5 };
            diamond(&keys, Pos2::new(x, sums.center().y), reach, color);
        }
    }
    if let Some(over) = over_sum {
        let count = at_time(over).len();
        let frame = (over * frame_rate).round() as i64;
        sum.clone()
            .on_hover_text_at_pointer(format!("{count} key(s)  ·  {over:.3} s  ·  frame {frame}"));
    }
    let origin = ui.input(|input| input.pointer.press_origin());
    if sum.drag_started_by(PointerButton::Primary) {
        let taken = origin.and_then(|origin| nearest(all_times, &view, origin.x, KEY_REACH));
        if let Some(time) = taken {
            let whole = at_time(time);
            if !whole.iter().all(|(track, at)| has(&picked, *track, *at)) {
                select(editor, whole, modifiers.shift, false);
            }
            drag = Some(Drag::Move { from: time });
        }
    } else if sum.clicked() {
        match over_sum {
            Some(time) => select(editor, at_time(time), modifiers.shift, modifiers.command),
            None => editor.anim.keys.clear(),
        }
    }

    // the rows of the bones
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
    egui::ScrollArea::vertical()
        .id_salt("tracks")
        .auto_shrink(false)
        .show(&mut child, |ui| {
            let height = (rows.len() as f32 * ROW).max(ui.available_height());
            let (content, response) =
                ui.allocate_exact_size(Vec2::new(body.width(), height), Sense::click_and_drag());
            let top = content.top();
            let clip = ui.clip_rect().intersect(body);
            let painter = ui.painter().with_clip_rect(clip);
            let keys = painter.with_clip_rect(clip.intersect(times));
            let row_at = |y: f32| -> Option<usize> {
                let index = ((y - top) / ROW).floor();
                (index >= 0.0 && (index as usize) < rows.len()).then_some(index as usize)
            };
            let in_times = |pointer: Pos2| pointer.x >= times.left();

            if rows.is_empty() {
                let text = if hidden > 0 {
                    "No bone with a key matches the filter."
                } else {
                    "No keys yet. Select a bone and press K, move it in the viewport \
                     or double click a row here."
                };
                painter.text(
                    clip.center(),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(12.0),
                    theme::TEXT_WEAK,
                );
            }

            // the box that selects, in time and height so it holds while the view moves
            let mut boxed: Option<(f32, f32, f32, f32)> = None;
            if let Some(Drag::Box { time, y }) = drag
                && let Some(pointer) = pointer
            {
                let other = view.time_at(pointer.x.clamp(times.left(), times.right()));
                let here = pointer.y - top;
                boxed = Some((time.min(other), time.max(other), y.min(here), y.max(here)));
                if pointer.y > clip.bottom() - EDGE {
                    ui.scroll_with_delta(Vec2::new(0.0, -500.0 * dt));
                    ui.ctx().request_repaint();
                } else if pointer.y < clip.top() + EDGE {
                    ui.scroll_with_delta(Vec2::new(0.0, 500.0 * dt));
                    ui.ctx().request_repaint();
                }
            }
            let in_box = |row: usize, time: f32| {
                boxed.is_some_and(|(from, to, low, high)| {
                    let band = row as f32 * ROW;
                    time >= from - SAME_TIME
                        && time <= to + SAME_TIME
                        && band + ROW * 0.5 >= low
                        && band + ROW * 0.5 <= high
                })
            };

            let hover = response.hover_pos().filter(|_| drag.is_none());
            let hover_key = hover
                .filter(|pointer| in_times(*pointer))
                .and_then(|pointer| {
                    let row = row_at(pointer.y)?;
                    let key = nearest(&rows[row].keys, &view, pointer.x, KEY_REACH)?;
                    Some((row, key))
                });
            let selected = editor
                .anim
                .selected
                .and_then(|bone| editor.anim.bones.get(bone))
                .map(|bone| bone.name.clone());

            let from = ((clip.top() - top) / ROW).floor().max(0.0) as usize;
            let to = (((clip.bottom() - top) / ROW).ceil().max(0.0) as usize).min(rows.len());
            for (index, row) in rows.iter().enumerate().take(to).skip(from) {
                let band = Rect::from_min_size(
                    Pos2::new(content.left(), top + index as f32 * ROW),
                    Vec2::new(content.width(), ROW),
                );
                let active = selected.as_deref() == Some(row.name.as_str());
                if active {
                    painter.rect_filled(band, 0.0, theme::ACCENT_SOFT);
                } else if hover.is_some_and(|pointer| band.contains(pointer)) {
                    painter.rect_filled(band, 0.0, theme::SURFACE_HOVER.gamma_multiply(0.5));
                } else if index % 2 == 1 {
                    painter.rect_filled(band, 0.0, theme::SURFACE.gamma_multiply(0.4));
                }
                let names = Rect::from_min_size(band.min, Vec2::new(NAMES - 4.0, ROW));
                let color = if !row.known {
                    theme::TEXT_WEAK
                } else if active {
                    theme::TEXT_STRONG
                } else {
                    theme::TEXT
                };
                painter.with_clip_rect(names.intersect(clip)).text(
                    Pos2::new(
                        band.left() + 8.0 + row.depth as f32 * INDENT,
                        band.center().y,
                    ),
                    Align2::LEFT_CENTER,
                    &row.name,
                    FontId::proportional(11.5),
                    color,
                );
                for key in &row.keys {
                    let on = has(&picked, row.track, *key);
                    let hot = hover_key
                        .is_some_and(|(at, time)| at == index && (time - *key).abs() <= SAME_TIME);
                    let (low, high) = (times.left() - 8.0, times.right() + 8.0);
                    let y = band.center().y;
                    if on && shift != 0.0 {
                        // while it is dragged a key shows where it will land
                        let x = view.x_of(*key + shift);
                        if x >= low && x <= high {
                            diamond(&keys, Pos2::new(x, y), 4.5, theme::ACCENT);
                        }
                        if !copying {
                            continue;
                        }
                    }
                    let x = view.x_of(*key);
                    if x < low || x > high {
                        continue;
                    }
                    let color = if on || in_box(index, *key) {
                        theme::ACCENT
                    } else if hot {
                        theme::TEXT_STRONG
                    } else if row.known {
                        theme::TEXT
                    } else {
                        theme::TEXT_WEAK
                    };
                    diamond(&keys, Pos2::new(x, y), if hot { 5.0 } else { 4.0 }, color);
                }
            }

            if let Some((from, to, low, high)) = boxed {
                let rect = Rect::from_min_max(
                    Pos2::new(view.x_of(from), top + low),
                    Pos2::new(view.x_of(to), top + high),
                );
                keys.rect_filled(rect, 0.0, theme::ACCENT_SOFT.gamma_multiply(0.5));
                keys.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(1.0, theme::ACCENT),
                    egui::StrokeKind::Inside,
                );
                if cancelled {
                    drag = None;
                } else if !down {
                    let found: Vec<(usize, f32)> = rows
                        .iter()
                        .enumerate()
                        .flat_map(|(index, row)| {
                            let inside = row.keys.iter().filter(move |key| in_box(index, **key));
                            inside.map(|key| (row.track, *key))
                        })
                        .collect();
                    select(editor, found, modifiers.shift || modifiers.command, false);
                    drag = None;
                }
            } else if matches!(drag, Some(Drag::Box { .. })) && (!down || cancelled) {
                drag = None;
            }

            // what the pointer is over
            if let Some((row, key)) = hover_key {
                let frame = (key * frame_rate).round() as i64;
                let name = &rows[row].name;
                response
                    .clone()
                    .on_hover_text_at_pointer(format!("{name}  ·  {key:.3} s  ·  frame {frame}"));
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            } else if let Some(pointer) = hover
                && !in_times(pointer)
                && let Some(row) = row_at(pointer.y)
                && !rows[row].known
            {
                response
                    .clone()
                    .on_hover_text_at_pointer("The model on the stage has no bone of this name.");
            }

            let spot = |pointer: Pos2| -> (Option<usize>, Option<f32>) {
                let row = row_at(pointer.y);
                let key = row
                    .filter(|_| in_times(pointer))
                    .and_then(|row| nearest(&rows[row].keys, &view, pointer.x, KEY_REACH));
                (row, key)
            };
            if response.drag_started_by(PointerButton::Primary)
                && let Some(origin) = origin
            {
                match spot(origin) {
                    (Some(row), Some(key)) => {
                        let track = rows[row].track;
                        if !has(&picked, track, key) {
                            select(
                                editor,
                                vec![(track, key)],
                                modifiers.shift,
                                modifiers.command,
                            );
                        }
                        select_row(editor, &rows[row]);
                        drag = Some(Drag::Move { from: key });
                    }
                    _ if in_times(origin) => {
                        drag = Some(Drag::Box {
                            time: view.time_at(origin.x),
                            y: origin.y - top,
                        });
                    }
                    _ => {}
                }
            } else if response.double_clicked()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                match spot(pointer) {
                    (Some(row), None) if in_times(pointer) => {
                        let time = editor.clip_frame(view.time_at(pointer.x));
                        key_row(editor, &rows[row].name, rows[row].shape.as_ref(), time);
                    }
                    (Some(row), None) => editor.select_track_keys(rows[row].track, modifiers.shift),
                    _ => {}
                }
            } else if response.clicked()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let adding = modifiers.shift || modifiers.command;
                match spot(pointer) {
                    (Some(row), Some(key)) => {
                        let keys = vec![(rows[row].track, key)];
                        select(editor, keys, modifiers.shift, modifiers.command);
                        select_row(editor, &rows[row]);
                    }
                    (Some(row), None) => {
                        select_row(editor, &rows[row]);
                        if !adding {
                            editor.anim.keys.clear();
                        }
                    }
                    _ if !adding => editor.anim.keys.clear(),
                    _ => {}
                }
            }
            if response.secondary_clicked()
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let (row, key) = spot(pointer);
                if let (Some(row), Some(key)) = (row, key)
                    && !has(&picked, rows[row].track, key)
                {
                    select(editor, vec![(rows[row].track, key)], false, false);
                }
                let menu = Menu {
                    bone: row.map(|row| (rows[row].track, rows[row].name.clone())),
                    shape: row.and_then(|row| rows[row].shape.clone()),
                    time: editor.clip_frame(view.time_at(pointer.x.max(times.left()))),
                };
                ui.data_mut(|data| data.insert_temp(menu_id, menu));
            }
            let menu = ui.data(|data| data.get_temp::<Menu>(menu_id));
            response.context_menu(|ui| {
                if let Some(menu) = &menu {
                    key_menu(ui, editor, menu, frame_rate);
                }
            });
        });

    // the playhead over everything
    let x = view.x_of(editor.anim.time);
    if x >= times.left() - 1.0 && x <= times.right() + 1.0 {
        let line = ui.painter_at(Rect::from_min_max(
            ruler.min,
            Pos2::new(times.right(), bar.top()),
        ));
        line.vline(x, ruler.top()..=bar.top(), Stroke::new(1.5, theme::ACCENT));
        let head = Rect::from_center_size(Pos2::new(x, ruler.top() + 4.0), Vec2::new(9.0, 8.0));
        line.rect_filled(head, 2.0, theme::ACCENT);
    }
    // names and keys are two columns
    painter.vline(
        times.left(),
        area.top()..=area.bottom(),
        Stroke::new(1.0, theme::BORDER),
    );

    overview(ui, editor, &painter, bar, &view, extent, min_len, duration);

    editor.anim.key_drag = drag.is_some();
    ui.data_mut(|data| match drag {
        Some(drag) => {
            data.insert_temp(drag_id, drag);
        }
        None => {
            data.remove::<Drag>(drag_id);
        }
    });
}

fn transport(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    duration: f32,
    frame_rate: f32,
    extent: f32,
    min_len: f32,
) {
    ui.horizontal(|ui| {
        if theme::icon_button(ui, icon::SKIP_BACK, "To the start  (Home)").clicked() {
            editor.seek_clip(0.0);
        }
        if theme::icon_button(ui, icon::CARET_LINE_LEFT, "To the key before  (Down)").clicked() {
            editor.step_key(false);
        }
        let (symbol, tip) = if editor.anim.playing {
            (icon::PAUSE, "Pause  (Space)")
        } else {
            (icon::PLAY, "Play  (Space)")
        };
        if theme::icon_button(ui, symbol, tip).clicked() {
            editor.toggle_clip();
        }
        if theme::icon_button(ui, icon::CARET_LINE_RIGHT, "To the next key  (Up)").clicked() {
            editor.step_key(true);
        }
        if theme::icon_button(ui, icon::SKIP_FORWARD, "To the end  (End)").clicked() {
            editor.seek_clip(duration);
        }
        theme::divider(ui);
        let frame = (editor.anim.time * frame_rate).round() as i64;
        ui.colored_label(
            theme::TEXT_WEAK,
            format!(
                "{:.2} / {duration:.2} s  ·  frame {frame}",
                editor.anim.time
            ),
        );
        ui.add(
            egui::DragValue::new(&mut editor.anim.speed)
                .speed(0.01)
                .range(0.05..=4.0)
                .suffix("×"),
        )
        .on_hover_text("How fast the clip plays here");
        theme::divider(ui);
        let views = [
            (icon::ROWS, "Keys of all bones"),
            (icon::CHART_LINE, "Curves of the selected bone"),
        ];
        if let Some(index) =
            theme::segmented(ui, "timeline view", editor.anim.graph as usize, &views)
        {
            editor.anim.graph = index == 1;
        }
        if editor.anim.graph {
            return;
        }
        theme::divider(ui);
        let now = editor
            .anim
            .view
            .unwrap_or_else(|| limited(fit(extent), extent, min_len));
        let around = editor.anim.time.clamp(now.0, now.1);
        let out = theme::icon_button(
            ui,
            icon::MAGNIFYING_GLASS_MINUS,
            "Show more time  (Ctrl + scroll)",
        );
        if out.clicked() {
            editor.anim.view = Some(zoomed(now, around, 1.0 / 1.5, extent, min_len));
        }
        let closer = theme::icon_button(
            ui,
            icon::MAGNIFYING_GLASS_PLUS,
            "Show less time  (Ctrl + scroll)",
        );
        if closer.clicked() {
            editor.anim.view = Some(zoomed(now, around, 1.5, extent, min_len));
        }
        let whole = theme::icon_button(
            ui,
            icon::ARROWS_OUT_LINE_HORIZONTAL,
            "Show the whole clip.\nShift + scroll or the middle button move along it.",
        );
        if whole.clicked() {
            editor.anim.view = None;
        }
        theme::icon_toggle(
            ui,
            &mut editor.anim.follow,
            icon::CROSSHAIR,
            "Keep the playhead in view while the clip plays",
        );
        theme::icon_toggle(
            ui,
            &mut editor.anim.in_frames,
            icon::HASH,
            "Count frames on the ruler, not seconds",
        );
    });
}

/// What became of the file of the clip, when it is not what the editor holds.
fn banner(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.clip_doc() else { return };
    let (text, again, keep) = match doc.disk {
        Disk::Same => return,
        Disk::Gone => ("The file of this clip is gone.", None, "Write it again"),
        Disk::Changed => (
            "The file was changed outside the editor, and so was the clip in here.",
            Some("Take the file"),
            "Keep mine",
        ),
        Disk::Broken => (
            "The file was changed outside the editor into something that can not be read.",
            Some("Try again"),
            "Keep mine",
        ),
    };
    let gone = doc.disk == Disk::Gone;
    ui.horizontal(|ui| {
        ui.colored_label(theme::WARN, format!("{}  {text}", icon::WARNING));
        if let Some(again) = again
            && ui
                .button(again)
                .on_hover_text("Reads the file. Undo brings back what is here now.")
                .clicked()
        {
            editor.reload_open_clip();
        }
        if ui
            .button(keep)
            .on_hover_text("Writes the clip as it is here over the file.")
            .clicked()
        {
            editor.rewrite_open_clip();
        }
        if gone && ui.button("Close").clicked() {
            editor.close_clip();
        }
    });
}

fn key_menu(ui: &mut egui::Ui, editor: &mut Editor, menu: &Menu, frame_rate: f32) {
    let frame = (menu.time * frame_rate).round() as i64;
    let some = !editor.anim.keys.is_empty();
    if let Some((track, bone)) = &menu.bone {
        if ui.button(format!("Key {bone} at frame {frame}")).clicked() {
            key_row(editor, bone, menu.shape.as_ref(), menu.time);
            ui.close();
        }
        if ui.button(format!("Select the keys of {bone}")).clicked() {
            editor.select_track_keys(*track, false);
            ui.close();
        }
        ui.separator();
    }
    if ui.add_enabled(some, egui::Button::new("Copy")).clicked() {
        editor.copy_keys();
        ui.close();
    }
    let paste = egui::Button::new(format!("Paste at frame {frame}"));
    if ui
        .add_enabled(!editor.anim.copied.is_empty(), paste)
        .clicked()
    {
        editor.seek_clip(menu.time);
        editor.paste_keys();
        ui.close();
    }
    if ui
        .add_enabled(some, egui::Button::new("Delete  (Del)"))
        .clicked()
    {
        editor.delete_keys();
        ui.close();
    }
    ui.separator();
    if ui.button("Select all").clicked() {
        editor.select_all_keys();
        ui.close();
    }
    if ui.button(format!("Playhead to frame {frame}")).clicked() {
        editor.anim.playing = false;
        editor.seek_clip(menu.time);
        ui.close();
    }
    if ui.button(format!("Event at frame {frame}")).clicked() {
        editor.add_event(menu.time);
        ui.close();
    }
}

/// The lane of the markers the game is told about.
fn events(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    painter: &egui::Painter,
    lane: Rect,
    view: &View,
    cancelled: bool,
) {
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(lane.left() - NAMES, lane.top()), lane.max),
        0.0,
        theme::SURFACE.gamma_multiply(0.6),
    );
    let marks: Vec<(f32, String)> = editor
        .clip()
        .map(|clip| {
            let events = clip.events.iter();
            events
                .map(|event| (event.time, event.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let at = |x: f32| {
        marks
            .iter()
            .enumerate()
            .map(|(index, (time, _))| (index, (view.x_of(*time) - x).abs()))
            .filter(|(_, away)| *away <= EVENT_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    };
    let id = ui.id().with("events");
    let response = ui
        .interact(lane, id, Sense::click_and_drag())
        .on_hover_text("Double click to add an event, drag one to move it");
    let mut held = ui.data(|data| data.get_temp::<EventDrag>(id));
    if response.drag_started_by(PointerButton::Primary) {
        let origin = ui.input(|input| input.pointer.press_origin());
        if let Some(index) = origin.and_then(|origin| at(origin.x)) {
            editor.anim.event = Some(index);
            editor.anim.keys.clear();
            editor.begin_clip_change();
            held = Some(EventDrag {
                index,
                from: marks[index].0,
                live: true,
            });
        }
    }
    if let Some(drag) = &mut held {
        let set = |editor: &mut Editor, time: f32| {
            editor.change_clip(|clip| {
                if let Some(event) = clip.events.get_mut(drag.index) {
                    event.time = time;
                }
            });
        };
        if drag.live && cancelled {
            // back to where it was, the step that was begun comes to nothing
            set(editor, drag.from);
            editor.end_clip_change();
            drag.live = false;
        } else if drag.live
            && response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let time = editor.clip_frame(view.time_at(pointer.x));
            set(editor, time);
        }
        if !response.dragged() {
            if drag.live {
                editor.end_clip_change();
            }
            held = None;
        }
    } else if response.double_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && at(pointer.x).is_none()
    {
        editor.add_event(editor.clip_frame(view.time_at(pointer.x)));
    } else if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        editor.anim.event = at(pointer.x);
    }
    ui.data_mut(|data| match held {
        Some(held) => {
            data.insert_temp(id, held);
        }
        None => {
            data.remove::<EventDrag>(id);
        }
    });

    let marks = editor
        .clip()
        .map(|clip| clip.events.as_slice())
        .unwrap_or(&[]);
    let clipped = painter.with_clip_rect(lane);
    for (index, event) in marks.iter().enumerate() {
        let x = view.x_of(event.time);
        if x < lane.left() - 60.0 || x > lane.right() + 8.0 {
            continue;
        }
        let on = editor.anim.event == Some(index);
        let color = if on { theme::ACCENT } else { theme::WARN };
        diamond(
            &clipped,
            Pos2::new(x, lane.center().y),
            if on { 5.5 } else { 4.5 },
            color,
        );
        clipped.text(
            Pos2::new(x + 8.0, lane.center().y),
            Align2::LEFT_CENTER,
            &event.name,
            FontId::proportional(10.0),
            theme::TEXT_WEAK,
        );
    }
}

/// The bar at the bottom: where the view lies within the clip.
#[allow(clippy::too_many_arguments)]
fn overview(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    painter: &egui::Painter,
    bar: Rect,
    view: &View,
    extent: f32,
    min_len: f32,
    duration: f32,
) {
    let low = view.start.min(-0.02 * extent);
    let high = view.end.max(1.03 * extent);
    let scale = bar.width() / (high - low).max(1e-6);
    let x_of = |time: f32| bar.left() + (time - low) * scale;
    painter.rect_filled(bar, 0.0, theme::SURFACE.gamma_multiply(0.6));
    let clip = Rect::from_min_max(
        Pos2::new(x_of(0.0), bar.top() + 3.0),
        Pos2::new(x_of(duration), bar.bottom() - 3.0),
    );
    painter.rect_filled(clip, 1.0, theme::BORDER);
    let thumb = Rect::from_min_max(
        Pos2::new(x_of(view.start), bar.top() + 1.0),
        Pos2::new(x_of(view.end), bar.bottom() - 1.0),
    );
    let response = ui
        .interact(bar, ui.id().with("overview"), Sense::click_and_drag())
        .on_hover_text("The part of the clip in view. Drag to move along it.");
    let color = if response.dragged() || response.hovered() {
        theme::TEXT_WEAK
    } else {
        theme::TEXT_WEAK.gamma_multiply(0.6)
    };
    painter.rect_filled(thumb, 3.0, color.gamma_multiply(0.5));
    painter.vline(
        x_of(editor.anim.time),
        bar.top()..=bar.bottom(),
        Stroke::new(1.0, theme::ACCENT),
    );
    let span = (view.start, view.end);
    if response.dragged() {
        let by = response.drag_delta().x / scale;
        if by != 0.0 {
            editor.anim.view = Some(panned(span, by, extent, min_len));
        }
    } else if response.clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && !thumb.contains(pointer)
    {
        // the view goes to where the click was
        let middle = low + (pointer.x - bar.left()) / scale;
        let by = middle - (view.start + view.end) * 0.5;
        editor.anim.view = Some(panned(span, by, extent, min_len));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(start: f32, end: f32) -> View {
        View {
            start,
            end,
            left: 100.0,
            width: 400.0,
        }
    }

    #[test]
    fn times_and_pixels_are_two_ways_of_the_same() {
        let view = view(1.0, 3.0);
        assert_eq!(view.x_of(1.0), 100.0);
        assert_eq!(view.x_of(3.0), 500.0);
        assert!((view.time_at(view.x_of(2.25)) - 2.25).abs() < 1e-5);
        // a span without a length is no division by zero
        let flat = super::View { end: 1.0, ..view };
        assert!(flat.x_of(1.5).is_finite());
    }

    #[test]
    fn zoom_holds_the_time_under_the_pointer() {
        let span = (0.0, 4.0);
        let closer = zoomed(span, 1.0, 2.0, 4.0, 0.1);
        assert!((closer.1 - closer.0 - 2.0).abs() < 1e-5);
        // a quarter in before, a quarter in after
        assert!((closer.0 - 0.5).abs() < 1e-5);
        // nothing gets closer than the least length
        let closest = zoomed(span, 1.0, 1000.0, 4.0, 0.1);
        assert!((closest.1 - closest.0 - 0.1).abs() < 1e-5);
        // a factor that is no number changes nothing
        assert_eq!(zoomed(span, 1.0, f32::NAN, 4.0, 0.1), span);
        assert_eq!(zoomed(span, 1.0, 0.0, 4.0, 0.1), span);
    }

    #[test]
    fn the_view_stays_near_the_clip() {
        // far out and far away both end at the limits
        let wide = zoomed((0.0, 4.0), 2.0, 0.001, 4.0, 0.1);
        assert!(wide.1 - wide.0 <= 8.0 * 1.05 + 1e-4);
        let left = panned((0.0, 2.0), -100.0, 4.0, 0.1);
        assert!((left.0 + 0.1).abs() < 1e-5);
        assert!((left.1 - left.0 - 2.0).abs() < 1e-5);
        let right = panned((0.0, 2.0), 100.0, 4.0, 0.1);
        assert!((right.1 - 8.0).abs() < 1e-4);
        // nonsense is put right
        let mended = limited((f32::NAN, f32::INFINITY), 4.0, 0.1);
        assert!(mended.0.is_finite() && mended.1 > mended.0);
        let turned = limited((3.0, 1.0), 4.0, 0.1);
        assert!(turned.1 > turned.0);
        // a clip without a length still has a view
        assert_eq!(extent(0.0, 0.0), 1.0);
        assert_eq!(extent(f32::NAN, 0.0), 1.0);
        assert_eq!(extent(1.0, 2.5), 2.5);
        let whole = limited(fit(1.0), 1.0, 0.1);
        assert!(whole.0 < 0.0 && whole.1 > 1.0);
    }

    #[test]
    fn the_playhead_is_shown_with_the_least_move() {
        let span = (1.0, 3.0);
        assert_eq!(revealing(span, 2.0, 10.0, 0.1), span);
        let later = revealing(span, 4.0, 10.0, 0.1);
        assert!((later.1 - 4.1).abs() < 1e-5);
        let sooner = revealing(span, 0.5, 10.0, 0.1);
        assert!((sooner.0 - 0.4).abs() < 1e-5);
    }

    #[test]
    fn labels_keep_their_distance() {
        // 400 pixels a second: a label every quarter of a second
        assert_eq!(label_step(400.0, 30.0, false), 0.25);
        assert_eq!(label_step(4.0, 30.0, false), 30.0);
        // frames come in round numbers of frames
        let step = label_step(400.0, 30.0, true);
        assert!((step * 30.0 - 5.0).abs() < 1e-4);
        // far out the widest step is taken, there is always one
        assert_eq!(label_step(0.0001, 30.0, false), 3600.0);
        assert_eq!(label(1.5, 0.5, 30.0, false), "1.5s");
        assert_eq!(label(1.5, 0.5, 30.0, true), "45");
    }

    #[test]
    fn the_key_next_to_the_pointer_is_taken() {
        let view = view(0.0, 4.0);
        let keys = [0.0, 1.0, 1.04, 3.0];
        assert_eq!(nearest(&keys, &view, view.x_of(1.03), 6.0), Some(1.04));
        assert_eq!(nearest(&keys, &view, view.x_of(2.0), 6.0), None);
        assert_eq!(nearest(&[], &view, 0.0, 6.0), None);
        assert_eq!(snap(0.51, 30.0), 15.0 / 30.0);
    }

    #[test]
    fn keys_at_one_time_are_counted_together() {
        let row = |track, keys: &[f32]| Row {
            track,
            name: String::new(),
            depth: 0,
            known: true,
            shape: None,
            keys: keys.to_vec(),
        };
        let all = summary(&[row(0, &[0.0, 1.0]), row(1, &[1.0, 2.0])]);
        assert_eq!(all, vec![(0.0, 1), (1.0, 2), (2.0, 1)]);
    }
}
