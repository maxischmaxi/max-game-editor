//! The states of an animator as a graph, with its parameters and what is picked beside it.

use bevy::math::Vec2;
use bevy_egui::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use mge_anim::ParamValue;
use mge_format::{
    AnimatorDef, AssetRef, ConditionDef, ConditionTest, LayerDef, LevelDef, MotionDef, NamedRef,
    ParamDef, ParamKind, StateDef, SubMachineDef, TransitionDef, TransitionFrom,
};

use super::inspector::{drag, fill, grid, row};
use crate::anim_graph::{MachineState, Picked};
use crate::project;
use crate::state::Editor;
use crate::theme::{self, icon};

const SIDE: f32 = 230.0;
const PROPS: f32 = 270.0;
const NODE: egui::Vec2 = egui::vec2(150.0, 34.0);
const ANY: egui::Vec2 = egui::vec2(84.0, 26.0);
/// How near a click has to be to a transition, in points.
const REACH: f32 = 7.0;
/// How far the two directions between a pair of states are drawn apart.
const LANE: f32 = 7.0;
/// Height of the way down to the shown machine above the graph.
const CRUMBS: f32 = 22.0;

pub fn graph(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(def) = editor.animator_doc().map(|doc| doc.def.clone()) else {
        return files(ui, editor);
    };
    if editor.anim.machine.layer >= def.layers.len() {
        editor.show_layer(0);
        editor.anim.machine.picked = None;
    }
    editor.keep_graph_path();
    let path = editor.anim.machine.path.clone();
    let layer = def.layers.get(editor.anim.machine.layer);
    let level = layer.and_then(|layer| layer.level().at(&path));
    bar(ui, editor, &def);
    theme::divider(ui);

    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let left = Rect::from_min_max(full.min, egui::pos2(full.min.x + SIDE, full.max.y));
    let right = Rect::from_min_max(egui::pos2(full.max.x - PROPS, full.min.y), full.max);
    let middle = Rect::from_min_max(
        egui::pos2(left.max.x + 6.0, full.min.y),
        egui::pos2(right.min.x - 6.0, full.max.y),
    );
    let column = |ui: &mut egui::Ui, rect: Rect, salt: &str| {
        ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(salt))
    };

    let mut side = column(ui, left, "graph side");
    egui::ScrollArea::vertical()
        .id_salt("graph side")
        .auto_shrink(false)
        .show(&mut side, |ui| {
            params(ui, editor, &def);
            ui.add_space(8.0);
            clips(ui, editor, &def);
        });

    if middle.width() > 40.0
        && let (Some(layer), Some(level)) = (layer, level)
    {
        let mut middle = middle;
        if !path.is_empty() {
            let strip =
                Rect::from_min_max(middle.min, egui::pos2(middle.max.x, middle.min.y + CRUMBS));
            middle.min.y += CRUMBS + 4.0;
            let mut top = column(ui, strip, "graph crumbs");
            crumbs(&mut top, editor, layer, &path);
        }
        let mut center = column(ui, middle, "graph canvas");
        canvas(
            &mut center,
            editor,
            middle,
            level,
            &def.clips,
            !path.is_empty(),
        );
    }

    let mut props = column(ui, right, "graph props");
    egui::ScrollArea::vertical()
        .id_salt("graph props")
        .auto_shrink(false)
        .show(&mut props, |ui| {
            let (Some(layer), Some(level)) = (layer, level) else {
                return;
            };
            match editor.anim.machine.picked {
                Some(Picked::State(index)) if index < level.states.len() => {
                    state_props(ui, editor, index, level, &def);
                }
                Some(Picked::Transition(index)) if index < level.transitions.len() => {
                    transition_props(ui, editor, index, level, &def);
                }
                _ if path.is_empty() => layer_props(ui, editor, layer, &def),
                _ => machine_props(ui, editor, &path, level),
            }
        });
}

/// The way from the layer down to the machine that is shown.
fn crumbs(ui: &mut egui::Ui, editor: &mut Editor, layer: &LayerDef, path: &[usize]) {
    ui.horizontal(|ui| {
        let mut level = Some(layer.level());
        let mut wanted = None;
        if ui.link(&layer.name).clicked() {
            wanted = Some(0);
        }
        for (depth, state) in path.iter().enumerate() {
            ui.weak(icon::CARET_RIGHT);
            let name = level
                .and_then(|level| level.states.get(*state))
                .map_or("missing", |state| state.name.as_str());
            match depth + 1 == path.len() {
                true => {
                    ui.strong(name);
                }
                false if ui.link(name).clicked() => wanted = Some(depth + 1),
                false => {}
            }
            level = level.and_then(|level| level.inner(*state));
        }
        if let Some(depth) = wanted {
            editor.leave_machine(depth);
        }
    });
}

