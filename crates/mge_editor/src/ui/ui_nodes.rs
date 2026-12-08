//! The tree of the nodes of an interface.

use bevy_egui::egui::{self, Rect, Sense};
use mge_format::{UiDef, UiNodeDef, UiProblem, UiWidgetDef};

use super::assets::part;
use super::tree::{self, GAP, INDENT, PITCH};
use crate::project::UiDoc;
use crate::state::Editor;
use crate::theme::{self, icon};
use crate::ui_edit::{self, KINDS};

/// The node dragged inside the tree.
struct Moved(u32);

/// Near the edges a drag scrolls the tree.
const EDGE: f32 = 24.0;

pub fn kind_icon(widget: &UiWidgetDef) -> &'static str {
    match widget {
        UiWidgetDef::Panel => icon::SQUARE,
        UiWidgetDef::Text { .. } => icon::TEXT_T,
        UiWidgetDef::Image { .. } => icon::IMAGE,
        UiWidgetDef::Button { .. } => icon::CURSOR_CLICK,
        UiWidgetDef::Bar { .. } => icon::BATTERY_MEDIUM,
        UiWidgetDef::List { .. } => icon::LIST,
        UiWidgetDef::Slider { .. } => icon::SLIDERS_HORIZONTAL,
        UiWidgetDef::Toggle { .. } => icon::TOGGLE_LEFT,
        UiWidgetDef::Instance { .. } => icon::LINK,
        UiWidgetDef::Slot => icon::PUZZLE_PIECE,
        UiWidgetDef::Input { .. } => icon::TEXTBOX,
        UiWidgetDef::Tabs { .. } => icon::TABS,
    }
}

struct Line {
    id: u32,
    parent: Option<u32>,
    depth: usize,
    icon: &'static str,
    name: String,
    note: String,
    /// None when nothing is below.
    open: Option<bool>,
    problem: Option<String>,
}

/// What the panel wants done once it is drawn.
enum Wish {
    Select(Option<u32>),
    Fold(u32),
    Add(usize),
    Rename(u32),
    Renamed(u32, String),
    Delete(u32),
    Duplicate(u32),
    Wrap(u32),
    Copy(u32),
    Paste,
    Move(u32, Option<u32>, Option<u32>),
}

/// The value a node mainly shows, as a quiet note after its name.
fn note(node: &UiNodeDef) -> String {
    let named = |name: &str| format!("{{{name}}}");
    let shown = match &node.widget {
        UiWidgetDef::Text { text } => mge_format::parse_template(text)
            .into_iter()
            .find_map(|part| match part {
                mge_format::TemplatePart::Value { name, .. }
                | mge_format::TemplatePart::Plural { name, .. } => Some(named(&name)),
                mge_format::TemplatePart::Literal(_) => None,
            })
            .unwrap_or_default(),
        UiWidgetDef::Button { action, .. } if !action.is_empty() => format!("→ {action}"),
        UiWidgetDef::Bar { value, .. }
        | UiWidgetDef::Slider { value, .. }
        | UiWidgetDef::Toggle { value, .. }
        | UiWidgetDef::Input { value, .. }
        | UiWidgetDef::Tabs { value, .. }
            if !value.is_empty() =>
        {
            named(value)
        }
        UiWidgetDef::List { items } if !items.is_empty() => format!("× {items}"),
        UiWidgetDef::Instance { ui } => {
            let file = ui.as_str().rsplit('/').next().unwrap_or_default();
            file.trim_end_matches(crate::project::UI_EXTENSION)
                .to_owned()
        }
        _ => String::new(),
    };
    if shown.is_empty() && !node.visible_if.is_empty() {
        return format!("if {}", node.visible_if);
    }
    shown
}

fn problem_text(problem: &UiProblem) -> (Option<usize>, String) {
    match problem {
        UiProblem::DuplicateId { node } => (Some(*node), "another node has the same id".into()),
        UiProblem::MissingParent { node } => (Some(*node), "its parent does not exist".into()),
        UiProblem::Cycle { node } => (Some(*node), "it is below itself".into()),
        UiProblem::ListChildren { node, found } => (
            Some(*node),
            format!("a list repeats exactly one child, this one has {found}"),
        ),
        UiProblem::UnknownStyle { node } => (Some(*node), "its style does not exist".into()),
        UiProblem::UnknownParentStyle { style } => (
            None,
            format!("style {style} builds on a style that does not exist"),
        ),
        UiProblem::SelfInstance { node } => (Some(*node), "it shows its own interface".into()),
    }
}

