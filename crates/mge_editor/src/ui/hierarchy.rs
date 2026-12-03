//! Entity tree of the active map or prefab.

use std::collections::{HashMap, HashSet};

use bevy_egui::egui::{self, Color32, Rect, Sense, pos2, vec2};
use mge_format::{AssetRef, ComponentDef, EntityDef, EntityId};

use super::assets::part;
use crate::{
    browse::Fuzzy,
    state::{Editor, Rename, RenameTarget},
    theme::{self, icon},
};

/// Entities dragged inside the tree.
struct Moved(Vec<EntityId>);

const ROW: f32 = theme::CONTROL;
/// Space between two rows.
const GAP: f32 = 1.0;
const PITCH: f32 = ROW + GAP;
const INDENT: f32 = 14.0;
/// Near the edges a drag scrolls the tree.
const EDGE: f32 = 24.0;

/// What the parts of one frame share.
struct Pass {
    rename: Option<Rename>,
    renamed: Option<bool>,
    /// Entity whose name field opens after this frame.
    start: Option<EntityId>,
    /// The selection as it was when the frame began.
    chosen: HashSet<EntityId>,
    /// Entities of the rows from top to bottom.
    order: Vec<EntityId>,
    searching: bool,
}

struct Row {
    id: EntityId,
    depth: usize,
    /// Entity it is shown below.
    parent: Option<EntityId>,
    name: String,
    icon: &'static str,
    children: bool,
    open: bool,
    instance: Option<AssetRef>,
    /// Names of the entities above it, only filled while searching.
    path: String,
    /// Letters of the name the search found.
    hits: Vec<usize>,
}

enum Line {
    Entity(Row),
    /// A collider of an entity, each can be moved on its own.
    Collider {
        owner: EntityId,
        /// Index among the components.
        index: usize,
        number: usize,
        depth: usize,
    },
}

impl Line {
    fn row(&self) -> Option<&Row> {
        match self {
            Line::Entity(row) => Some(row),
            Line::Collider { .. } => None,
        }
    }
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let full = ui.available_rect_before_wrap();
    // registered first, so it only gets what nothing above it takes
    let back = ui.interact(full, ui.id().with("back"), Sense::click());
    let reveal = editor.outline.seen != editor.selection;
    if reveal {
        editor.outline.seen = editor.selection;
        unfold_above(editor);
    }

    toolbar(ui, editor);
    ui.add_space(4.0);
    let mut rest = ui.available_rect_before_wrap();
    if !rest.height().is_finite() {
        rest.set_height(480.0);
    }
    let footer = Rect::from_min_max(pos2(rest.left(), rest.bottom() - ROW), rest.max);
    let body = Rect::from_min_max(rest.min, pos2(rest.right(), footer.top() - 4.0));

    let mut fuzzy = Fuzzy::new(&editor.outline.query);
    let lines = lines(editor, &mut fuzzy);
    let mut pass = Pass {
        rename: editor.rename.take(),
        renamed: None,
        start: None,
        chosen: editor.chosen().into_iter().collect(),
        order: lines
            .iter()
            .filter_map(Line::row)
            .map(|row| row.id)
            .collect(),
        searching: !fuzzy.is_empty(),
    };
    // the tab never holds the focus, so the shortcuts of the editor keep working
    if editor.keyboard_free && pass.rename.is_none() && ui.rect_contains_pointer(full) {
        keys(ui, editor, &mut pass, &lines);
    }
    part(ui, body, |ui| tree(ui, editor, &mut pass, &lines, reveal));
    part(ui, footer, |ui| status(ui, editor, &pass));
    ui.allocate_rect(rest, Sense::hover());

    if back.clicked() {
        editor.select(None);
    }
    back.context_menu(|ui| {
        if theme::menu_item_enabled(ui, !editor.clipboard.is_empty(), icon::CLIPBOARD, "Paste") {
            editor.paste();
        }
        ui.menu_button("Add", |ui| super::add_menu(ui, editor, None));
        ui.separator();
        fold_items(ui, editor);
    });

    editor.rename = pass.rename;
    if let Some(keep) = pass.renamed {
        editor.finish_rename(keep);
    }
    if let Some(id) = pass.start {
        editor.select(Some(id));
        editor.start_rename(RenameTarget::Entity(id));
    }
}

