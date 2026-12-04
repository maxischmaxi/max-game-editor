//! Timeline of the animation workspace: transport, ruler and the keys of every track.

use bevy_egui::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use mge_anim::{SAME_TIME, key_times};

use crate::{
    state::Editor,
    theme::{self, icon},
};

/// Width of the column with the bone names.
const NAMES: f32 = 190.0;
const RULER: f32 = 22.0;
const ROW: f32 = 20.0;
/// Room left and right of the clip so its first and last key can be grabbed.
const PAD: f32 = 10.0;
/// Distance in pixels the labels of the ruler keep at least.
const LABEL_GAP: f32 = 60.0;
/// Distance in pixels a key is grabbed from.
/// How near the pointer has to be to an event marker, in pixels.
const EVENT_REACH: f32 = 7.0;
const KEY_REACH: f32 = 5.0;

/// What a drag over the tracks does.
#[derive(Clone, Copy)]
enum Drag {
    /// Moves the selected keys, the grabbed one was at this time.
    Move(f32),
    /// Selects the keys in a box that began here.
    Box(Pos2),
}

/// What the pointer asked for, done once the clip is no longer borrowed.
enum Act {
    Bone(String),
    Select(Vec<(usize, f32)>, bool),
    Toggle(usize, f32),
    Move(f32),
}

