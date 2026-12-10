//! A behavior tree as a graph, with its files and keys on one side and the picked node on the other.

use bevy::math::Vec2;
use bevy_egui::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use mge_format::{
    AssetRef, BehaviorDef, BehaviorKind, KeyKind, KeyTest, ParallelEnd, SetValue, Slots,
};

use super::inspector::{drag, fill, grid, row, vec3};
use crate::state::Editor;
use crate::theme::{self, icon};

const NODE: egui::Vec2 = egui::vec2(160.0, 40.0);
/// Width of the stripe that says what kind of node it is.
const STRIPE: f32 = 4.0;

/// Nodes that ask their children, ones that change what one child says, and ones that do something.
fn tint(kind: &BehaviorKind) -> Color32 {
    match kind.slots() {
        Slots::Many => Color32::from_rgb(96, 148, 220),
        Slots::One => Color32::from_rgb(190, 150, 80),
        Slots::None => match kind {
            BehaviorKind::Check { .. } => Color32::from_rgb(170, 120, 200),
            _ => Color32::from_rgb(110, 180, 120),
        },
    }
}

fn kind_icon(kind: &BehaviorKind) -> &'static str {
    match kind.slots() {
        Slots::Many => icon::TREE_STRUCTURE,
        Slots::One => icon::GIT_BRANCH,
        Slots::None => icon::PLAY,
    }
}

/// The trees of the project, and the keys and problems of the open one.
pub fn trees(ui: &mut egui::Ui, editor: &mut Editor) {
    if theme::primary_button(ui, icon::PLUS, "New tree").clicked() {
        editor.new_behavior();
    }
    ui.add_space(4.0);
    let files = editor.project.kinds.behaviors.clone();
    let open = editor.behavior_doc().map(|doc| doc.path.clone());
    if files.is_empty() {
        ui.weak("A behavior tree says what an entity does, and what makes it do something else.");
    }
    egui::ScrollArea::vertical()
        .id_salt("trees")
        .auto_shrink([false, true])
        .max_height((ui.available_height() * 0.4).max(80.0))
        .show(ui, |ui| {
            theme::rows(ui, files.len(), |ui, index| {
                let file = &files[index];
                let name = file.rsplit('/').next().unwrap_or(file);
                let name = name
                    .strip_suffix(crate::project::BEHAVIOR_EXTENSION)
                    .unwrap_or(name);
                let selected = open.as_ref().is_some_and(|open| open.as_str() == file);
                let response = theme::list_row(ui, selected, 0, icon::TREE_STRUCTURE, name);
                if response.on_hover_text(file).clicked() {
                    editor.open_behavior(&AssetRef::new(file.clone()));
                }
            });
        });
    let Some(def) = editor.behavior_doc().map(|doc| doc.def.clone()) else {
        return;
    };
    egui::ScrollArea::vertical()
        .id_salt("board")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            keys(ui, editor, &def);
            let warnings = def.warnings();
            if !warnings.is_empty() {
                theme::section(ui, "Problems");
                for warning in warnings {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(theme::DANGER, icon::WARNING);
                        ui.label(warning);
                    });
                }
            }
        });
}

