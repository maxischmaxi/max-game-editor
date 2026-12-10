//! Entity tree of the active map or prefab.

use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    sync::{Arc, OnceLock},
};

use bevy_egui::egui::{self, Rect, Sense, pos2, vec2};
use mge_format::{AssetRef, ComponentDef, EntityDef, EntityId};

use super::{
    assets::part,
    tree::{self, GAP, INDENT, PITCH, ROW},
};
use crate::{
    browse::Fuzzy,
    state::{Editor, Rename, RenameTarget},
    theme::{self, icon},
};

/// Entities dragged inside the tree.
pub(super) struct Moved(pub(super) Vec<EntityId>);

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
    order: Arc<Vec<EntityId>>,
    /// Line and place in `order` of each entity that has a row.
    place: Arc<HashMap<EntityId, (usize, usize)>>,
    searching: bool,
    /// Entities the viewport leaves out, theirs or one above them is hidden.
    unseen: HashSet<EntityId>,
    /// Entities the viewport does not pick.
    untouchable: HashSet<EntityId>,
}

/// The rows of the tree, kept until something they are made from changes.
struct Listing {
    /// Revision of the document, the folds and the search.
    key: (u64, u64, String),
    lines: Arc<Vec<Line>>,
    order: Arc<Vec<EntityId>>,
    place: Arc<HashMap<EntityId, (usize, usize)>>,
}

impl Listing {
    fn new(key: (u64, u64, String), lines: Vec<Line>) -> Self {
        let rows = lines
            .iter()
            .enumerate()
            .filter_map(|(line, entry)| Some((line, entry.row()?.id)));
        let mut order = Vec::new();
        let mut place = HashMap::new();
        for (line, id) in rows {
            place.insert(id, (line, order.len()));
            order.push(id);
        }
        Self {
            key,
            lines: Arc::new(lines),
            order: Arc::new(order),
            place: Arc::new(place),
        }
    }
}

/// Stands for which entities are folded, whatever order the sets have.
fn folds(outline: &crate::state::Outline) -> u64 {
    static HASHER: OnceLock<RandomState> = OnceLock::new();
    let hasher = HASHER.get_or_init(RandomState::new);
    let sum = |ids: &HashSet<EntityId>, salt: u8| {
        ids.iter().fold(ids.len() as u64, |sum, id| {
            sum.wrapping_add(hasher.hash_one((salt, id)))
        })
    };
    sum(&outline.closed, 0) ^ sum(&outline.parts, 1).rotate_left(1)
}

/// The rows to show, built again only after an edit, a fold or a new search.
fn listing(ui: &egui::Ui, editor: &Editor, fuzzy: &mut Fuzzy) -> Arc<Listing> {
    let outline = &editor.outline;
    let key = (
        editor.map().revision(),
        folds(outline),
        outline.query.clone(),
    );
    let id = egui::Id::new("hierarchy listing");
    if let Some(kept) = ui.data(|data| data.get_temp::<Arc<Listing>>(id))
        && kept.key == key
    {
        return kept;
    }
    let listing = Arc::new(Listing::new(key, lines(editor, fuzzy)));
    ui.data_mut(|data| data.insert_temp(id, listing.clone()));
    listing
}

struct Row {
    id: EntityId,
    depth: usize,
    /// Entity it is shown below.
    parent: Option<EntityId>,
    name: String,
    icon: &'static str,
    /// The player can click it.
    clickable: bool,
    children: bool,
    /// It has colliders, they are rows below it.
    colliders: bool,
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

impl Row {
    /// Something is below it that can be folded away.
    fn folds(&self) -> bool {
        self.children || self.colliders
    }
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
    // a collider grabbed in the viewport has to have its row
    if editor.selected_collider().is_some()
        && let Some(id) = editor.selection
    {
        editor.outline.closed.remove(&id);
        editor.outline.parts.insert(id);
    }

    toolbar(ui, editor);
    ui.add_space(4.0);
    let rest = ui.available_rect_before_wrap();
    let (body, footer) = tree::areas(ui);