pub fn timeline(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some((duration, frame_rate)) = editor
        .clip()
        .map(|clip| (clip.duration, clip.frame_rate.max(1.0)))
    else {
        ui.weak("Open a clip to see its keys.");
        return;
    };

    ui.horizontal(|ui| {
        if theme::icon_button(ui, icon::SKIP_BACK, "To the start").clicked() {
            editor.seek_clip(0.0);
        }
        let (glyph, tip) = if editor.anim.playing {
            (icon::PAUSE, "Pause (space)")
        } else {
            (icon::PLAY, "Play (space)")
        };
        if theme::icon_button(ui, glyph, tip).clicked() {
            editor.toggle_clip();
        }
        if theme::icon_button(ui, icon::SKIP_FORWARD, "To the end").clicked() {
            editor.seek_clip(duration);
        }
        theme::divider(ui);
        let frame = (editor.anim.time * frame_rate).round() as u32;
        let text = format!(
            "{:.2} / {:.2} s  ·  frame {frame}",
            editor.anim.time, duration
        );
        ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
        theme::divider(ui);
        ui.label(egui::RichText::new("Speed").color(theme::TEXT_WEAK));
        ui.add(
            egui::DragValue::new(&mut editor.anim.speed)
                .speed(0.01)
                .range(0.05..=4.0)
                .suffix("×"),
        );
        theme::divider(ui);
        let views = [
            (icon::ROWS, "Keys of all bones"),
            (icon::CHART_LINE, "Curves of the selected bone"),
        ];
        if let Some(view) =
            theme::segmented(ui, "timeline view", editor.anim.graph as usize, &views)
        {
            editor.anim.graph = view == 1;
        }
    });
    ui.add_space(4.0);
    if editor.anim.graph {
        super::curves::curves(ui, editor, duration, frame_rate);
        return;
    }

    let area = ui.available_rect_before_wrap();
    if area.width() < NAMES + 80.0 || area.height() < RULER + ROW {
        return;
    }
    let ruler = Rect::from_min_size(
        Pos2::new(area.left() + NAMES, area.top()),
        Vec2::new(area.width() - NAMES, RULER),
    );
    let span = (ruler.width() - 2.0 * PAD).max(1.0);
    let x_of = |time: f32| ruler.left() + PAD + time / duration.max(1e-6) * span;
    let time_at = |x: f32| ((x - ruler.left() - PAD) / span * duration).clamp(0.0, duration);

    // ruler, dragging it moves the playhead
    let response = ui.allocate_rect(ruler, Sense::click_and_drag());
    if let Some(pointer) = response.interact_pointer_pos() {
        editor.anim.playing = false;
        editor.seek_clip(editor.clip_frame(time_at(pointer.x)));
    }
    let painter = ui.painter_at(area);
    painter.rect_filled(ruler, 0.0, theme::BG);
    let steps = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0];
    let per_second = span / duration.max(1e-6);
    let step = steps
        .into_iter()
        .find(|step| step * per_second >= LABEL_GAP)
        .unwrap_or(60.0);
    let mut mark = 0.0;
    while mark <= duration + 1e-4 {
        let x = x_of(mark);
        painter.vline(
            x,
            (ruler.bottom() - 6.0)..=ruler.bottom(),
            Stroke::new(1.0, theme::BORDER),
        );
        painter.text(
            Pos2::new(x + 3.0, ruler.top() + 2.0),
            Align2::LEFT_TOP,
            format!("{mark:.2}"),
            FontId::proportional(10.0),
            theme::TEXT_WEAK,
        );
        mark += step;
    }

    let lane = Rect::from_min_size(
        Pos2::new(area.left(), ruler.bottom()),
        Vec2::new(area.width(), ROW),
    );
    events(ui, editor, &painter, lane, &x_of, &time_at);

    // tracks
    let body = Rect::from_min_max(Pos2::new(area.left(), lane.bottom()), area.max);
    let mut scroll = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let mut acts = Vec::new();
    let time = editor.anim.time;
    let add = ui.input(|input| input.modifiers.command || input.modifiers.shift);
    let pressed_at = ui.input(|input| input.pointer.press_origin());
    egui::ScrollArea::vertical()
        .id_salt("tracks")
        .auto_shrink(false)
        .show(&mut scroll, |ui| {
            let Some(clip) = editor.clip() else { return };
            let count = clip.tracks.len();
            let width = ui.available_width();
            let (rect, response) = ui.allocate_exact_size(
                Vec2::new(width, count as f32 * ROW),
                Sense::click_and_drag(),
            );
            let clip_rect = ui.clip_rect();
            let painter = ui.painter_at(rect.intersect(clip_rect));
            let first =
                (((clip_rect.top() - rect.top()) / ROW).floor().max(0.0) as usize).min(count);
            let last = (((clip_rect.bottom() - rect.top()) / ROW).ceil().max(0.0) as usize)
                .clamp(first, count);
            let row_at = |y: f32| ((y - rect.top()) / ROW).floor().max(0.0) as usize;
            let is_picked = |track: usize, key: f32| {
                editor
                    .anim
                    .keys
                    .iter()
                    .any(|(index, time)| *index == track && (time - key).abs() <= SAME_TIME)
            };
            // the key under a point, the nearest one within reach
            let key_at = |point: Pos2| {
                let index = row_at(point.y);
                let track = clip.tracks.get(index)?;
                key_times(track)
                    .into_iter()
                    .map(|key| (key, (x_of(key) - point.x).abs()))
                    .filter(|(_, away)| *away <= KEY_REACH)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(key, _)| (index, key))
            };

            let drag_id = ui.id().with("key_drag");
            let pointer = response.interact_pointer_pos();
            if response.drag_started()
                && let Some(start) = pressed_at.or(pointer)
            {
                let drag = match key_at(start) {
                    Some((index, key)) => {
                        if !is_picked(index, key) {
                            acts.push(Act::Select(vec![(index, key)], add));
                        }
                        Drag::Move(key)
                    }
                    None => Drag::Box(start),
                };
                ui.data_mut(|data| data.insert_temp(drag_id, drag));
            }
            let drag = ui.data(|data| data.get_temp::<Drag>(drag_id));
            // how far the selected keys are dragged, in whole frames
            let shift = match (drag, pointer) {
                (Some(Drag::Move(from)), Some(pointer)) => {
                    editor.clip_frame(time_at(pointer.x)) - from
                }
                _ => 0.0,
            };
            let boxed = match (drag, pointer) {
                (Some(Drag::Box(start)), Some(pointer)) => Some(Rect::from_two_pos(start, pointer)),
                _ => None,
            };

            let selected = editor
                .anim
                .selected
                .and_then(|index| editor.anim.bones.get(index))
                .map(|bone| bone.name.as_str());
            for index in first..last {
                let track = &clip.tracks[index];
                let top = rect.top() + index as f32 * ROW;
                let line = Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(width, ROW));
                let known = editor.anim.bones.iter().any(|bone| bone.name == track.bone);
                if selected == Some(track.bone.as_str()) {
                    painter.rect_filled(line, 0.0, theme::ACCENT_SOFT);
                } else if index % 2 == 1 {
                    painter.rect_filled(line, 0.0, theme::SURFACE.gamma_multiply(0.4));
                }
                let color = if known || editor.anim.bones.is_empty() {
                    theme::TEXT
                } else {
                    theme::TEXT_WEAK
                };
                painter
                    .with_clip_rect(Rect::from_min_size(line.min, Vec2::new(NAMES - 6.0, ROW)))
                    .text(
                        Pos2::new(line.left() + 6.0, line.center().y),
                        Align2::LEFT_CENTER,
                        &track.bone,
                        FontId::proportional(11.5),
                        color,
                    );
                // keys closer than a pixel fall onto one mark
                let mut before = f32::MIN;
                for key in key_times(track) {
                    let picked = is_picked(index, key);
                    let x = x_of(if picked { (key + shift).max(0.0) } else { key });
                    if !picked && x - before < 1.0 {
                        continue;
                    }
                    before = x;
                    let (size, color) = if picked {
                        (Vec2::new(5.0, ROW - 6.0), theme::ACCENT)
                    } else {
                        (Vec2::new(3.0, ROW - 10.0), key_color(known))
                    };
                    let mark = Rect::from_center_size(Pos2::new(x, line.center().y), size);
                    painter.rect_filled(mark, 1.0, color);
                }
            }
            if let Some(boxed) = boxed {
                painter.rect_filled(boxed, 0.0, theme::ACCENT_SOFT.gamma_multiply(0.5));
                painter.rect_stroke(
                    boxed,
                    0.0,
                    Stroke::new(1.0, theme::ACCENT),
                    egui::StrokeKind::Inside,
                );
            }

            if response.drag_stopped() {
                ui.data_mut(|data| data.remove::<Drag>(drag_id));
                if shift != 0.0 {
                    acts.push(Act::Move(shift));
                }
                if let Some(boxed) = boxed {
                    let rows =
                        row_at(boxed.top()).min(count)..(row_at(boxed.bottom()) + 1).min(count);
                    let mut keys = Vec::new();
                    for index in rows {
                        let inside = key_times(&clip.tracks[index])
                            .into_iter()
                            .filter(|key| (boxed.left()..=boxed.right()).contains(&x_of(*key)));
                        keys.extend(inside.map(|key| (index, key)));
                    }
                    acts.push(Act::Select(keys, add));
                }
            }
            if response.clicked()
                && let Some(pointer) = pointer
            {
                if let Some(track) = clip.tracks.get(row_at(pointer.y)) {
                    acts.push(Act::Bone(track.bone.clone()));
                }
                match key_at(pointer) {
                    Some((index, key)) if add => acts.push(Act::Toggle(index, key)),
                    Some(key) => acts.push(Act::Select(vec![key], false)),
                    None if !add => acts.push(Act::Select(Vec::new(), false)),
                    None => {}
                }
            }
        });
    for act in acts {
        match act {
            Act::Bone(name) => {
                editor.anim.selected = editor.anim.bones.iter().position(|bone| bone.name == name);
            }
            Act::Select(keys, add) => {
                if !add {
                    editor.anim.keys.clear();
                }
                for key in keys {
                    if !editor.anim.keys.contains(&key) {
                        editor.anim.keys.push(key);
                    }
                }
            }
            Act::Toggle(index, key) => {
                let keys = &mut editor.anim.keys;
                let before = keys.len();
                keys.retain(|(track, time)| *track != index || (time - key).abs() > SAME_TIME);
                if keys.len() == before {
                    keys.push((index, key));
                }
            }
            Act::Move(by) => editor.move_keys(by),
        }
    }

    // playhead over everything
    let x = x_of(time);
    painter.vline(
        x,
        ruler.top()..=area.bottom(),
        Stroke::new(1.5, theme::ACCENT),
    );
    painter.rect_filled(
        Rect::from_center_size(Pos2::new(x, ruler.top() + 4.0), Vec2::new(9.0, 8.0)),
        2.0,
        theme::ACCENT,
    );
}