/// What every entity with this tree knows, and what it starts with.
fn keys(ui: &mut egui::Ui, editor: &mut Editor, def: &BehaviorDef) {
    theme::section(ui, "Keys");
    ui.horizontal_wrapped(|ui| {
        let kinds = [
            KeyKind::Bool(false),
            KeyKind::Int(0),
            KeyKind::Float(0.0),
            KeyKind::Text(String::new()),
            KeyKind::Point(None),
            KeyKind::Entity,
        ];
        for kind in kinds {
            let button = ui.small_button(format!("+ {}", kind.label()));
            if button.on_hover_text("Add a key").clicked() {
                editor.add_behavior_key(kind);
            }
        }
    });
    if def.keys.is_empty() {
        ui.weak(
            "Nodes read and write keys, so does the game. An entity can start with its own values.",
        );
    }
    let mut remove = None;
    for (index, key) in def.keys.iter().enumerate() {
        ui.push_id(("key", index), |ui| {
            ui.horizontal(|ui| {
                let mut name = key.name.clone();
                ui.add(egui::TextEdit::singleline(&mut name).desired_width(96.0));
                if name != key.name && !name.is_empty() && def.key(&name).is_none() {
                    editor.edit_behavior(true, |def| def.rename_key(index, &name));
                }
                let mut kind = key.kind.clone();
                match &mut kind {
                    KeyKind::Bool(value) => {
                        theme::switch(ui, value);
                    }
                    KeyKind::Int(value) => {
                        ui.add(egui::DragValue::new(value));
                    }
                    KeyKind::Float(value) => {
                        ui.add(egui::DragValue::new(value).speed(0.01));
                    }
                    KeyKind::Text(value) => {
                        ui.add(egui::TextEdit::singleline(value).desired_width(80.0));
                    }
                    KeyKind::Point(value) => {
                        let mut known = value.is_some();
                        let tip = "Known from the start. Without it nobody knows the place yet.";
                        if theme::switch(ui, &mut known).on_hover_text(tip).changed() {
                            *value = known.then_some(bevy::math::Vec3::ZERO);
                        }
                        match value {
                            Some(point) => vec3(ui, point, 0.05),
                            None => {
                                ui.weak("point");
                            }
                        }
                    }
                    KeyKind::Entity => {
                        ui.weak("entity");
                    }
                }
                if kind != key.kind {
                    editor.edit_behavior(true, |def| def.keys[index].kind = kind);
                }
                if theme::icon_button(ui, icon::X, "Remove the key").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        editor.edit_behavior(false, |def| {
            def.keys.remove(index);
        });
    }
}

/// The tree itself.
pub fn graph(ui: &mut egui::Ui, editor: &mut Editor) {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let Some(def) = editor.behavior_doc().map(|doc| doc.def.clone()) else {
        ui.painter_at(rect).text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Open a behavior tree, or make a new one",
            egui::FontId::proportional(13.0),
            theme::TEXT_WEAK,
        );
        return;
    };
    canvas(ui, editor, rect, &def);
}

/// The kinds a node can be made of, written into a menu. Gives back the one that was chosen.
fn kind_menu(ui: &mut egui::Ui) -> Option<BehaviorKind> {
    let mut chosen = None;
    let mut last = None;
    for kind in BehaviorKind::all() {
        let slots = kind.slots();
        if last.is_some_and(|last| last != slots) {
            ui.separator();
        }
        last = Some(slots);
        if theme::menu_item(ui, kind_icon(&kind), kind.label()) {
            chosen = Some(kind);
        }
    }
    chosen
}

fn canvas(ui: &mut egui::Ui, editor: &mut Editor, rect: Rect, def: &BehaviorDef) {
    let id = ui.id().with("tree");
    let painter = ui.painter_at(rect);
    let round = egui::CornerRadius::same(theme::RADIUS);
    painter.rect_filled(rect, round, theme::BG);

    let pan = editor.behavior.pan;
    let origin = rect.min + egui::vec2(pan.x, pan.y);
    let area =
        |position: Vec2| Rect::from_min_size(origin + egui::vec2(position.x, position.y), NODE);
    let typing = ui.memory(|memory| memory.focused().is_some());
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        editor.behavior.linking = None;
    }
    if !typing
        && rect.contains(
            ui.input(|input| input.pointer.hover_pos())
                .unwrap_or(Pos2::ZERO),
        )
        && ui.input(|input| input.key_pressed(egui::Key::Delete))
    {
        editor.delete_behavior_node();
        return;
    }

    let ground = ui.interact(rect, id.with("ground"), Sense::click_and_drag());
    if ground.dragged() {
        let moved = ground.drag_delta();
        editor.behavior.pan += Vec2::new(moved.x, moved.y);
    }
    if ground.clicked() {
        editor.behavior.linking = None;
        editor.behavior.picked = None;
    }
    if ground.secondary_clicked()
        && let Some(at) = ground.interact_pointer_pos()
    {
        ui.data_mut(|data| data.insert_temp(id, at - origin));
    }
    ground.context_menu(|ui| {
        let at: egui::Vec2 = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        if let Some(kind) = kind_menu(ui) {
            editor.add_behavior_node(kind, Vec2::new(at.x, at.y), None);
        }
    });

    // from the bottom of a node down to the top of each child
    let line = Stroke::new(1.5, theme::TEXT_WEAK);
    let font = egui::FontId::proportional(13.0);
    let small = egui::FontId::proportional(10.0);
    for node in &def.nodes {
        let from = area(node.position).center_bottom();
        for (place, child) in node.children.iter().enumerate() {
            let Some(below) = def.nodes.get(*child as usize) else {
                continue;
            };
            let to = area(below.position).center_top();
            let middle = (from.y + to.y) * 0.5;
            let bend = [from, Pos2::new(from.x, middle), Pos2::new(to.x, middle), to];
            for pair in bend.windows(2) {
                painter.line_segment([pair[0], pair[1]], line);
            }
            // children are asked in this order
            if node.children.len() > 1 {
                let at = to + egui::vec2(8.0, -8.0);
                let number = (place + 1).to_string();
                painter.text(
                    at,
                    egui::Align2::LEFT_CENTER,
                    number,
                    small.clone(),
                    theme::TEXT_WEAK,
                );
            }
        }
    }
    if let Some(from) = editor.behavior.linking
        && let Some(from) = def.nodes.get(from as usize)
        && let Some(to) = ui.input(|input| input.pointer.hover_pos())
    {
        let from = area(from.position).center_bottom();
        painter.line_segment([from, to], Stroke::new(1.5, theme::ACCENT));
    }

    for (index, node) in def.nodes.iter().enumerate() {
        let index = index as u32;
        let area = area(node.position);
        let response = ui.interact(area, id.with(("node", index)), Sense::click_and_drag());
        let picked = editor.behavior.picked == Some(index);
        if response.clicked() {
            match editor.behavior.linking.take() {
                Some(from) if from != index => editor.link_behavior(from, index),
                _ => editor.behavior.picked = Some(index),
            }
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            let moved = response.drag_delta();
            editor.behavior.picked = Some(index);
            // with alt only the node, what is under it stays
            let whole = !ui.input(|input| input.modifiers.alt);
            editor.move_behavior_node(index, Vec2::new(moved.x, moved.y), whole);
        }
        let mut gone = false;
        response.context_menu(|ui| {
            editor.behavior.picked = Some(index);
            if node.kind.slots() != Slots::None {
                ui.menu_button("Add under it", |ui| {
                    if let Some(kind) = kind_menu(ui) {
                        editor.add_behavior_node(kind, Vec2::ZERO, Some(index));
                        ui.close();
                    }
                });
                if theme::menu_item(ui, icon::LINK, "Put a node under it") {
                    editor.behavior.linking = Some(index);
                }
            }
            let hangs = def.parent(index).is_some();
            if theme::menu_item_enabled(ui, hangs, icon::X, "Take from the node above") {
                editor.edit_behavior(false, |def| def.unlink(index));
            }
            if theme::menu_item_enabled(ui, def.root != index, icon::FLAG, "Start the tree here") {
                editor.edit_behavior(false, |def| def.set_root(index));
            }
            if theme::menu_item(ui, icon::TRASH, "Delete") {
                editor.delete_behavior_node();
                gone = true;
            }
        });
        if gone {
            // what is drawn from here on would be of the tree as it was
            return;
        }

        let hovered = response.hovered();
        let fill = match (picked, hovered) {
            (true, _) => theme::SURFACE_ACTIVE,
            (false, true) => theme::SURFACE_HOVER,
            (false, false) => theme::SURFACE,
        };
        let edge = match picked || editor.behavior.linking == Some(index) {
            true => theme::ACCENT,
            false => theme::BORDER,
        };
        painter.rect_filled(area, round, fill);
        let stripe = Rect::from_min_size(area.min, egui::vec2(STRIPE, area.height()));
        painter.rect_filled(stripe.shrink2(egui::vec2(0.0, 3.0)), 0.0, tint(&node.kind));
        painter.rect_stroke(
            area,
            round,
            Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        let left = area.left() + STRIPE + 8.0;
        let named = !node.name.is_empty();
        let title = painter.layout_no_wrap(node.title(), font.clone(), theme::TEXT);
        let top = match named {
            true => area.top() + 5.0,
            false => area.center().y - title.size().y * 0.5,
        };
        // a long title ends at the edge of its node
        let inside =
            Rect::from_min_max(Pos2::new(left, area.top()), area.max - egui::vec2(6.0, 0.0));
        painter.with_clip_rect(inside.intersect(rect)).galley(
            Pos2::new(left, top),
            title,
            theme::TEXT,
        );
        if named {
            let at = Pos2::new(left, area.bottom() - 5.0);
            painter.with_clip_rect(inside.intersect(rect)).text(
                at,
                egui::Align2::LEFT_BOTTOM,
                node.kind.summary(),
                small.clone(),
                theme::TEXT_WEAK,
            );
        }
        if def.root == index {
            let at = area.right_top() + egui::vec2(-6.0, -3.0);
            painter.text(
                at,
                egui::Align2::RIGHT_BOTTOM,
                "start",
                small.clone(),
                theme::ACCENT,
            );
        }
    }

    let hint = match editor.behavior.linking {
        Some(_) => "Click the node that goes under it, Escape to cancel",
        None if def.nodes.is_empty() => "Right click to add a node",
        None => {
            "Right click for nodes · drag moves a node with what is under it, Alt only the node"
        }
    };
    painter.text(
        rect.left_bottom() + egui::vec2(10.0, -8.0),
        egui::Align2::LEFT_BOTTOM,
        hint,
        egui::FontId::proportional(12.0),
        theme::TEXT_WEAK,
    );
}

/// Dropdown over the keys of the tree.
fn pick_key(ui: &mut egui::Ui, salt: &str, value: &mut String, def: &BehaviorDef, places: bool) {
    let known = def.key(value).is_some();
    let text = match (value.is_empty(), known) {
        (true, _) => "none".to_owned(),
        (false, true) => value.clone(),
        (false, false) => format!("{value} (missing)"),
    };
    egui::ComboBox::from_id_salt(salt)
        .selected_text(text)
        .width(ui.available_width().min(180.0))
        .show_ui(ui, |ui| {
            for key in &def.keys {
                if places && !key.kind.is_place() {
                    continue;
                }
                let label = format!("{}  ({})", key.name, key.kind.label());
                if ui.selectable_label(*value == key.name, label).clicked() {
                    *value = key.name.clone();
                }
            }
        });
}

fn test_label(test: &KeyTest) -> &'static str {
    match test {
        KeyTest::Set => "is known",
        KeyTest::Unset => "is not known",
        KeyTest::Is(_) => "is",
        KeyTest::Greater(_) => "greater than",
        KeyTest::Less(_) => "less than",
        KeyTest::Equals(_) => "equals",
        KeyTest::Text(_) => "is the text",
        KeyTest::Nearer(_) => "nearer than",
        KeyTest::Further(_) => "further than",
    }
}

fn test_ui(ui: &mut egui::Ui, test: &mut KeyTest) {
    let tests = [
        KeyTest::Set,
        KeyTest::Unset,
        KeyTest::Is(true),
        KeyTest::Greater(0.0),
        KeyTest::Less(0.0),
        KeyTest::Equals(0),
        KeyTest::Text(String::new()),
        KeyTest::Nearer(5.0),
        KeyTest::Further(5.0),
    ];
    row(ui, "test", |ui| {
        let current = test_label(test);
        egui::ComboBox::from_id_salt("test")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for other in tests {
                    let label = test_label(&other);
                    if ui.selectable_label(label == current, label).clicked() && label != current {
                        *test = other;
                    }
                }
            });
    });
    match test {
        KeyTest::Set | KeyTest::Unset => {}
        KeyTest::Is(value) => row(ui, "value", |ui| {
            theme::switch(ui, value);
        }),
        KeyTest::Greater(value) | KeyTest::Less(value) => row(ui, "value", |ui| {
            ui.add(egui::DragValue::new(value).speed(0.05));
        }),
        KeyTest::Equals(value) => row(ui, "value", |ui| {
            ui.add(egui::DragValue::new(value));
        }),
        KeyTest::Text(value) => row(ui, "value", |ui| {
            fill(ui, egui::TextEdit::singleline(value));
        }),
        KeyTest::Nearer(value) | KeyTest::Further(value) => {
            row(ui, "metres", |ui| drag(ui, value, 0.05, 0.0));
        }
    }
}