/// Opens everything above the selection, so its row is shown.
fn unfold_above(editor: &mut Editor) {
    let parent = |editor: &Editor, id| editor.entity(id).and_then(|entity| entity.parent);
    let mut above = editor.selection.and_then(|id| parent(editor, id));
    // a broken file could hold a loop
    for _ in 0..editor.map().def.entities.len() {
        let Some(id) = above else {
            break;
        };
        editor.outline.closed.remove(&id);
        above = parent(editor, id);
    }
}

fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let buttons = 3.0 * (theme::CONTROL + 4.0) + 24.0;
        let width = (ui.available_width() - buttons).max(60.0);
        let field = ui.add(
            egui::TextEdit::singleline(&mut editor.outline.query)
                .id(egui::Id::new("entity search"))
                .desired_width(width)
                .hint_text("Search entities"),
        );
        if std::mem::take(&mut editor.outline.focus_search) {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            editor.outline.query.clear();
        }
        let plus = egui::RichText::new(icon::PLUS).font(theme::icon_font(15.0));
        ui.menu_button(plus, |ui| super::add_menu(ui, editor, None))
            .response
            .on_hover_text("Add an entity");
        if theme::icon_button(ui, icon::CARET_DOUBLE_DOWN, "Unfold everything").clicked() {
            editor.outline.closed.clear();
        }
        if theme::icon_button(ui, icon::CARET_DOUBLE_UP, "Fold everything").clicked() {
            fold_all(editor);
        }
    });
}

fn fold_all(editor: &mut Editor) {
    let parents: Vec<EntityId> = editor
        .map()
        .def
        .entities
        .iter()
        .filter_map(|entity| entity.parent)
        .collect();
    editor.outline.closed = parents.into_iter().collect();
}

fn fold_items(ui: &mut egui::Ui, editor: &mut Editor) {
    if theme::menu_item(ui, icon::CARET_DOUBLE_DOWN, "Unfold Everything") {
        editor.outline.closed.clear();
    }
    if theme::menu_item(ui, icon::CARET_DOUBLE_UP, "Fold Everything") {
        fold_all(editor);
    }
}

/// The rows from top to bottom: the tree, or what the search found.
fn lines(editor: &Editor, fuzzy: &mut Fuzzy) -> Vec<Line> {
    let entities = &editor.map().def.entities;
    let known: HashMap<EntityId, &EntityDef> =
        entities.iter().map(|entity| (entity.id, entity)).collect();
    let mut children: HashMap<Option<EntityId>, Vec<&EntityDef>> = HashMap::new();
    for entity in entities {
        // entities with a missing parent are shown at the top level
        let parent = entity.parent.filter(|parent| known.contains_key(parent));
        children.entry(parent).or_default().push(entity);
    }
    let row = |entity: &EntityDef, depth: usize| Row {
        id: entity.id,
        depth,
        parent: entity.parent.filter(|parent| known.contains_key(parent)),
        name: entity.name.clone(),
        icon: entity_icon(entity),
        children: children.contains_key(&Some(entity.id)),
        open: !editor.outline.closed.contains(&entity.id),
        instance: entity
            .components
            .iter()
            .find_map(|component| match component {
                ComponentDef::PrefabInstance(instance) => Some(instance.prefab.clone()),
                _ => None,
            }),
        path: String::new(),
        hits: Vec::new(),
    };

    if !fuzzy.is_empty() {
        let mut found: Vec<(f32, Row)> = entities
            .iter()
            .filter_map(|entity| {
                let score = fuzzy.score(&entity.name)?;
                let mut row = row(entity, 0);
                row.hits = fuzzy.hits(&entity.name);
                let mut names = Vec::new();
                let mut above = row.parent;
                while let Some(parent) = above.and_then(|id| known.get(&id))
                    && names.len() < entities.len()
                {
                    names.push(parent.name.as_str());
                    above = parent.parent;
                }
                names.reverse();
                row.path = names.join(" / ");
                Some((score, row))
            })
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        return found
            .into_iter()
            .map(|(_, row)| Line::Entity(row))
            .collect();
    }

    let mut lines = Vec::with_capacity(entities.len());
    // what is still to show, the next one last
    let mut todo: Vec<(&EntityDef, usize)> = children
        .get(&None)
        .into_iter()
        .flatten()
        .rev()
        .map(|entity| (*entity, 0))
        .collect();
    while let Some((entity, depth)) = todo.pop() {
        let row = row(entity, depth);
        let open = row.open;
        lines.push(Line::Entity(row));
        // an unfolded parent keeps them, so they do not come and go with the selection
        let parent = open && children.contains_key(&Some(entity.id));
        if editor.selection == Some(entity.id) || parent {
            let colliders = entity
                .components
                .iter()
                .enumerate()
                .filter(|(_, component)| matches!(component, ComponentDef::Collider { .. }));
            for (number, (index, _)) in colliders.enumerate() {
                lines.push(Line::Collider {
                    owner: entity.id,
                    index,
                    number,
                    depth: depth + 1,
                });
            }
        }
        if open && let Some(below) = children.get(&Some(entity.id)) {
            todo.extend(below.iter().rev().map(|entity| (*entity, depth + 1)));
        }
    }
    lines
}