/// What is wrong with a document, by position of the node.
pub fn problems(editor: &Editor, doc: &UiDoc) -> Vec<(Option<usize>, String)> {
    let interfaces = &editor.project.interfaces;
    let theme = (doc.def.theme.as_ref())
        .and_then(|theme| interfaces.iter().find(|other| other.path == *theme))
        .map(|other| &other.def);
    let found = doc.def.problems(doc.path.as_str(), theme);
    found.iter().map(problem_text).collect()
}

fn line(def: &UiDef, node: &UiNodeDef, depth: usize, open: Option<bool>) -> Line {
    let kind = KINDS[ui_edit::kind_of(&node.widget)];
    Line {
        id: node.id,
        parent: node.parent,
        depth,
        icon: kind_icon(&node.widget),
        name: if node.name.is_empty() {
            kind.to_owned()
        } else {
            node.name.clone()
        },
        note: note(node),
        open: open.filter(|_| def.children(Some(node.id)).next().is_some()),
        problem: None,
    }
}

fn lines(editor: &Editor, doc: &UiDoc) -> Vec<Line> {
    let def = &doc.def;
    let query = editor.ui_edit.search.trim().to_lowercase();
    let mut lines = Vec::new();
    if query.is_empty() {
        // depth first, what is on the stack is still to be listed
        let mut open: Vec<(&UiNodeDef, usize)> = def.children(None).map(|node| (node, 0)).collect();
        open.reverse();
        // a tree with a loop would never end
        while let Some((node, depth)) = open.pop()
            && lines.len() <= def.nodes.len()
        {
            let unfolded = !editor.ui_edit.collapsed.contains(&node.id);
            lines.push(line(def, node, depth, Some(unfolded)));
            if unfolded {
                let below: Vec<_> = def.children(Some(node.id)).collect();
                open.extend(below.into_iter().rev().map(|child| (child, depth + 1)));
            }
        }
    } else {
        for node in &def.nodes {
            let line = line(def, node, 0, None);
            if line.name.to_lowercase().contains(&query)
                || line.note.to_lowercase().contains(&query)
            {
                lines.push(line);
            }
        }
    }
    for (at, text) in problems(editor, doc) {
        let id = at.and_then(|at| def.nodes.get(at)).map(|node| node.id);
        if let Some(line) = lines.iter_mut().find(|line| Some(line.id) == id) {
            line.problem.get_or_insert(text);
        }
    }
    lines
}

fn add_items(ui: &mut egui::Ui, wishes: &mut Vec<Wish>) {
    for (kind, name) in KINDS.iter().enumerate() {
        if theme::menu_item(ui, kind_icon(&ui_edit::widget_of(kind)), name) {
            wishes.push(Wish::Add(kind));
        }
    }
}

fn node_items(ui: &mut egui::Ui, id: u32, can_paste: bool, wishes: &mut Vec<Wish>) {
    ui.menu_button("Add", |ui| add_items(ui, wishes));
    ui.separator();
    if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Rename") {
        wishes.push(Wish::Rename(id));
    }
    if theme::menu_item(ui, icon::COPY, "Duplicate") {
        wishes.push(Wish::Duplicate(id));
    }
    if theme::menu_item(ui, icon::SQUARE, "Wrap in Panel") {
        wishes.push(Wish::Wrap(id));
    }
    ui.separator();
    if theme::menu_item(ui, icon::COPY, "Copy") {
        wishes.push(Wish::Copy(id));
    }
    if theme::menu_item_enabled(ui, can_paste, icon::CLIPBOARD, "Paste") {
        wishes.push(Wish::Paste);
    }
    ui.separator();
    if theme::menu_item(ui, icon::TRASH, "Delete") {
        wishes.push(Wish::Delete(id));
    }
}