fn value_label(value: &SetValue) -> &'static str {
    match value {
        SetValue::Nothing => "nothing",
        SetValue::Bool(_) => "bool",
        SetValue::Int(_) => "int",
        SetValue::Float(_) => "float",
        SetValue::Text(_) => "text",
        SetValue::Point(_) => "point",
        SetValue::Here => "where it stands",
        SetValue::Key(_) => "another key",
    }
}

fn value_ui(ui: &mut egui::Ui, value: &mut SetValue, def: &BehaviorDef) {
    let values = [
        SetValue::Nothing,
        SetValue::Bool(true),
        SetValue::Int(0),
        SetValue::Float(0.0),
        SetValue::Text(String::new()),
        SetValue::Point(bevy::math::Vec3::ZERO),
        SetValue::Here,
        SetValue::Key(String::new()),
    ];
    row(ui, "to", |ui| {
        let current = value_label(value);
        egui::ComboBox::from_id_salt("value kind")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for other in values {
                    let label = value_label(&other);
                    if ui.selectable_label(label == current, label).clicked() && label != current {
                        *value = other;
                    }
                }
            });
    });
    match value {
        SetValue::Nothing | SetValue::Here => {}
        SetValue::Bool(value) => row(ui, "value", |ui| {
            theme::switch(ui, value);
        }),
        SetValue::Int(value) => row(ui, "value", |ui| {
            ui.add(egui::DragValue::new(value));
        }),
        SetValue::Float(value) => row(ui, "value", |ui| {
            ui.add(egui::DragValue::new(value).speed(0.05));
        }),
        SetValue::Text(value) => row(ui, "value", |ui| {
            fill(ui, egui::TextEdit::singleline(value));
        }),
        SetValue::Point(value) => row(ui, "value", |ui| vec3(ui, value, 0.05)),
        SetValue::Key(value) => row(ui, "key", |ui| pick_key(ui, "from", value, def, false)),
    }
}