fn keys(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, lines: &[Line]) {
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    let (shift, command) = ui.input(|input| (input.modifiers.shift, input.modifiers.command));
    if command && pressed(egui::Key::F) {
        editor.outline.focus_search = true;
    }
    if pressed(egui::Key::Escape) {
        editor.outline.query.clear();
    }
    if pass.order.is_empty() {
        return;
    }
    let last = pass.order.len() as isize - 1;
    let at = editor
        .selection
        .and_then(|selection| pass.order.iter().position(|id| *id == selection));
    let step = [
        (egui::Key::ArrowDown, 1),
        (egui::Key::ArrowUp, -1),
        (egui::Key::PageDown, 12),
        (egui::Key::PageUp, -12),
        (egui::Key::End, isize::MAX / 2),
        (egui::Key::Home, isize::MIN / 2),
    ]
    .into_iter()
    .find(|(key, _)| pressed(*key));
    if let Some((_, step)) = step {
        let next = match at {
            Some(at) => (at as isize + step).clamp(0, last),
            None if step > 0 => 0,
            None => last,
        };
        pick(editor, pass.order[next as usize], false, shift, &pass.order);
    }
    let row = editor.selection.and_then(|selection| {
        lines
            .iter()
            .filter_map(Line::row)
            .find(|row| row.id == selection)
    });
    if let Some(row) = row
        && !pass.searching
    {
        if pressed(egui::Key::ArrowRight) && row.children {
            editor.outline.closed.remove(&row.id);
        }
        if pressed(egui::Key::ArrowLeft) {
            if row.children && row.open {
                editor.outline.closed.insert(row.id);
            } else if let Some(parent) = row.parent {
                pick(editor, parent, false, false, &pass.order);
            }
        }
    }
    if pressed(egui::Key::F2)
        && let Some(id) = editor.selection
    {
        pass.start = Some(id);
    }
    if command && pressed(egui::Key::A) {
        let main = editor.selection.or(pass.order.first().copied());
        editor.select_all(pass.order.iter().copied(), main);
    }
    if command && pressed(egui::Key::G) && editor.selection.is_some() {
        editor.group(&editor.chosen());
    }
}

/// A click on a row: alone, added to the others, or as the end of a range.
fn pick(editor: &mut Editor, id: EntityId, toggle: bool, range: bool, order: &[EntityId]) {
    let place = |id: EntityId| order.iter().position(|other| *other == id);
    let anchor = editor.outline.anchor.or(editor.selection);
    if range
        && let Some(anchor) = anchor
        && let (Some(from), Some(to)) = (place(anchor), place(id))
    {
        let ids = order[from.min(to)..=from.max(to)].iter().copied();
        editor.select_all(ids, Some(id));
        editor.outline.anchor = Some(anchor);
    } else if toggle {
        let mut ids = editor.chosen();
        match ids.iter().position(|other| *other == id) {
            Some(at) => {
                ids.remove(at);
                let main = ids.last().copied();
                editor.select_all(ids, main);
            }
            None => {
                ids.push(id);
                editor.select_all(ids, Some(id));
            }
        }
        editor.outline.anchor = Some(id);
    } else {
        editor.select(Some(id));
        editor.outline.anchor = Some(id);
    }
    editor.sub_selection = None;
}