/// What is shown for a machine while nothing in it is picked.
fn machine_props(ui: &mut egui::Ui, editor: &mut Editor, path: &[usize], level: LevelDef<'_>) {
    theme::section(ui, "Machine");
    ui.weak("A transition out of the machine is only taken while a state plays that leaves it.");
    ui.add_space(4.0);
    if level.exits.is_empty() {
        ui.weak("It can be left from every state. Right click a state to change that.");
    } else {
        let names: Vec<&str> = level
            .exits
            .iter()
            .filter_map(|state| level.states.get(*state as usize))
            .map(|state| state.name.as_str())
            .collect();
        ui.label(format!("Left from: {}", names.join(", ")));
    }
    ui.add_space(8.0);
    if ui.button("Back").clicked() {
        editor.leave_machine(path.len().saturating_sub(1));
    }
}

/// The animators of the project, while none is open.
fn files(ui: &mut egui::Ui, editor: &mut Editor) {
    if theme::primary_button(ui, icon::PLUS, "New animator").clicked() {
        editor.new_animator();
        return;
    }
    ui.add_space(4.0);
    let files: Vec<String> = editor
        .project
        .assets
        .iter()
        .filter(|file| project::is_animator(file))
        .cloned()
        .collect();
    if files.is_empty() {
        ui.weak(
            "An animator holds the states of a character and how it gets from one to the next. \
             A new one starts with a state for each clip of the model on the stage.",
        );
        return;
    }
    let mut wanted = None;
    egui::ScrollArea::vertical()
        .id_salt("animators")
        .auto_shrink(false)
        .show(ui, |ui| {
            theme::rows(ui, files.len(), |ui, index| {
                let file = &files[index];
                let name = file.rsplit('/').next().unwrap_or(file);
                if theme::list_row(ui, false, 0, icon::GRAPH, name).clicked() {
                    wanted = Some(AssetRef::new(file.clone()));
                }
            });
        });
    if let Some(path) = wanted {
        editor.open_animator(&path);
    }
}

fn bar(ui: &mut egui::Ui, editor: &mut Editor, def: &AnimatorDef) {
    ui.horizontal(|ui| {
        let running = editor.anim.machine.running;
        let (glyph, tip) = match running {
            true => (icon::PAUSE, "Pause the animator"),
            false => (icon::PLAY, "Run the animator on the stage"),
        };
        if theme::icon_button(ui, glyph, tip).clicked() {
            editor.toggle_machine();
        }
        if theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Back to the start").clicked() {
            editor.anim.machine.reset();
            editor.anim.machine.focus = true;
        }
        ui.add_space(8.0);
        ui.weak("Layer");
        let current = editor.anim.machine.layer;
        let name = def
            .layers
            .get(current)
            .map_or("", |layer| layer.name.as_str());
        egui::ComboBox::from_id_salt("graph layer")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (index, layer) in def.layers.iter().enumerate() {
                    if ui.selectable_label(index == current, &layer.name).clicked() {
                        editor.show_layer(index);
                        editor.anim.machine.picked = None;
                        editor.anim.machine.linking = None;
                    }
                }
            });
        if theme::icon_button(ui, icon::PLUS, "Add a layer on top").clicked() {
            let mut name = "layer".to_owned();
            let mut count = 1;
            while def.layers.iter().any(|layer| layer.name == name) {
                count += 1;
                name = format!("layer {count}");
            }
            editor.edit_animator(false, |def| def.layers.push(LayerDef::new(&name)));
            editor.show_layer(def.layers.len());
            editor.anim.machine.picked = None;
        }
        ui.add_space(8.0);
        let file = editor
            .animator_doc()
            .map(|doc| doc.path.as_str().to_owned())
            .unwrap_or_default();
        ui.weak(file.rsplit('/').next().unwrap_or_default());
        if theme::icon_button(ui, icon::X, "Close the animator").clicked() {
            editor.anim.machine = MachineState::default();
        }
    });
}

fn free_param(def: &AnimatorDef) -> String {
    let mut name = "param".to_owned();
    let mut count = 1;
    while def.param(&name).is_some() {
        count += 1;
        name = format!("param {count}");
    }
    name
}

fn params(ui: &mut egui::Ui, editor: &mut Editor, def: &AnimatorDef) {
    theme::section(ui, "Parameters");
    ui.horizontal(|ui| {
        let kinds = [
            ("Float", ParamKind::Float(0.0)),
            ("Int", ParamKind::Int(0)),
            ("Bool", ParamKind::Bool(false)),
            ("Trigger", ParamKind::Trigger),
        ];
        for (label, kind) in kinds {
            let button = ui.small_button(format!("+ {label}"));
            if button.on_hover_text("Add a parameter").clicked() {
                let name = free_param(def);
                editor.edit_animator(false, |def| def.params.push(ParamDef { name, kind }));
            }
        }
    });
    if def.params.is_empty() {
        ui.weak("The game sets parameters, transitions and blends read them.");
    }
    let running = editor.anim.machine.running;
    for (index, param) in def.params.iter().enumerate() {
        ui.push_id(("param", index), |ui| {
            ui.horizontal(|ui| {
                let mut name = param.name.clone();
                ui.add(egui::TextEdit::singleline(&mut name).desired_width(96.0));
                if name != param.name && !name.is_empty() && def.param(&name).is_none() {
                    editor.edit_animator(true, |def| def.rename_param(index, &name));
                }
                if running {
                    live_value(ui, &mut editor.anim.machine, index);
                } else {
                    let mut kind = param.kind;
                    match &mut kind {
                        ParamKind::Float(value) => {
                            ui.add(egui::DragValue::new(value).speed(0.01));
                        }
                        ParamKind::Int(value) => {
                            ui.add(egui::DragValue::new(value));
                        }
                        ParamKind::Bool(value) => {
                            theme::switch(ui, value);
                        }
                        ParamKind::Trigger => {
                            ui.weak("trigger");
                        }
                    }
                    if kind != param.kind {
                        editor.edit_animator(true, |def| def.params[index].kind = kind);
                    }
                }
                if theme::icon_button(ui, icon::TRASH, "Remove the parameter").clicked() {
                    editor.edit_animator(false, |def| def.remove_param(index));
                }
            });
        });
    }
}