fn keys(ui: &egui::Ui, editor: &mut Editor, lines: &[Line], wishes: &mut Vec<Wish>) {
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    let command = ui.input(|input| input.modifiers.command);
    if command && pressed(egui::Key::F) {
        editor.ui_edit.focus_search = true;
    }
    let selected = editor.ui_edit.node;
    let at = selected.and_then(|id| lines.iter().position(|line| line.id == id));
    if let Some(step) = tree::step(ui)
        && !lines.is_empty()
    {
        let next = lines[tree::stepped(at, step, lines.len())].id;
        editor.ui_edit.reveal = Some(next);
        wishes.push(Wish::Select(Some(next)));
    }
    for event in ui.input(|input| input.events.clone()) {
        match (event, selected) {
            (egui::Event::Copy, Some(id)) => wishes.push(Wish::Copy(id)),
            (egui::Event::Paste(_), _) => wishes.push(Wish::Paste),
            _ => {}
        }
    }
    let (Some(id), Some(at)) = (selected, at) else {
        return;
    };
    let line = &lines[at];
    if pressed(egui::Key::F2) {
        wishes.push(Wish::Rename(id));
    } else if pressed(egui::Key::Delete) {
        wishes.push(Wish::Delete(id));
    } else if command && pressed(egui::Key::D) {
        wishes.push(Wish::Duplicate(id));
    } else if pressed(egui::Key::ArrowRight) && line.open == Some(false) {
        wishes.push(Wish::Fold(id));
    } else if pressed(egui::Key::ArrowLeft) {
        if line.open == Some(true) {
            wishes.push(Wish::Fold(id));
        } else if line.parent.is_some() {
            wishes.push(Wish::Select(line.parent));
        }
    }
}

/// Where a drop at a height of the tree lands: parent, the child it goes
/// before, and the mark to draw (row to frame, or row and depth of a line).
fn target(
    def: &UiDef,
    lines: &[Line],
    at: f32,
) -> (Option<u32>, Option<u32>, Result<usize, (usize, usize)>) {
    let index = at.floor().max(0.0) as usize;
    let Some(line) = lines.get(index) else {
        return (None, None, Err((lines.len(), 0)));
    };
    let part = at.fract();
    if part < 0.25 {
        (line.parent, Some(line.id), Err((index, line.depth)))
    } else if part <= 0.75 {
        (Some(line.id), None, Ok(index))
    } else if line.open == Some(true) {
        let first = def.children(Some(line.id)).next().map(|child| child.id);
        (Some(line.id), first, Err((index + 1, line.depth + 1)))
    } else {
        let mut siblings = def
            .children(line.parent)
            .skip_while(|child| child.id != line.id);
        let next = siblings.nth(1).map(|child| child.id);
        (line.parent, next, Err((index + 1, line.depth)))
    }
}