fn tree(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, lines: &[Line], reveal: bool) {
    if lines.is_empty() {
        let text = if pass.searching {
            "Nothing matches."
        } else {
            "Nothing here yet. Use Add in the toolbar."
        };
        ui.add_space(8.0);
        ui.weak(text);
        return;
    }
    let moving = egui::DragAndDrop::payload::<Moved>(ui.ctx()).map(|moved| moved.0.clone());
    let view = ui.max_rect();
    egui::ScrollArea::vertical()
        .id_salt("entities")
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            let width = ui.available_width();
            let origin = ui.cursor().min;
            let place = |index: usize| {
                Rect::from_min_size(origin + vec2(0.0, index as f32 * PITCH), vec2(width, ROW))
            };
            ui.allocate_rect(
                Rect::from_min_size(origin, vec2(width, lines.len() as f32 * PITCH)),
                Sense::hover(),
            );
            let index_of = |id: EntityId| {
                lines
                    .iter()
                    .position(|line| line.row().is_some_and(|row| row.id == id))
            };
            // a row that is being renamed has to be in view to take the keyboard
            let renaming = pass.rename.as_ref().and_then(|rename| match rename.target {
                RenameTarget::Entity(id) => index_of(id),
                _ => None,
            });
            let shown = reveal
                .then(|| editor.selection.and_then(index_of))
                .flatten();
            if let Some(index) = renaming.or(shown) {
                ui.scroll_to_rect(place(index), None);
            }
            let first = (viewport.min.y / PITCH).floor().max(0.0) as usize;
            let last = ((viewport.max.y / PITCH).ceil().max(0.0) as usize).min(lines.len());
            for (index, line) in lines.iter().enumerate().take(last).skip(first) {
                match line {
                    Line::Entity(row) => entry(ui, editor, pass, row, place(index)),
                    Line::Collider {
                        owner,
                        index: component,
                        number,
                        depth,
                    } => {
                        let name = format!("Collider {}", number + 1);
                        let grabbed = editor.selection == Some(*owner)
                            && editor.sub_selection == Some(*component);
                        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(place(index)));
                        ui.push_id(("collider", owner.0, *component), |ui| {
                            let row =
                                theme::list_row(ui, grabbed, *depth + 1, icon::BOUNDING_BOX, &name);
                            if row.clicked() {
                                if editor.selection != Some(*owner) {
                                    editor.select(Some(*owner));
                                }
                                editor.sub_selection = Some(*component);
                            }
                        });
                    }
                }
            }
            if let Some(ids) = moving.filter(|_| !pass.searching) {
                drop_on(ui, editor, lines, &ids, view, origin, width);
            }
        });
}

/// Where the dragged entities would go.
struct Target {
    parent: Option<EntityId>,
    /// Child of the parent they are put in front of, at its end without one.
    before: Option<EntityId>,
    mark: Mark,
}

enum Mark {
    /// Below the entity of this row.
    Into(usize),
    /// A line above this row, at a depth.
    Above(usize, usize),
}

/// `at` is the place of the pointer, counted in rows from the top.
fn target(lines: &[Line], at: f32, blocked: &HashSet<EntityId>) -> Option<Target> {
    let index = at.max(0.0).floor() as usize;
    if index >= lines.len() {
        return Some(Target {
            parent: None,
            before: None,
            mark: Mark::Above(lines.len(), 0),
        });
    }
    let row = lines[index].row()?;
    if blocked.contains(&row.id) {
        return None;
    }
    let free = |row: &&Row| !blocked.contains(&row.id);
    let part = at.max(0.0).fract();
    // children of a prefab instance come from the prefab
    let edge = if row.instance.is_some() { 0.5 } else { 0.25 };
    if part < edge {
        return Some(Target {
            parent: row.parent,
            before: Some(row.id),
            mark: Mark::Above(index, row.depth),
        });
    }
    if part <= 1.0 - edge && row.instance.is_none() {
        return Some(Target {
            parent: Some(row.id),
            before: None,
            mark: Mark::Into(index),
        });
    }
    let mut next = index + 1;
    while matches!(lines.get(next), Some(Line::Collider { .. })) {
        next += 1;
    }
    let below = || lines[next..].iter().filter_map(Line::row);
    if row.children && row.open && row.instance.is_none() {
        // in front of its first child
        let before = below()
            .take_while(|other| other.depth > row.depth)
            .filter(free)
            .find(|other| other.parent == Some(row.id));
        return Some(Target {
            parent: Some(row.id),
            before: before.map(|other| other.id),
            mark: Mark::Above(next, row.depth + 1),
        });
    }
    let before = below()
        .take_while(|other| other.depth >= row.depth)
        .filter(free)
        .find(|other| other.depth == row.depth && other.parent == row.parent);
    Some(Target {
        parent: row.parent,
        before: before.map(|other| other.id),
        mark: Mark::Above(next, row.depth),
    })
}