/// A parameter as the running animator has it, changed the way a game would.
fn live_value(ui: &mut egui::Ui, machine: &mut MachineState, index: usize) {
    let Some(mut value) = machine.param(index) else {
        return;
    };
    let before = value;
    match &mut value {
        ParamValue::Float(value) => {
            ui.add(egui::DragValue::new(value).speed(0.01));
        }
        ParamValue::Int(value) => {
            ui.add(egui::DragValue::new(value));
        }
        ParamValue::Bool(value) => {
            theme::switch(ui, value);
        }
        ParamValue::Trigger(set) => {
            if ui.small_button("Fire").clicked() {
                *set = true;
            }
        }
    }
    if value != before {
        machine.set_param(index, value);
    }
}

fn clips(ui: &mut egui::Ui, editor: &mut Editor, def: &AnimatorDef) {
    theme::section(ui, "Clips");
    let others: Vec<String> = editor
        .project
        .assets
        .iter()
        .filter(|file| project::is_clip(file))
        .filter(|file| def.clips.iter().all(|clip| clip.path.as_str() != *file))
        .cloned()
        .collect();
    egui::ComboBox::from_id_salt("add clip")
        .selected_text("Add a clip")
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for file in &others {
                if ui.selectable_label(false, file).clicked() {
                    editor.animator_clip(file);
                }
            }
            if others.is_empty() {
                ui.weak("Every clip of the project is in already");
            }
        });
    for (index, clip) in def.clips.iter().enumerate() {
        let row = theme::list_row(ui, false, 0, icon::FILM_STRIP, &clip.name);
        if row.double_clicked() {
            editor.open_clip(&clip.path);
        }
        row.context_menu(|ui| {
            if theme::menu_item(ui, icon::FILM_STRIP, "Open in the timeline") {
                editor.open_clip(&clip.path);
            }
            let free = !def.uses_clip(index as u32);
            if theme::menu_item_enabled(ui, free, icon::TRASH, "Remove") {
                editor.edit_animator(false, |def| {
                    def.remove_clip(index as u32);
                });
            }
        });
    }
}

fn segment_distance(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let along = b - a;
    let length = along.length_sq();
    if length <= f32::EPSILON {
        return point.distance(a);
    }
    let part = ((point - a).dot(along) / length).clamp(0.0, 1.0);
    point.distance(a + along * part)
}

/// Where a transition is drawn, a little beside the line between the two so both directions show.
fn lane(from: Pos2, to: Pos2) -> (Pos2, Pos2) {
    let along = (to - from).normalized();
    let beside = egui::vec2(-along.y, along.x) * LANE;
    (from + beside, to + beside)
}