/// The events of the clip: markers that can be picked, moved and added.
fn events(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    painter: &egui::Painter,
    lane: Rect,
    x_of: &dyn Fn(f32) -> f32,
    time_at: &dyn Fn(f32) -> f32,
) {
    painter.rect_filled(lane, 0.0, theme::SURFACE.gamma_multiply(0.6));
    painter.text(
        Pos2::new(lane.left() + 6.0, lane.center().y),
        Align2::LEFT_CENTER,
        "Events",
        FontId::proportional(11.5),
        theme::TEXT_WEAK,
    );
    let strip = Rect::from_min_max(Pos2::new(lane.left() + NAMES, lane.top()), lane.max);
    let response = ui
        .interact(strip, ui.id().with("events"), Sense::click_and_drag())
        .on_hover_text("Double click to add an event, drag one to move it");
    let marks: Vec<f32> = editor
        .clip()
        .map(|clip| clip.events.iter().map(|event| x_of(event.time)).collect())
        .unwrap_or_default();
    let at = |x: f32| {
        marks
            .iter()
            .enumerate()
            .map(|(index, mark)| (index, (mark - x).abs()))
            .filter(|(_, away)| *away <= EVENT_REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    };

    let drag_id = ui.id().with("event_drag");
    if response.drag_started()
        && let Some(press) = ui.input(|input| input.pointer.press_origin())
        && let Some(index) = at(press.x)
    {
        editor.anim.event = Some(index);
        editor.begin_clip_change();
        ui.data_mut(|data| data.insert_temp(drag_id, index));
    }
    if let Some(index) = ui.data(|data| data.get_temp::<usize>(drag_id)) {
        if let Some(pointer) = response.interact_pointer_pos() {
            let time = editor.clip_frame(time_at(pointer.x));
            editor.change_clip(|clip| {
                if let Some(event) = clip.events.get_mut(index) {
                    event.time = time;
                }
            });
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            editor.end_clip_change();
            ui.data_mut(|data| data.remove::<usize>(drag_id));
        }
    }
    if let Some(pointer) = response.interact_pointer_pos() {
        if response.double_clicked() && at(pointer.x).is_none() {
            editor.add_event(time_at(pointer.x));
        } else if response.clicked() {
            editor.anim.event = at(pointer.x);
        }
    }

    let Some(clip) = editor.clip() else { return };
    let painter = painter.with_clip_rect(strip);
    for (index, event) in clip.events.iter().enumerate() {
        let center = Pos2::new(x_of(event.time), lane.center().y);
        let picked = editor.anim.event == Some(index);
        let color = if picked { theme::ACCENT } else { theme::WARN };
        let reach = if picked { 6.0 } else { 5.0 };
        let corners = vec![
            center + Vec2::new(0.0, -reach),
            center + Vec2::new(reach, 0.0),
            center + Vec2::new(0.0, reach),
            center + Vec2::new(-reach, 0.0),
        ];
        painter.add(egui::Shape::convex_polygon(corners, color, Stroke::NONE));
        painter.text(
            center + Vec2::new(reach + 3.0, 0.0),
            Align2::LEFT_CENTER,
            &event.name,
            FontId::proportional(10.0),
            if picked {
                theme::TEXT
            } else {
                theme::TEXT_WEAK
            },
        );
    }
}

fn key_color(known: bool) -> Color32 {
    if known {
        theme::TEXT_STRONG
    } else {
        theme::TEXT_WEAK
    }
}