/// Shows where dragged entities would land and moves them on release.
fn drop_on(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lines: &[Line],
    ids: &[EntityId],
    view: Rect,
    origin: egui::Pos2,
    width: f32,
) {
    let Some(pointer) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    if !view.contains(pointer) {
        return;
    }
    if pointer.y < view.top() + EDGE {
        ui.scroll_with_delta(vec2(0.0, 10.0));
        ui.ctx().request_repaint();
    } else if pointer.y > view.bottom() - EDGE {
        ui.scroll_with_delta(vec2(0.0, -10.0));
        ui.ctx().request_repaint();
    }
    let blocked = editor.subtrees(ids);
    let Some(target) = target(lines, (pointer.y - origin.y) / PITCH, &blocked) else {
        ui.ctx().set_cursor_icon(egui::CursorIcon::NoDrop);
        return;
    };
    let painter = ui.painter();
    match target.mark {
        Mark::Into(index) => {
            let rect =
                Rect::from_min_size(origin + vec2(0.0, index as f32 * PITCH), vec2(width, ROW));
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(theme::RADIUS),
                (1.5, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        Mark::Above(index, depth) => {
            let y = origin.y + index as f32 * PITCH - GAP * 0.5;
            let left = origin.x + 8.0 + depth as f32 * INDENT;
            painter.circle_filled(pos2(left, y), 3.0, theme::ACCENT);
            painter.hline(left..=origin.x + width - 4.0, y, (2.0, theme::ACCENT));
        }
    }
    if ui.input(|input| input.pointer.any_released()) {
        editor.move_entities(ids, target.parent, target.before);
    }
}

/// The name with the letters the search hit set apart.
fn name_job(row: &Row, selected: bool) -> egui::text::LayoutJob {
    let format = |color, size| egui::TextFormat {
        font_id: egui::FontId::proportional(size),
        color,
        valign: egui::Align::Center,
        ..Default::default()
    };
    let plain = if selected {
        theme::TEXT_STRONG
    } else {
        theme::TEXT
    };
    let mut job = egui::text::LayoutJob::default();
    let mut run = String::new();
    let mut lit = false;
    for (at, letter) in row.name.chars().enumerate() {
        let hit = row.hits.binary_search(&at).is_ok();
        if hit != lit && !run.is_empty() {
            let color = if lit { theme::ACCENT_HOVER } else { plain };
            job.append(&std::mem::take(&mut run), 0.0, format(color, 13.0));
        }
        lit = hit;
        run.push(letter);
    }
    let color = if lit { theme::ACCENT_HOVER } else { plain };
    job.append(&run, 0.0, format(color, 13.0));
    if !row.path.is_empty() {
        job.append(&row.path, 10.0, format(theme::TEXT_WEAK, 11.5));
    }
    job
}

fn entry(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, row: &Row, rect: Rect) {
    let here = |target: &RenameTarget| *target == RenameTarget::Entity(row.id);
    if pass
        .rename
        .as_ref()
        .is_some_and(|rename| here(&rename.target))
    {
        // the text field must not change the height of its row
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        super::rename_field(
            &mut ui,
            &mut pass.rename,
            here,
            row.depth + 1,
            &mut pass.renamed,
        );
        return;
    }
    let id = ui.id().with(("row", row.id.0));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let selected = pass.chosen.contains(&row.id);
    let hover = ui
        .ctx()
        .animate_bool_with_time(id, response.hovered(), 0.08);
    let fill = if selected {
        theme::ACCENT_SOFT
    } else {
        Color32::TRANSPARENT.lerp_to_gamma(theme::SURFACE, hover)
    };
    let painter = ui.painter().clone();
    painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), fill);

    let left = rect.left() + 6.0 + row.depth as f32 * INDENT;
    let middle = rect.center().y;
    if row.children && !pass.searching {
        let caret = Rect::from_center_size(pos2(left + 7.0, middle), vec2(16.0, ROW));
        // registered after the row, so it gets the click
        let caret_hit = ui.interact(caret, ui.id().with(("fold", row.id.0)), Sense::click());
        let symbol = if row.open {
            icon::CARET_DOWN
        } else {
            icon::CARET_RIGHT
        };
        let color = if caret_hit.hovered() {
            theme::TEXT
        } else {
            theme::TEXT_WEAK
        };
        painter.text(
            caret.center(),
            egui::Align2::CENTER_CENTER,
            symbol,
            theme::icon_font(11.0),
            color,
        );
        if caret_hit.clicked() {
            let below: Vec<EntityId> = if ui.input(|input| input.modifiers.alt) {
                editor.subtrees(&[row.id]).into_iter().collect()
            } else {
                vec![row.id]
            };
            fold(editor, &below, row.open);
        }
    }
    let tint = if selected {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_WEAK
    };
    painter.text(
        pos2(left + 25.0, middle),
        egui::Align2::CENTER_CENTER,
        row.icon,
        theme::icon_font(15.0),
        tint,
    );
    let text = left + 38.0;
    let mut job = name_job(row, selected);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 6.0 - text).max(0.0));
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(text, middle - galley.size().y / 2.0),
        galley,
        theme::TEXT,
    );

    if response.clicked() {
        let (toggle, range) = ui.input(|input| (input.modifiers.command, input.modifiers.shift));
        pick(editor, row.id, toggle, range, &pass.order);
    }
    if response.double_clicked() {
        pass.start = Some(row.id);
    }
    if response.secondary_clicked() && !selected {
        pick(editor, row.id, false, false, &pass.order);
    }
    if !pass.searching {
        if response.drag_started() {
            if !selected {
                pick(editor, row.id, false, false, &pass.order);
            }
            egui::DragAndDrop::set_payload(ui.ctx(), Moved(editor.chosen()));
        }
        if response.dragged()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
            && let Some(moved) = egui::DragAndDrop::payload::<Moved>(ui.ctx())
        {
            // what is moved follows the pointer
            let text = match moved.0.len() {
                1 => row.name.clone(),
                count => format!("{count} entities"),
            };
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("entity drag"));
            ui.ctx().layer_painter(layer).text(
                pointer + vec2(14.0, 10.0),
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::proportional(13.0),
                theme::TEXT_STRONG,
            );
        }
    }
    response.context_menu(|ui| row_menu(ui, editor, pass, row));
}