fn canvas(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    rect: Rect,
    level: LevelDef<'_>,
    clips: &[NamedRef],
    inside: bool,
) {
    let id = ui.id().with("graph");
    let painter = ui.painter_at(rect);
    let round = egui::CornerRadius::same(theme::RADIUS);
    painter.rect_filled(rect, round, theme::BG);

    let pan = editor.anim.machine.pan;
    let origin = rect.min + egui::vec2(pan.x, pan.y);
    let node =
        |position: Vec2| Rect::from_min_size(origin + egui::vec2(position.x, position.y), NODE);
    let any = Rect::from_min_size(rect.min + egui::vec2(12.0, 12.0), ANY);
    let ends = |transition: &TransitionDef| {
        let to = node(level.states.get(transition.to as usize)?.position).center();
        let from = match transition.from {
            TransitionFrom::Any => any.center(),
            TransitionFrom::State(state) => {
                node(level.states.get(state as usize)?.position).center()
            }
        };
        Some(lane(from, to))
    };
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        editor.anim.machine.linking = None;
    }

    let ground = ui.interact(rect, id.with("ground"), Sense::click_and_drag());
    if ground.dragged() {
        let moved = ground.drag_delta();
        editor.anim.machine.pan += Vec2::new(moved.x, moved.y);
    }
    if ground.clicked() {
        editor.anim.machine.focus = true;
        editor.anim.machine.linking = None;
        editor.anim.machine.group.clear();
        let at = ground.interact_pointer_pos().unwrap_or(rect.min);
        let near = |transition: &TransitionDef| {
            let (from, to) = ends(transition)?;
            let distance = segment_distance(at, from, to);
            (distance <= REACH).then_some(distance)
        };
        editor.anim.machine.picked = level
            .transitions
            .iter()
            .enumerate()
            .filter_map(|(index, transition)| Some((index, near(transition)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| Picked::Transition(index));
    }
    if ground.secondary_clicked()
        && let Some(at) = ground.interact_pointer_pos()
    {
        ui.data_mut(|data| data.insert_temp(id, at - origin));
    }
    ground.context_menu(|ui| {
        let at: egui::Vec2 = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        if clips.is_empty() {
            ui.weak("Add a clip to the animator first");
        }
        for (index, clip) in clips.iter().enumerate() {
            if theme::menu_item(ui, icon::PLUS, &format!("State of {}", clip.name)) {
                editor.add_state(Vec2::new(at.x, at.y), index as u32);
            }
        }
        if theme::menu_item(ui, icon::TREE_STRUCTURE, "Machine of states") {
            editor.add_machine(Vec2::new(at.x, at.y));
        }
    });

    for (index, transition) in level.transitions.iter().enumerate() {
        let Some((from, to)) = ends(transition) else {
            continue;
        };
        let picked = editor.anim.machine.picked == Some(Picked::Transition(index));
        let color = match picked {
            true => theme::ACCENT,
            false => theme::TEXT_WEAK,
        };
        arrow(&painter, from, to, color);
    }
    if let Some(from) = editor.anim.machine.linking
        && let Some(to) = ui.input(|input| input.pointer.hover_pos())
    {
        let from = match from {
            TransitionFrom::Any => Some(any.center()),
            TransitionFrom::State(state) => level
                .states
                .get(state as usize)
                .map(|state| node(state.position).center()),
        };
        if let Some(from) = from {
            arrow(&painter, from, to, theme::ACCENT);
        }
    }

    let live = match editor.anim.machine.running {
        true => editor.anim.machine.playing(editor.anim.machine.layer),
        false => None,
    };
    let font = egui::FontId::proportional(13.0);
    for (index, state) in level.states.iter().enumerate() {
        let area = node(state.position);
        let response = ui.interact(area, id.with(("state", index)), Sense::click_and_drag());
        let picked = editor.anim.machine.picked == Some(Picked::State(index));
        if response.clicked() {
            editor.anim.machine.focus = true;
            let more = ui.input(|input| input.modifiers.command || input.modifiers.shift);
            match editor.anim.machine.linking.take() {
                Some(from) => editor.link_states(from, index),
                None if more => {
                    // the picked state is the first of the group
                    if let Some(Picked::State(first)) = editor.anim.machine.picked
                        && editor.anim.machine.group.is_empty()
                        && first != index
                    {
                        editor.toggle_grouped(first);
                    }
                    editor.toggle_grouped(index);
                }
                None => {
                    editor.anim.machine.group.clear();
                    editor.anim.machine.picked = Some(Picked::State(index));
                }
            }
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            let moved = response.drag_delta();
            editor.anim.machine.picked = Some(Picked::State(index));
            editor.edit_level(true, |level| {
                level.states[index].position += Vec2::new(moved.x, moved.y);
            });
        }
        if response.double_clicked() {
            match &state.motion {
                MotionDef::Clip(clip) => {
                    if let Some(clip) = clips.get(*clip as usize) {
                        editor.open_clip(&clip.path);
                    }
                }
                MotionDef::Machine(_) => {
                    // what is drawn from here on would be of the level that was left
                    editor.enter_machine(index);
                    return;
                }
                _ => {}
            }
        }
        response.context_menu(|ui| {
            if theme::menu_item(ui, icon::ARROW_RIGHT, "Make transition") {
                editor.anim.machine.linking = Some(TransitionFrom::State(index as u32));
            }
            let other = level.default_state as usize != index;
            if theme::menu_item_enabled(ui, other, icon::FLAG, "Start here") {
                editor.edit_level(false, |level| *level.default_state = index as u32);
            }
            let running = editor.anim.machine.running;
            if theme::menu_item_enabled(ui, running, icon::PLAY, "Play on the stage") {
                let layer = editor.anim.machine.layer;
                editor.anim.machine.go(layer, index);
            }
            if inside {
                let text = match level.leaves(index) {
                    true => "Do not leave the machine from here",
                    false => "Leave the machine from here",
                };
                if theme::menu_item(ui, icon::SIGN_OUT, text) {
                    editor.toggle_exit(index);
                }
            }
            if matches!(state.motion, MotionDef::Machine(_)) {
                if theme::menu_item(ui, icon::FOLDER_OPEN, "Open the machine") {
                    editor.enter_machine(index);
                }
                if theme::menu_item(ui, icon::ARROWS_OUT_SIMPLE, "Dissolve the machine") {
                    editor.ungroup_state(index);
                }
            }
            let mut group = editor.anim.machine.group.clone();
            if !group.contains(&index) {
                group = vec![index];
            }
            let text = match group.len() {
                1 => "Put into a machine".to_owned(),
                count => format!("Put {count} states into a machine"),
            };
            if theme::menu_item(ui, icon::SELECTION_PLUS, &text) {
                editor.group_states(&group);
            }
            if theme::menu_item(ui, icon::TRASH, "Delete") {
                editor.anim.machine.picked = Some(Picked::State(index));
                editor.delete_picked();
            }
        });

        let current = live.filter(|live| live.0 == index);
        let fill = match (picked, response.hovered()) {
            (true, _) => theme::SURFACE_ACTIVE,
            (false, true) => theme::SURFACE_HOVER,
            _ => theme::SURFACE,
        };
        let grouped = editor.anim.machine.group.contains(&index);
        let edge = match (current.is_some(), picked || grouped) {
            (true, _) | (_, true) => theme::ACCENT,
            _ => theme::BORDER,
        };
        painter.rect_filled(area, round, fill);
        if let Some((_, phase)) = current {
            let mut done = area;
            done.min.y = area.max.y - 3.0;
            done.max.x = area.min.x + area.width() * phase.rem_euclid(1.0);
            painter.rect_filled(done, 0.0, theme::ACCENT);
        }
        painter.rect_stroke(
            area,
            round,
            Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        let machine = matches!(state.motion, MotionDef::Machine(_));
        if machine {
            painter.rect_stroke(
                area.shrink(3.0),
                round,
                Stroke::new(1.0, edge),
                egui::StrokeKind::Inside,
            );
        }
        let start = level.default_state as usize == index;
        let glyph = match (&state.motion, start) {
            (_, true) => icon::FLAG,
            (MotionDef::Clip(_), _) => icon::FILM_STRIP,
            (MotionDef::Machine(_), _) => icon::TREE_STRUCTURE,
            _ => icon::INTERSECT,
        };
        let text = theme::with_icon(glyph, &state.name, theme::TEXT);
        let galley = painter.layout_job(text);
        let at = egui::pos2(area.min.x + 8.0, area.center().y - galley.size().y / 2.0);
        painter
            .with_clip_rect(area.shrink(4.0).intersect(rect))
            .galley(at, galley, theme::TEXT);
        // only worth a mark when not every state leaves the machine
        if inside && !level.exits.is_empty() && level.leaves(index) {
            painter.text(
                egui::pos2(area.max.x - 8.0, area.center().y),
                egui::Align2::RIGHT_CENTER,
                icon::SIGN_OUT,
                font.clone(),
                theme::TEXT_WEAK,
            );
        }
    }

    // transitions from any state start at a node that stays in its corner
    let response = ui.interact(any, id.with("any"), Sense::click());
    if response
        .on_hover_text("Click, then click a state: a transition that can be taken from every state")
        .clicked()
    {
        editor.anim.machine.focus = true;
        editor.anim.machine.linking = Some(TransitionFrom::Any);
    }
    let linking = editor.anim.machine.linking == Some(TransitionFrom::Any);
    let edge = match linking {
        true => theme::ACCENT,
        false => theme::BORDER,
    };
    painter.rect_filled(any, round, theme::PANEL);
    painter.rect_stroke(any, round, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    painter.text(
        any.center(),
        egui::Align2::CENTER_CENTER,
        "Any state",
        font,
        theme::TEXT_WEAK,
    );
    if level.states.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Right click to add a state",
            egui::FontId::proportional(13.0),
            theme::TEXT_WEAK,
        );
    }
}

fn arrow(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    if from.distance(to) < 1.0 {
        return;
    }
    painter.line_segment([from, to], Stroke::new(1.5, color));
    let along = (to - from).normalized();
    let beside = egui::vec2(-along.y, along.x);
    let tip = from + (to - from) * 0.5 + along * 6.0;
    let points = vec![
        tip,
        tip - along * 11.0 + beside * 5.0,
        tip - along * 11.0 - beside * 5.0,
    ];
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

/// Dropdown over names, writes the picked one.
fn pick_name(ui: &mut egui::Ui, salt: &str, value: &mut String, names: &[&str], none: bool) {
    let text = match value.is_empty() {
        true => "none",
        false => value.as_str(),
    }
    .to_owned();
    egui::ComboBox::from_id_salt(salt)
        .selected_text(text)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            if none && ui.selectable_label(value.is_empty(), "None").clicked() {
                value.clear();
            }
            for name in names {
                if ui.selectable_label(value == name, *name).clicked() {
                    *value = (*name).to_owned();
                }
            }
            if names.is_empty() && !none {
                ui.weak("Add a parameter first");
            }
        });
}