/// What a kind of node does, shown under its fields.
fn about(kind: &BehaviorKind) -> &'static str {
    match kind {
        BehaviorKind::Sequence { .. } => {
            "Asks its children from left to right and gives up with the first that fails."
        }
        BehaviorKind::Selector { .. } => {
            "Asks its children from left to right and is done with the first that is."
        }
        BehaviorKind::Parallel { .. } => "Asks all its children in every tick.",
        BehaviorKind::Invert => "Fails when its child is done, and is done when it fails.",
        BehaviorKind::Succeed => "Is done whatever its child says.",
        BehaviorKind::Repeat { .. } => {
            "Asks its child again when it is done, and fails when it does."
        }
        BehaviorKind::Cooldown { .. } => "After its child ended it fails for a while.",
        BehaviorKind::TimeLimit { .. } => "Ends its child and fails when it takes too long.",
        BehaviorKind::Check { .. } => "Done when the test holds, fails when it does not.",
        BehaviorKind::Wait { .. } => "Runs for a while, then it is done.",
        BehaviorKind::MoveTo { .. } => {
            "Walks to a point or an entity over the navigation mesh. Needs a nav agent."
        }
        BehaviorKind::PickPlace { .. } => {
            "Writes a place near the entity that can be walked to into a key."
        }
        BehaviorKind::Face { .. } => "Turns to a point or an entity.",
        BehaviorKind::Set { .. } => "Writes a key.",
        BehaviorKind::Shoot { .. } => "Aims at a point or an entity and holds the trigger.",
        BehaviorKind::Action { .. } => {
            "Asks the game to do something. It runs until the game says how it went."
        }
    }
}