/// Folds or unfolds entities.
fn fold(editor: &mut Editor, ids: &[EntityId], close: bool) {
    for id in ids {
        if close {
            editor.outline.closed.insert(*id);
        } else {
            editor.outline.closed.remove(id);
        }
    }
}

fn row_menu(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, row: &Row) {
    let chosen = editor.chosen();
    let many = chosen.len() > 1 && chosen.contains(&row.id);
    let ids = if many { chosen } else { vec![row.id] };
    let can_paste = !editor.clipboard.is_empty();

    if !many {
        if theme::menu_item(ui, icon::CROSSHAIR, "Focus") {
            editor.select(Some(row.id));
            editor.focus_requested = true;
        }
        if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
            pass.start = Some(row.id);
        }
        ui.separator();
    }
    if theme::menu_item(ui, icon::COPY, "Copy") {
        editor.copy_all(&ids);
    }
    if theme::menu_item_enabled(ui, can_paste, icon::CLIPBOARD, "Paste") {
        editor.paste();
    }
    if theme::menu_item(ui, icon::COPY, "Duplicate") {
        editor.duplicate_all(&ids);
    }
    if !many {
        theme::copy_item(ui, "Copy Name", &row.name);
    }
    ui.separator();
    if !many {
        match &row.instance {
            Some(prefab) => {
                if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Edit Prefab") {
                    let index = editor
                        .project
                        .prefabs
                        .iter()
                        .position(|other| other.path == *prefab);
                    match index {
                        Some(index) => editor.open_prefab(index),
                        None => {
                            editor.status =
                                format!("{} is not part of the project", prefab.as_str());
                        }
                    }
                }
            }
            None => {
                // children of a prefab instance come from the prefab
                ui.menu_button("Add Child", |ui| {
                    super::add_menu(ui, editor, Some(row.id));
                });
                if theme::menu_item(ui, icon::PACKAGE, "Make Prefab") {
                    editor.make_prefab(row.id);
                }
            }
        }
    }
    if theme::menu_item(ui, icon::FOLDER_SIMPLE_PLUS, "Group") {
        editor.group(&ids);
    }
    let nested = ids.iter().any(|id| {
        editor
            .entity(*id)
            .is_some_and(|entity| entity.parent.is_some())
    });
    if theme::menu_item_enabled(ui, nested, icon::ARROW_LINE_UP, "Move to Top Level") {
        editor.move_entities(&ids, None, None);
    }
    if !many && row.children && !pass.searching {
        ui.separator();
        let below: Vec<EntityId> = editor.subtrees(&[row.id]).into_iter().collect();
        if theme::menu_item(ui, icon::CARET_DOUBLE_DOWN, "Unfold All Below") {
            fold(editor, &below, false);
        }
        if theme::menu_item(ui, icon::CARET_DOUBLE_UP, "Fold All Below") {
            fold(editor, &below, true);
        }
    }
    ui.separator();
    let delete = if many {
        format!("Delete {} Entities", ids.len())
    } else {
        "Delete".to_owned()
    };
    if theme::menu_item(ui, icon::TRASH, &delete) {
        editor.delete_all(&ids);
    }
}