fn pick_clip(ui: &mut egui::Ui, salt: &str, clip: &mut u32, clips: &[NamedRef]) {
    let text = clips
        .get(*clip as usize)
        .map_or("missing", |clip| clip.name.as_str());
    egui::ComboBox::from_id_salt(salt)
        .selected_text(text)
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (index, named) in clips.iter().enumerate() {
                if ui
                    .selectable_label(*clip as usize == index, &named.name)
                    .clicked()
                {
                    *clip = index as u32;
                }
            }
        });
}

/// Names of the parameters a blend or a speed can follow.
fn numbers(def: &AnimatorDef) -> Vec<&str> {
    def.params
        .iter()
        .filter(|param| matches!(param.kind, ParamKind::Float(_) | ParamKind::Int(_)))
        .map(|param| param.name.as_str())
        .collect()
}

/// The clips a motion plays, top level first.
fn motion_clips(motion: &MotionDef) -> Vec<u32> {
    let mut clips = Vec::new();
    motion.clone().visit_clips(&mut |clip| clips.push(*clip));
    clips
}

fn state_props(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    index: usize,
    level: LevelDef<'_>,
    def: &AnimatorDef,
) {
    theme::section(ui, "State");
    let numbers = numbers(def);
    let first = numbers.first().copied().unwrap_or_default().to_owned();
    let mut state = level.states[index].clone();
    let mut open = false;
    grid(ui, "state", |ui| {
        row(ui, "name", |ui| {
            fill(ui, egui::TextEdit::singleline(&mut state.name));
        });
        row(ui, "speed", |ui| drag(ui, &mut state.speed, 0.01, -8.0));
        row(ui, "speed times", |ui| {
            let mut param = state.speed_param.clone().unwrap_or_default();
            pick_name(ui, "speed param", &mut param, &numbers, true);
            state.speed_param = (!param.is_empty()).then_some(param);
        });
        row(ui, "plays", |ui| {
            let kind = match state.motion {
                MotionDef::Clip(_) => 0,
                MotionDef::Blend1d { .. } => 1,
                MotionDef::Blend2d { .. } => 2,
                MotionDef::Machine(_) => 3,
            };
            let labels = [
                "One clip",
                "Blend by one value",
                "Blend by two values",
                "A machine of states",
            ];
            let mut wanted = kind;
            egui::ComboBox::from_id_salt("motion kind")
                .selected_text(labels[kind])
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (index, label) in labels.iter().enumerate() {
                        ui.selectable_value(&mut wanted, index, *label);
                    }
                });
            if wanted != kind {
                let clips = motion_clips(&state.motion);
                state.motion = match wanted {
                    0 => MotionDef::Clip(clips.first().copied().unwrap_or(0)),
                    1 => MotionDef::Blend1d {
                        param: first.clone(),
                        children: clips
                            .iter()
                            .enumerate()
                            .map(|(at, clip)| (at as f32, MotionDef::Clip(*clip)))
                            .collect(),
                    },
                    2 => MotionDef::Blend2d {
                        x: first.clone(),
                        y: first.clone(),
                        children: clips
                            .iter()
                            .enumerate()
                            .map(|(at, clip)| (Vec2::new(at as f32, 0.0), MotionDef::Clip(*clip)))
                            .collect(),
                    },
                    _ => MotionDef::Machine(Box::new(machine_of(&clips, &def.clips))),
                };
            }
        });
        match &mut state.motion {
            MotionDef::Clip(clip) => {
                row(ui, "clip", |ui| pick_clip(ui, "clip", clip, &def.clips));
            }
            MotionDef::Blend1d { param, .. } => {
                row(ui, "by", |ui| {
                    pick_name(ui, "blend", param, &numbers, false)
                });
            }
            MotionDef::Blend2d { x, y, .. } => {
                row(ui, "by x", |ui| {
                    pick_name(ui, "blend x", x, &numbers, false)
                });
                row(ui, "by y", |ui| {
                    pick_name(ui, "blend y", y, &numbers, false)
                });
            }
            MotionDef::Machine(machine) => {
                row(ui, "states", |ui| {
                    ui.label(machine.states.len().to_string());
                    open = ui.button("Open").clicked();
                });
            }
        }
    });

    let mut gone = None;
    match &mut state.motion {
        MotionDef::Clip(_) | MotionDef::Machine(_) => {}
        MotionDef::Blend1d { children, .. } => {
            ui.weak("Each clip shows fully at its value, in between they blend.");
            for (at, (value, motion)) in children.iter_mut().enumerate() {
                ui.push_id(("child", at), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(value).speed(0.01));
                        if theme::icon_button(ui, icon::TRASH, "Remove from the blend").clicked() {
                            gone = Some(at);
                        }
                        child(ui, motion, &def.clips);
                    });
                });
            }
            if let Some(at) = gone {
                children.remove(at);
            }
            // without clips the new child would point at none
            if ui
                .add_enabled(!def.clips.is_empty(), egui::Button::new("Add clip"))
                .clicked()
            {
                let value = children.last().map_or(0.0, |child| child.0 + 1.0);
                children.push((value, MotionDef::Clip(0)));
            }
        }
        MotionDef::Blend2d { children, .. } => {
            ui.weak("Each clip shows fully at its point, around it they blend.");
            for (at, (point, motion)) in children.iter_mut().enumerate() {
                ui.push_id(("child", at), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut point.x).speed(0.01));
                        ui.add(egui::DragValue::new(&mut point.y).speed(0.01));
                        if theme::icon_button(ui, icon::TRASH, "Remove from the blend").clicked() {
                            gone = Some(at);
                        }
                        child(ui, motion, &def.clips);
                    });
                });
            }
            if let Some(at) = gone {
                children.remove(at);
            }
            if ui
                .add_enabled(!def.clips.is_empty(), egui::Button::new("Add clip"))
                .clicked()
            {
                children.push((Vec2::ZERO, MotionDef::Clip(0)));
            }
        }
    }

    // states are found by name, two of one name could not both be reached
    let taken = (level.states.iter().enumerate())
        .any(|(at, other)| at != index && other.name == state.name);
    if state != level.states[index] && !state.name.is_empty() && !taken {
        editor.edit_level(true, |level| level.states[index] = state);
    }
    if open {
        editor.enter_machine(index);
    }
}