fn rows(ui: &mut egui::Ui, editor: &mut Editor, lines: &[Line], wishes: &mut Vec<Wish>) {
    let view = ui.max_rect();
    let moving = egui::DragAndDrop::payload::<Moved>(ui.ctx()).map(|moved| moved.0);
    let searching = !editor.ui_edit.search.trim().is_empty();
    let reveal =
        (editor.ui_edit.reveal.take()).and_then(|id| lines.iter().position(|line| line.id == id));
    let can_paste = !editor.ui_edit.clipboard.is_empty();
    let selected = editor.ui_edit.node;
    let mut renaming = editor.ui_edit.renaming.take();
    egui::ScrollArea::vertical()
        .id_salt("ui nodes")
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            let width = ui.available_width();
            let origin = tree::rows(ui, viewport, lines.len(), reveal, |ui, index, rect| {
                let line = &lines[index];
                if let Some((id, text, fresh)) = &mut renaming
                    && *id == line.id
                {
                    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    match theme::rename_row(&mut ui, line.depth, text, fresh) {
                        Some(true) => wishes.push(Wish::Renamed(*id, std::mem::take(text))),
                        Some(false) => {}
                        None => return,
                    }
                    renaming = None;
                    return;
                }
                let look = tree::Look {
                    depth: line.depth,
                    icon: line.icon,
                    name: &line.name,
                    note: &line.note,
                    selected: selected == Some(line.id),
                    open: line.open,
                    ..Default::default()
                };
                let hit = tree::row(
                    ui,
                    rect,
                    ("ui node", line.id),
                    &look,
                    Sense::click_and_drag(),
                );
                if let Some(problem) = &line.problem {
                    let dot = rect.right_center() - egui::vec2(10.0, 0.0);
                    ui.painter().circle_filled(dot, 3.5, theme::WARN);
                    hit.row.clone().on_hover_text(problem);
                }
                if hit.fold {
                    wishes.push(Wish::Fold(line.id));
                } else if hit.row.double_clicked() {
                    wishes.push(Wish::Rename(line.id));
                } else if hit.row.clicked()
                    || (hit.row.secondary_clicked() && selected != Some(line.id))
                {
                    wishes.push(Wish::Select(Some(line.id)));
                }
                if hit.row.drag_started() && !searching {
                    egui::DragAndDrop::set_payload(ui.ctx(), Moved(line.id));
                }
                if hit.row.dragged()
                    && !searching
                    && let Some(pointer) = ui.ctx().pointer_interact_pos()
                {
                    let layer =
                        egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("ui node drag"));
                    ui.ctx().layer_painter(layer).text(
                        pointer + egui::vec2(14.0, 10.0),
                        egui::Align2::LEFT_TOP,
                        &line.name,
                        egui::FontId::proportional(13.0),
                        theme::TEXT_STRONG,
                    );
                }
                hit.row
                    .context_menu(|ui| node_items(ui, line.id, can_paste, wishes));
            });
            let Some(id) = moving else {
                return;
            };
            let Some(pointer) = ui.ctx().pointer_interact_pos() else {
                return;
            };
            if !view.contains(pointer) {
                return;
            }
            if pointer.y < view.top() + EDGE {
                ui.scroll_with_delta(egui::vec2(0.0, 10.0));
                ui.ctx().request_repaint();
            } else if pointer.y > view.bottom() - EDGE {
                ui.scroll_with_delta(egui::vec2(0.0, -10.0));
                ui.ctx().request_repaint();
            }
            let Some(doc) = editor.ui_doc() else {
                return;
            };
            let (parent, before, mark) = target(&doc.def, lines, (pointer.y - origin.y) / PITCH);
            if parent.is_some_and(|parent| doc.def.subtree(id).contains(&parent)) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
                return;
            }
            let painter = ui.painter();
            match mark {
                Ok(index) => {
                    let top = egui::pos2(origin.x, origin.y + index as f32 * PITCH);
                    let rect = Rect::from_min_size(top, egui::vec2(width, PITCH - GAP));
                    painter.rect_stroke(
                        rect,
                        egui::CornerRadius::same(theme::RADIUS),
                        (1.5, theme::ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                Err((index, depth)) => {
                    let y = origin.y + index as f32 * PITCH - GAP * 0.5;
                    let left = origin.x + 8.0 + depth as f32 * INDENT;
                    painter.circle_filled(egui::pos2(left, y), 3.0, theme::ACCENT);
                    painter.hline(left..=origin.x + width - 4.0, y, (2.0, theme::ACCENT));
                }
            }
            if ui.input(|input| input.pointer.any_released()) {
                wishes.push(Wish::Move(id, parent, before));
            }
        });
    editor.ui_edit.renaming = renaming;
}