/// Line below the tree: how many entities there are and how many are picked.
fn status(ui: &mut egui::Ui, editor: &Editor, pass: &Pass) {
    let small = |text: String| egui::RichText::new(text).size(11.5).color(theme::TEXT_WEAK);
    let total = editor.map().def.entities.len();
    let mut text = if pass.searching {
        format!("{} of {total}", pass.order.len())
    } else {
        format!("{total} entities")
    };
    if pass.chosen.len() > 1 {
        text.push_str(&format!("  ·  {} selected", pass.chosen.len()));
    } else if !pass.searching && total > 1 {
        text.push_str("  ·  drag to reorder or to put below another");
    }
    ui.horizontal_centered(|ui| {
        ui.add_space(4.0);
        ui.add(egui::Label::new(small(text)).truncate());
    });
}

/// Icon telling what an entity mainly is.
fn entity_icon(entity: &EntityDef) -> &'static str {
    let has = |test: fn(&ComponentDef) -> bool| entity.components.iter().any(test);
    if has(|c| matches!(c, ComponentDef::PrefabInstance { .. })) {
        icon::PACKAGE
    } else if has(|c| matches!(c, ComponentDef::Light { .. })) {
        icon::LIGHTBULB
    } else if has(|c| matches!(c, ComponentDef::Camera { .. })) {
        icon::VIDEO_CAMERA
    } else if has(|c| matches!(c, ComponentDef::TilemapLayer { .. })) {
        icon::GRID_FOUR
    } else if has(|c| matches!(c, ComponentDef::Sprite { .. })) {
        icon::IMAGE
    } else if has(|c| matches!(c, ComponentDef::Mesh { .. } | ComponentDef::Model { .. })) {
        icon::CUBE
    } else if has(|c| matches!(c, ComponentDef::Collider { .. })) {
        icon::BOUNDING_BOX
    } else {
        icon::CIRCLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, depth: usize, parent: Option<u64>, children: bool) -> Line {
        Line::Entity(Row {
            id: EntityId(id),
            depth,
            parent: parent.map(EntityId),
            name: String::new(),
            icon: icon::CIRCLE,
            children,
            open: true,
            instance: None,
            path: String::new(),
            hits: Vec::new(),
        })
    }

    #[test]
    fn a_drop_lands_where_the_pointer_is() {
        // car { wheel, door }, light
        let lines = [
            row(1, 0, None, true),
            row(2, 1, Some(1), false),
            row(3, 1, Some(1), false),
            row(4, 0, None, false),
        ];
        let moving = HashSet::from([EntityId(4)]);
        let place = |at: f32| {
            let target = target(&lines, at, &moving)?;
            Some((target.parent.map(|id| id.0), target.before.map(|id| id.0)))
        };
        // onto the car, and below its upper edge in front of it
        assert_eq!(place(0.5), Some((Some(1), None)));
        assert_eq!(place(0.1), Some((None, Some(1))));
        // below an open parent is in front of its first child
        assert_eq!(place(0.9), Some((Some(1), Some(2))));
        // between the children, and after the last one
        assert_eq!(place(1.9), Some((Some(1), Some(3))));
        assert_eq!(place(2.9), Some((Some(1), None)));
        // not onto itself, below everything is the end of the top level
        assert_eq!(place(3.5), None);
        assert_eq!(place(9.0), Some((None, None)));
    }
}