/// A machine with a state for each of the clips.
fn machine_of(clips: &[u32], named: &[NamedRef]) -> SubMachineDef {
    let mut machine = SubMachineDef::default();
    for clip in clips {
        let name = named
            .get(*clip as usize)
            .map_or("state", |clip| clip.name.as_str());
        let name = machine.level().free_name(name);
        machine
            .states
            .push(StateDef::new(&name, MotionDef::Clip(*clip)));
    }
    machine
}

/// One motion of a blend.
fn child(ui: &mut egui::Ui, motion: &mut MotionDef, clips: &[NamedRef]) {
    match motion {
        MotionDef::Clip(clip) => pick_clip(ui, "child clip", clip, clips),
        _ => {
            ui.weak("a blend of its own");
        }
    }
}

fn state_name(level: LevelDef<'_>, state: u32) -> &str {
    level
        .states
        .get(state as usize)
        .map_or("missing", |state| state.name.as_str())
}

fn transition_props(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    index: usize,
    level: LevelDef<'_>,
    def: &AnimatorDef,
) {
    theme::section(ui, "Transition");
    let mut transition = level.transitions[index].clone();
    let from = match transition.from {
        TransitionFrom::Any => "any state",
        TransitionFrom::State(state) => state_name(level, state),
    };
    ui.label(format!("{from}  →  {}", state_name(level, transition.to)));
    ui.horizontal(|ui| {
        ui.weak("Checked in this order");
        let up = theme::icon_button(ui, icon::ARROW_UP, "Check earlier");
        if up.clicked() && index > 0 {
            editor.edit_level(false, |level| level.transitions.swap(index, index - 1));
            editor.anim.machine.picked = Some(Picked::Transition(index - 1));
        }
        let down = theme::icon_button(ui, icon::ARROW_DOWN, "Check later");
        if down.clicked() && index + 1 < level.transitions.len() {
            editor.edit_level(false, |level| level.transitions.swap(index, index + 1));
            editor.anim.machine.picked = Some(Picked::Transition(index + 1));
        }
        if theme::icon_button(ui, icon::TRASH, "Delete the transition").clicked() {
            editor.delete_picked();
        }
    });
    if editor.anim.machine.picked != Some(Picked::Transition(index)) {
        return;
    }

    grid(ui, "transition", |ui| {
        row(ui, "blend", |ui| {
            drag(ui, &mut transition.duration, 0.01, 0.0)
        });
        row(ui, "wait for", |ui| {
            let mut waits = transition.exit_time.is_some();
            theme::switch(ui, &mut waits)
                .on_hover_text("Play this much of the state first, 1 is its end");
            match (&mut transition.exit_time, waits) {
                (Some(part), true) => drag(ui, part, 0.01, 0.0),
                (None, true) => transition.exit_time = Some(1.0),
                (_, false) => transition.exit_time = None,
            }
        });
        row(ui, "start at", |ui| {
            drag(ui, &mut transition.offset, 0.01, 0.0)
        });
        // a machine can be entered at any of its states
        if let Some(inner) = level.inner(transition.to as usize) {
            row(ui, "enters at", |ui| {
                let at = transition.into.first().copied();
                let name = |at: Option<u32>| match at.and_then(|at| inner.states.get(at as usize)) {
                    Some(state) => state.name.clone(),
                    None => "its start".to_owned(),
                };
                egui::ComboBox::from_id_salt("enters at")
                    .selected_text(name(at))
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(at.is_none(), "its start").clicked() {
                            transition.into.clear();
                        }
                        for (index, state) in inner.states.iter().enumerate() {
                            let index = index as u32;
                            if ui
                                .selectable_label(at == Some(index), &state.name)
                                .clicked()
                            {
                                transition.into = vec![index];
                            }
                        }
                    });
            });
        }
        row(ui, "can be cut", |ui| {
            theme::switch(ui, &mut transition.interruptible)
                .on_hover_text("Other transitions may take over while this one blends");
        });
    });

    theme::section(ui, "Conditions");
    if transition.conditions.is_empty() && transition.exit_time.is_none() {
        ui.colored_label(
            theme::WARN,
            "Without a condition or a wait it is never taken.",
        );
    }
    let names: Vec<&str> = def.params.iter().map(|param| param.name.as_str()).collect();
    let mut gone = None;
    for (at, condition) in transition.conditions.iter_mut().enumerate() {
        ui.push_id(("condition", at), |ui| {
            ui.horizontal(|ui| {
                if theme::icon_button(ui, icon::TRASH, "Remove the condition").clicked() {
                    gone = Some(at);
                }
                let before = condition.param.clone();
                ui.scope(|ui| {
                    ui.set_max_width(96.0);
                    pick_name(ui, "param", &mut condition.param, &names, false);
                });
                let kind = def
                    .param(&condition.param)
                    .map(|param| def.params[param].kind);
                if condition.param != before {
                    condition.test = first_test(kind);
                }
                test(ui, &mut condition.test, kind);
            });
        });
    }
    if let Some(at) = gone {
        transition.conditions.remove(at);
    }
    if ui
        .add_enabled(!def.params.is_empty(), egui::Button::new("Add condition"))
        .on_disabled_hover_text("Add a parameter first")
        .clicked()
    {
        let param = &def.params[0];
        transition.conditions.push(ConditionDef {
            param: param.name.clone(),
            test: first_test(Some(param.kind)),
        });
    }

    if transition != level.transitions[index] {
        editor.edit_level(true, |level| level.transitions[index] = transition);
    }
}