/// The node that is picked.
pub fn node(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(def) = editor.behavior_doc().map(|doc| doc.def.clone()) else {
        return;
    };
    let Some(index) = editor
        .behavior
        .picked
        .filter(|index| (*index as usize) < def.nodes.len())
    else {
        ui.weak("Pick a node to change it.");
        return;
    };
    let node = &def.nodes[index as usize];
    theme::section(ui, node.kind.label());
    let mut name = node.name.clone();
    let mut kind = node.kind.clone();
    let slots = kind.slots();
    grid(ui, "behavior node", |ui| {
        row(ui, "name", |ui| {
            fill(
                ui,
                egui::TextEdit::singleline(&mut name).hint_text(node.kind.summary()),
            );
        });
        row(ui, "kind", |ui| {
            egui::ComboBox::from_id_salt("kind")
                .selected_text(kind.label())
                .show_ui(ui, |ui| {
                    // one that takes as many children, so nothing under it is lost
                    for other in BehaviorKind::all() {
                        if other.slots() != slots {
                            continue;
                        }
                        let same = other.label() == kind.label();
                        if ui.selectable_label(same, other.label()).clicked() && !same {
                            kind = other;
                        }
                    }
                });
        });
        match &mut kind {
            BehaviorKind::Sequence { reactive } | BehaviorKind::Selector { reactive } => {
                row(ui, "reactive", |ui| {
                    let tip = "Starts with the first child in every tick, so one further left can take over.";
                    theme::switch(ui, reactive).on_hover_text(tip);
                });
            }
            BehaviorKind::Parallel { until } => row(ui, "ends with", |ui| {
                ui.selectable_value(until, ParallelEnd::All, "all")
                    .on_hover_text("Done when all children are, fails with the first that fails.");
                ui.selectable_value(until, ParallelEnd::Any, "the first")
                    .on_hover_text("Ends with the first child that ends, the others are stopped.");
            }),
            BehaviorKind::Invert | BehaviorKind::Succeed => {}
            BehaviorKind::Repeat { times } => row(ui, "times", |ui| {
                ui.add(egui::DragValue::new(times).custom_formatter(|value, _| {
                    match value < 1.0 {
                        true => "forever".to_owned(),
                        false => format!("{value:.0}"),
                    }
                }));
            }),
            BehaviorKind::Cooldown { seconds } | BehaviorKind::TimeLimit { seconds } => {
                row(ui, "seconds", |ui| drag(ui, seconds, 0.05, 0.0));
            }
            BehaviorKind::Check { key, test } => {
                row(ui, "key", |ui| pick_key(ui, "key", key, &def, false));
                test_ui(ui, test);
            }
            BehaviorKind::Wait { seconds, spread } => {
                row(ui, "seconds", |ui| drag(ui, seconds, 0.05, 0.0));
                row(ui, "up to more", |ui| drag(ui, spread, 0.05, 0.0));
            }
            BehaviorKind::MoveTo { key, reach } => {
                row(ui, "to", |ui| pick_key(ui, "key", key, &def, true));
                row(ui, "reach", |ui| drag(ui, reach, 0.05, 0.0));
            }
            BehaviorKind::PickPlace { key, radius } => {
                row(ui, "into", |ui| pick_key(ui, "key", key, &def, true));
                row(ui, "radius", |ui| drag(ui, radius, 0.1, 0.0));
            }
            BehaviorKind::Face { key } => {
                row(ui, "at", |ui| pick_key(ui, "key", key, &def, true));
            }
            BehaviorKind::Set { key, value } => {
                row(ui, "key", |ui| pick_key(ui, "key", key, &def, false));
                value_ui(ui, value, &def);
            }
            BehaviorKind::Shoot { key, seconds } => {
                row(ui, "at", |ui| pick_key(ui, "key", key, &def, true));
                row(ui, "seconds", |ui| drag(ui, seconds, 0.05, 0.0));
            }
            BehaviorKind::Action { name, argument } => {
                let known: Vec<(String, String)> = (editor.project.schema.as_ref())
                    .map(|schema| &schema.behavior_actions[..])
                    .unwrap_or_default()
                    .iter()
                    .map(|action| (action.name.clone(), action.doc.clone()))
                    .collect();
                row(ui, "action", |ui| {
                    ui.add(egui::TextEdit::singleline(name).desired_width(110.0));
                    if !known.is_empty() {
                        egui::ComboBox::from_id_salt("known")
                            .selected_text("")
                            .width(18.0)
                            .show_ui(ui, |ui| {
                                for (other, doc) in &known {
                                    let mut item = ui.selectable_label(name == other, other);
                                    if !doc.is_empty() {
                                        item = item.on_hover_text(doc);
                                    }
                                    if item.clicked() {
                                        *name = other.clone();
                                    }
                                }
                            });
                    }
                });
                row(ui, "argument", |ui| {
                    fill(ui, egui::TextEdit::singleline(argument));
                });
            }
        }
    });
    ui.add_space(6.0);
    ui.weak(about(&kind));
    if matches!(kind, BehaviorKind::Action { .. }) {
        ui.weak("The game answers the BehaviorAction event and ends it with finish.");
    }
    if name != node.name || kind != node.kind {
        editor.edit_behavior(true, |def| {
            let node = &mut def.nodes[index as usize];
            node.name = name;
            node.kind = kind;
        });
    }
}