    let mut fuzzy = Fuzzy::new(&editor.outline.query);
    let listing = listing(ui, editor, &mut fuzzy);
    let lines = listing.lines.clone();
    let mut pass = Pass {
        rename: editor.rename.take(),
        renamed: None,
        start: None,
        chosen: editor.chosen().into_iter().collect(),
        order: listing.order.clone(),
        place: listing.place.clone(),
        searching: !fuzzy.is_empty(),
        unseen: editor.unseen(),
        untouchable: editor.untouchable(),
    };
    // the tab never holds the focus, so the shortcuts of the editor keep working
    if editor.keyboard_free && pass.rename.is_none() && ui.rect_contains_pointer(full) {
        keys(ui, editor, &mut pass, &lines);
    }
    part(ui, body, |ui| tree(ui, editor, &mut pass, &lines, reveal));
    part(ui, footer, |ui| tree::status(ui, status(editor, &pass)));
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
        let outline = &mut editor.outline;
        tree::search(
            ui,
            "entity search",
            "Search entities",
            3,
            &mut outline.query,
            &mut outline.focus_search,
        );
        let plus = egui::RichText::new(icon::PLUS).font(theme::icon_font(15.0));
        ui.menu_button(plus, |ui| super::add_menu(ui, editor, None))
            .response
            .on_hover_text("Add an entity");
        if theme::icon_button(ui, icon::CARET_DOUBLE_DOWN, "Unfold everything").clicked() {
            unfold_all(editor);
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
    editor.outline.parts.clear();
    editor.sub_selection = None;
}

fn unfold_all(editor: &mut Editor) {
    let entities = &editor.map().def.entities;
    let parts: Vec<EntityId> = entities
        .iter()
        .filter(|entity| has_collider(entity))
        .map(|entity| entity.id)
        .collect();
    editor.outline.closed.clear();
    editor.outline.parts = parts.into_iter().collect();
}

fn has_collider(entity: &EntityDef) -> bool {
    let mut components = entity.components.iter();
    components.any(|component| matches!(component, ComponentDef::Collider { .. }))
}

fn fold_items(ui: &mut egui::Ui, editor: &mut Editor) {
    if theme::menu_item(ui, icon::CARET_DOUBLE_DOWN, "Unfold Everything") {
        unfold_all(editor);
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
    let outline = &editor.outline;
    // colliders alone start folded, children start unfolded
    let open = |entity: &EntityDef| match children.contains_key(&Some(entity.id)) {
        true => !outline.closed.contains(&entity.id),
        false => outline.parts.contains(&entity.id),
    };
    let row = |entity: &EntityDef, depth: usize| Row {
        id: entity.id,
        depth,
        parent: entity.parent.filter(|parent| known.contains_key(parent)),
        name: entity.name.clone(),
        icon: entity_icon(entity),
        clickable: entity
            .components
            .iter()
            .any(|c| matches!(c, ComponentDef::Interactable(_))),
        children: children.contains_key(&Some(entity.id)),
        colliders: has_collider(entity),
        open: open(entity),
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
        // they are folded like children, so they do not come and go with the selection
        if open {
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
    let at = editor
        .selection
        .and_then(|selection| pass.place.get(&selection))
        .map(|place| place.1);
    if let Some(step) = tree::step(ui) {
        let next = tree::stepped(at, step, pass.order.len());
        pick(editor, pass.order[next], false, shift, &pass.order);
    }
    let row = editor
        .selection
        .and_then(|selection| pass.place.get(&selection))
        .and_then(|place| lines[place.0].row());
    if let Some(row) = row
        && !pass.searching
    {
        let (id, folds, open) = (row.id, row.folds(), row.open);
        if pressed(egui::Key::ArrowRight) && folds {
            fold(editor, &[id], false);
        }
        if pressed(egui::Key::ArrowLeft) {
            if folds && open {
                fold(editor, &[id], true);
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
        editor.toggle_selected(id);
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
            let place = pass.place.clone();
            let index_of = |id: EntityId| place.get(&id).map(|place| place.0);
            // a row that is being renamed has to be in view to take the keyboard
            let renaming = pass.rename.as_ref().and_then(|rename| match rename.target {
                RenameTarget::Entity(id) => index_of(id),
                _ => None,
            });
            let shown = reveal
                .then(|| editor.selection.and_then(index_of))
                .flatten();
            let reveal = renaming.or(shown);
            let origin =
                tree::rows(
                    ui,
                    viewport,
                    lines.len(),
                    reveal,
                    |ui, index, rect| match &lines[index] {
                        Line::Entity(row) => entry(ui, editor, pass, row, rect),
                        Line::Collider {
                            owner,
                            index: component,
                            number,
                            depth,
                        } => {
                            let name = format!("Collider {}", number + 1);
                            let grabbed = editor.selection == Some(*owner)
                                && editor.sub_selection == Some(*component);
                            let look = tree::Look {
                                depth: *depth,
                                icon: icon::BOUNDING_BOX,
                                name: &name,
                                selected: grabbed,
                                ..Default::default()
                            };
                            let salt = ("collider", owner.0, *component);
                            let row = tree::row(ui, rect, salt, &look, Sense::click()).row;
                            if row.clicked() || row.secondary_clicked() {
                                grab(editor, *owner, *component);
                            }
                            row.context_menu(|ui| collider_menu(ui, editor, *owner, *component));
                        }
                    },
                );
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
    let selected = pass.chosen.contains(&row.id);
    let look = tree::Look {
        depth: row.depth,
        icon: row.icon,
        name: &row.name,
        hits: &row.hits,
        note: &row.path,
        selected,
        dim: pass.unseen.contains(&row.id),
        open: (row.folds() && !pass.searching).then_some(row.open),
        ..Default::default()
    };
    let hit = tree::row(ui, rect, row.id.0, &look, Sense::click_and_drag());
    let response = hit.row;
    switches(ui, editor, pass, row, rect, response.hovered());
    if row.clickable {
        ui.painter().text(
            rect.right_center() - egui::vec2(6.0 + 2.0 * SWITCH, 0.0),
            egui::Align2::RIGHT_CENTER,
            icon::CURSOR_CLICK,
            theme::icon_font(12.0),
            theme::TEXT_WEAK,
        );
    }
    if hit.fold {
        // with alt everything below folds along
        let below: Vec<EntityId> = if ui.input(|input| input.modifiers.alt) {
            editor.subtrees(&[row.id]).into_iter().collect()
        } else {
            vec![row.id]
        };
        fold(editor, &below, row.open);
    }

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

/// Width of the eye and of the lock at the end of a row.
const SWITCH: f32 = 18.0;

/// The eye and the lock of a row: whether the viewport shows the entity and
/// whether it picks it. With several rows selected one click switches all.
fn switches(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    pass: &Pass,
    row: &Row,
    rect: Rect,
    hovered: bool,
) {
    let hidden = editor.outline.hidden.contains(&row.id);
    let locked = editor.outline.locked.contains(&row.id);
    let place = |nth: f32| {
        let centre = rect.right_center() - vec2(SWITCH * (nth + 0.5), 0.0);
        Rect::from_center_size(centre, vec2(SWITCH, rect.height()))
    };
    let (eye, lock) = (place(0.0), place(1.0));
    let over = hovered || ui.rect_contains_pointer(eye.union(lock));
    // what is hidden or locked through one above shows it quietly
    let above_hidden = !hidden && pass.unseen.contains(&row.id);
    let above_locked = !locked && !above_hidden && pass.untouchable.contains(&row.id) && !hidden;
    let targets = |editor: &Editor| match pass.chosen.contains(&row.id) {
        true => editor.chosen(),
        false => vec![row.id],
    };
    let switch = |at: Rect, glyph: &str, set: bool, above: bool, salt: &str, tip: &str| {
        if !(set || above || over) {
            return false;
        }
        let response = ui
            .interact(at, ui.id().with((salt, row.id.0)), Sense::click())
            .on_hover_text(tip);
        let color = match (set, response.hovered()) {
            (_, true) => theme::TEXT_STRONG,
            (true, _) => theme::TEXT,
            _ => theme::TEXT_WEAK.gamma_multiply(if above { 1.0 } else { 0.6 }),
        };
        ui.painter().text(
            at.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::icon_font(12.0),
            color,
        );
        response.clicked()
    };
    let glyph = if hidden || above_hidden {
        icon::EYE_SLASH
    } else {
        icon::EYE
    };
    if switch(
        eye,
        glyph,
        hidden,
        above_hidden,
        "eye",
        "Show in the viewport",
    ) {
        let ids = targets(editor);
        editor.set_hidden(&ids, !hidden);
    }
    if switch(
        lock,
        icon::LOCK,
        locked,
        above_locked,
        "lock",
        "Keep the viewport from picking it",
    ) {
        let ids = targets(editor);
        editor.set_locked(&ids, !locked);
    }
}

/// Selects a collider of an entity.
fn grab(editor: &mut Editor, owner: EntityId, component: usize) {
    if editor.selection != Some(owner) {
        editor.select(Some(owner));
    }
    editor.sub_selection = Some(component);
}

fn collider_menu(ui: &mut egui::Ui, editor: &mut Editor, owner: EntityId, component: usize) {
    if theme::menu_item(ui, icon::CROSSHAIR, "Focus") {
        grab(editor, owner, component);
        editor.focus_requested = true;
    }
    let Some(mut entity) = editor.entity(owner).cloned() else {
        return;
    };
    if component >= entity.components.len() {
        return;
    }
    if theme::menu_item(ui, icon::COPY, "Duplicate") {
        let copy = entity.components[component].clone();
        entity.components.insert(component + 1, copy);
        editor.set_entity(entity, false);
        grab(editor, owner, component + 1);
    } else if theme::menu_item(ui, icon::TRASH, "Delete") {
        entity.components.remove(component);
        editor.set_entity(entity, false);
        editor.sub_selection = None;
    }
}

/// Folds or unfolds entities.
fn fold(editor: &mut Editor, ids: &[EntityId], close: bool) {
    let parents: HashSet<EntityId> = {
        let entities = editor.map().def.entities.iter();
        entities.filter_map(|entity| entity.parent).collect()
    };
    if close && editor.selection.is_some_and(|id| ids.contains(&id)) {
        // its row goes away
        editor.sub_selection = None;
    }
    let outline = &mut editor.outline;
    for id in ids {
        if close {
            outline.parts.remove(id);
            if parents.contains(id) {
                outline.closed.insert(*id);
            }
        } else {
            outline.closed.remove(id);
            outline.parts.insert(*id);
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
fn status(editor: &Editor, pass: &Pass) -> String {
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
    text
}

/// Icon telling what an entity mainly is.
fn entity_icon(entity: &EntityDef) -> &'static str {
    let has = |test: fn(&ComponentDef) -> bool| entity.components.iter().any(test);
    if has(|c| matches!(c, ComponentDef::PrefabInstance { .. })) {
        icon::PACKAGE
    } else if has(|c| matches!(c, ComponentDef::Light { .. })) {
        icon::LIGHTBULB
    } else if has(|c| matches!(c, ComponentDef::CharacterController { .. })) {
        icon::PERSON_SIMPLE_WALK
    } else if has(|c| matches!(c, ComponentDef::Camera { .. })) {
        icon::VIDEO_CAMERA
    } else if has(|c| matches!(c, ComponentDef::TilemapLayer { .. })) {
        icon::GRID_FOUR
    } else if has(|c| matches!(c, ComponentDef::SpriteAnimator { .. })) {
        icon::FILM_STRIP
    } else if has(|c| matches!(c, ComponentDef::Sprite { .. })) {
        icon::IMAGE
    } else if has(|c| matches!(c, ComponentDef::Mesh { .. } | ComponentDef::Model { .. })) {
        icon::CUBE
    } else if has(|c| {
        matches!(
            c,
            ComponentDef::AudioSource { .. } | ComponentDef::ReverbZone { .. }
        )
    }) {
        icon::SPEAKER_HIGH
    } else if has(|c| matches!(c, ComponentDef::ParticleEmitter { .. })) {
        icon::SPARKLE
    } else if has(|c| matches!(c, ComponentDef::Path { .. })) {
        icon::PATH
    } else if has(|c| matches!(c, ComponentDef::Water { .. })) {
        icon::WAVES
    } else if has(|c| matches!(c, ComponentDef::Decal { .. })) {
        icon::STAMP
    } else if has(|c| matches!(c, ComponentDef::ReflectionProbe { .. })) {
        icon::CUBE_TRANSPARENT
    } else if has(|c| matches!(c, ComponentDef::LightVolume { .. })) {
        icon::DOTS_NINE
    } else if has(|c| matches!(c, ComponentDef::FogVolume { .. })) {
        icon::CLOUD_FOG
    } else if has(|c| matches!(c, ComponentDef::PathFollower { .. })) {
        icon::ARROW_BEND_UP_RIGHT
    } else if has(|c| {
        matches!(
            c,
            ComponentDef::NavModifier { .. } | ComponentDef::NavObstacle { .. }
        )
    }) {
        icon::POLYGON
    } else if has(|c| matches!(c, ComponentDef::Marker { .. })) {
        icon::MAP_PIN
    } else if has(|c| {
        matches!(
            c,
            ComponentDef::Trigger { .. } | ComponentDef::Collider { .. }
        )
    }) {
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
            clickable: false,
            children,
            colliders: false,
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