/// The test a condition starts with for a kind of parameter.
fn first_test(kind: Option<ParamKind>) -> ConditionTest {
    match kind {
        Some(ParamKind::Bool(_)) => ConditionTest::Is(true),
        Some(ParamKind::Trigger) => ConditionTest::Trigger,
        _ => ConditionTest::Greater(0.0),
    }
}

fn test(ui: &mut egui::Ui, test: &mut ConditionTest, kind: Option<ParamKind>) {
    match kind {
        None => {
            ui.colored_label(theme::WARN, "no such parameter");
        }
        Some(ParamKind::Trigger) => {
            *test = ConditionTest::Trigger;
            ui.weak("was fired");
        }
        Some(ParamKind::Bool(_)) => {
            let mut wanted = !matches!(test, ConditionTest::Is(false));
            ui.weak("is");
            theme::switch(ui, &mut wanted);
            *test = ConditionTest::Is(wanted);
        }
        Some(number) => {
            let whole = matches!(number, ParamKind::Int(_));
            let (mut how, mut value) = match *test {
                ConditionTest::Greater(value) => (0, value),
                ConditionTest::Less(value) => (1, value),
                ConditionTest::Equals(value) if whole => (2, value as f32),
                ConditionTest::NotEquals(value) if whole => (3, value as f32),
                _ => (0, 0.0),
            };
            let signs = [">", "<", "=", "≠"];
            let count = if whole { 4 } else { 2 };
            egui::ComboBox::from_id_salt("test")
                .selected_text(signs[how])
                .width(36.0)
                .show_ui(ui, |ui| {
                    for (index, sign) in signs.iter().enumerate().take(count) {
                        ui.selectable_value(&mut how, index, *sign);
                    }
                });
            let speed = if whole { 0.1 } else { 0.01 };
            ui.add(egui::DragValue::new(&mut value).speed(speed));
            *test = match how {
                0 => ConditionTest::Greater(value),
                1 => ConditionTest::Less(value),
                2 => ConditionTest::Equals(value.round() as i32),
                _ => ConditionTest::NotEquals(value.round() as i32),
            };
        }
    }
}