fn apply(editor: &mut Editor, wish: Wish) {
    let selected = editor.ui_edit.node;
    let clipboard = match &wish {
        Wish::Paste => editor.ui_edit.clipboard.clone(),
        _ => Vec::new(),
    };
    let Some(doc) = editor.ui_doc_mut() else {
        return;
    };
    // the node to select, or why nothing happened
    let done: Result<Option<u32>, &'static str> = match wish {
        Wish::Select(id) => {
            editor.ui_edit.select_node(id);
            return;
        }
        Wish::Fold(id) => {
            let collapsed = &mut editor.ui_edit.collapsed;
            if !collapsed.remove(&id) {
                collapsed.insert(id);
            }
            return;
        }
        Wish::Rename(id) => {
            let name = doc.def.node(id).map(|node| node.name.clone());
            editor.ui_edit.renaming = name.map(|name| (id, name, true));
            editor.ui_edit.node = Some(id);
            return;
        }
        Wish::Copy(id) => {
            editor.ui_edit.clipboard = ui_edit::copy_node(doc, id);
            return;
        }
        Wish::Renamed(id, name) => {
            let name = name.trim().to_owned();
            if doc.def.node(id).is_some_and(|node| node.name != name) {
                doc.checkpoint(false);
                if let Some(node) = doc.def.nodes.iter_mut().find(|node| node.id == id) {
                    node.name = name;
                }
                doc.touch();
            }
            Ok(None)
        }
        Wish::Add(kind) => ui_edit::add_node(doc, selected, ui_edit::widget_of(kind)).map(Some),
        Wish::Delete(id) => {
            let parent = doc.def.node(id).and_then(|node| node.parent);
            ui_edit::delete_node(doc, id);
            editor.ui_edit.node = parent;
            Ok(None)
        }
        Wish::Duplicate(id) => ui_edit::duplicate_node(doc, id).map(Some),
        Wish::Wrap(id) => Ok(ui_edit::wrap_node(doc, id)),
        Wish::Paste => ui_edit::paste_nodes(doc, selected, &clipboard).map(Some),
        Wish::Move(id, parent, before) => {
            ui_edit::move_node(doc, id, parent, before).map(|()| Some(id))
        }
    };
    match done {
        Ok(Some(id)) => {
            // what was added into a closed node has to be seen
            let parent = (editor.ui_doc()).and_then(|doc| doc.def.node(id)?.parent);
            if let Some(parent) = parent {
                editor.ui_edit.collapsed.remove(&parent);
            }
            editor.ui_edit.node = Some(id);
            editor.ui_edit.reveal = Some(id);
        }
        Ok(None) => {}
        Err(why) => editor.status = why.to_owned(),
    }
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.ui_doc() else {
        ui.centered_and_justified(|ui| {
            ui.weak("Open an interface from the assets, or create one there.");
        });
        return;
    };
    let lines = lines(editor, doc);
    let count = doc.def.nodes.len();
    let wrong = problems(editor, doc).len();
    let mut wishes = Vec::new();

    let full = ui.available_rect_before_wrap();
    let back = ui.interact(full, ui.id().with("back"), Sense::click());
    ui.horizontal(|ui| {
        let edit = &mut editor.ui_edit;
        tree::search(
            ui,
            "ui node search",
            "Search nodes",
            1,
            &mut edit.search,
            &mut edit.focus_search,
        );
        let plus = egui::RichText::new(icon::PLUS).font(theme::icon_font(15.0));
        ui.menu_button(plus, |ui| add_items(ui, &mut wishes))
            .response
            .on_hover_text("Add a node");
    });
    ui.add_space(4.0);
    let rest = ui.available_rect_before_wrap();
    let (body, footer) = tree::areas(ui);
    if editor.keyboard_free && editor.ui_edit.renaming.is_none() && ui.rect_contains_pointer(full) {
        keys(ui, editor, &lines, &mut wishes);
    }
    part(ui, body, |ui| rows(ui, editor, &lines, &mut wishes));
    let status = match (count, wrong) {
        (1, 0) => "1 node".to_owned(),
        (count, 0) => format!("{count} nodes"),
        (count, 1) => format!("{count} nodes, 1 problem"),
        (count, wrong) => format!("{count} nodes, {wrong} problems"),
    };
    part(ui, footer, |ui| tree::status(ui, status));
    ui.allocate_rect(rest, Sense::hover());
    if back.clicked() {
        wishes.push(Wish::Select(None));
    }
    let can_paste = !editor.ui_edit.clipboard.is_empty();
    back.context_menu(|ui| {
        ui.menu_button("Add", |ui| add_items(ui, &mut wishes));
        if theme::menu_item_enabled(ui, can_paste, icon::CLIPBOARD, "Paste") {
            wishes.push(Wish::Paste);
        }
    });
    for wish in wishes {
        apply(editor, wish);
    }
}