fn layer_props(ui: &mut egui::Ui, editor: &mut Editor, original: &LayerDef, def: &AnimatorDef) {
    theme::section(ui, "Layer");
    let index = editor.anim.machine.layer;
    let mut layer = original.clone();
    grid(ui, "layer", |ui| {
        row(ui, "name", |ui| {
            fill(ui, egui::TextEdit::singleline(&mut layer.name));
        });
        if index > 0 {
            row(ui, "weight", |ui| {
                ui.add(theme::Slider::new(&mut layer.weight, 0.0..=1.0));
            });
            row(ui, "adds", |ui| {
                theme::switch(ui, &mut layer.additive).on_hover_text(
                    "Puts its motion on top of the layers below instead of over them",
                );
            });
        }
    });
    if index > 0 {
        theme::section(ui, "Bones it moves");
        if layer.mask.is_empty() {
            ui.weak("All of them. Add a bone to keep the layer to it and the bones below it.");
        }
        let mut gone = None;
        for (at, bone) in layer.mask.iter().enumerate() {
            let row = theme::list_row(ui, false, 0, icon::BONE, bone);
            row.context_menu(|ui| {
                if theme::menu_item(ui, icon::TRASH, "Remove") {
                    gone = Some(at);
                }
            });
        }
        if let Some(at) = gone {
            layer.mask.remove(at);
        }
        let bone = editor
            .anim
            .selected
            .and_then(|bone| editor.anim.bones.get(bone))
            .map(|bone| bone.name.clone())
            .filter(|bone| !layer.mask.contains(bone));
        let add = ui
            .add_enabled(bone.is_some(), egui::Button::new("Add the selected bone"))
            .on_disabled_hover_text("Select a bone on the stage or in the bone list");
        if add.clicked()
            && let Some(bone) = bone
        {
            layer.mask.push(bone);
        }
        ui.add_space(8.0);
        if ui.button("Delete layer").clicked() {
            editor.edit_animator(false, |def| {
                def.layers.remove(index);
            });
            editor.show_layer(0);
            editor.anim.machine.picked = None;
            return;
        }
    }
    let taken =
        (def.layers.iter().enumerate()).any(|(at, other)| at != index && other.name == layer.name);
    if layer != *original && !layer.name.is_empty() && !taken {
        editor.edit_layer(true, |target| *target = layer);
    }
}
