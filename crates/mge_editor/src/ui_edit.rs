//! What the interface workspace shows and has selected.

use mge_runtime::input::Device;
use std::collections::{BTreeMap, HashSet};

use bevy::math::{Rect, UVec2, Vec2};
use mge_format::num::Big;
use mge_format::{
    AssetRef, PropertyValue, Rgba, UiBinding, UiCorner, UiDef, UiDirection, UiFill, UiLookDef,
    UiNodeDef, UiStyleDef, UiUsage, UiWidgetDef, ValueFormat,
};

use crate::project::UiDoc;

/// How large the canvas shows the interface.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Zoom {
    /// As large as the panel allows.
    #[default]
    Fit,
    /// One means a pixel of the interface is a pixel of the screen.
    Factor(f32),
}

/// The state the canvas shows the selected node in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Forced {
    #[default]
    Normal,
    Hovered,
    Pressed,
    Disabled,
    /// As a gamepad points at it.
    Focused,
}

#[derive(Debug)]
pub struct UiEdit {
    /// Name of the open interface.
    pub doc: Option<String>,
    pub node: Option<u32>,
    pub style: Option<String>,
    /// Size the interface is shown at, the size of the panel for None.
    pub resolution: Option<UVec2>,
    pub zoom: Zoom,
    pub show_bounds: bool,
    pub forced: Forced,
    /// The device whose bindings the texts show.
    pub device: Device,
    /// Style that is renamed, its text and whether the field just opened.
    pub renaming_style: Option<(String, String, bool)>,
    /// Nodes of the tree that are closed.
    pub collapsed: HashSet<u32>,
    /// Filters the tree.
    pub search: String,
    pub focus_search: bool,
    /// Node that is renamed, its text and whether the field just opened.
    pub renaming: Option<(u32, String, bool)>,
    /// Copied nodes, the first is their top.
    pub clipboard: Vec<UiNodeDef>,
    /// Node the tree scrolls to.
    pub reveal: Option<u32>,
}

impl Default for UiEdit {
    fn default() -> Self {
        Self {
            doc: None,
            node: None,
            style: None,
            resolution: Some(UVec2::new(1920, 1080)),
            zoom: Zoom::Fit,
            show_bounds: true,
            forced: Forced::Normal,
            device: Device::KeyboardMouse,
            renaming_style: None,
            collapsed: HashSet::new(),
            search: String::new(),
            focus_search: false,
            renaming: None,
            clipboard: Vec::new(),
            reveal: None,
        }
    }
}

impl UiEdit {
    /// Forgets the open interface, the view settings stay.
    pub fn close(&mut self) {
        self.doc = None;
        self.node = None;
        self.style = None;
        self.collapsed.clear();
        self.search.clear();
        self.renaming = None;
        self.renaming_style = None;
        self.forced = Forced::Normal;
        self.reveal = None;
    }

    pub fn select_node(&mut self, node: Option<u32>) {
        self.node = node;
        self.style = None;
    }

    pub fn select_style(&mut self, style: Option<String>) {
        self.style = style;
    }
}

/// The kinds of widget in the order menus list them.
pub const KINDS: [&str; 12] = [
    "Panel", "Text", "Image", "Button", "Bar", "List", "Slider", "Toggle", "Instance", "Slot",
    "Input", "Tabs",
];

pub const ONE_CHILD: &str = "a list repeats exactly one child";
const NO_CHILDREN: &str = "only panels, buttons, lists and tabs hold nodes";

/// Position of a widget in [`KINDS`].
pub fn kind_of(widget: &UiWidgetDef) -> usize {
    match widget {
        UiWidgetDef::Panel => 0,
        UiWidgetDef::Text { .. } => 1,
        UiWidgetDef::Image { .. } => 2,
        UiWidgetDef::Button { .. } => 3,
        UiWidgetDef::Bar { .. } => 4,
        UiWidgetDef::List { .. } => 5,
        UiWidgetDef::Slider { .. } => 6,
        UiWidgetDef::Toggle { .. } => 7,
        UiWidgetDef::Instance { .. } => 8,
        UiWidgetDef::Slot => 9,
        UiWidgetDef::Input { .. } => 10,
        UiWidgetDef::Tabs { .. } => 11,
    }
}

/// A fresh widget of a kind of [`KINDS`].
pub fn widget_of(kind: usize) -> UiWidgetDef {
    match kind {
        1 => UiWidgetDef::Text {
            text: "Text".into(),
        },
        2 => UiWidgetDef::Image {
            image: AssetRef::new(""),
            tint: Rgba::WHITE,
            keep_aspect: true,
            action: String::new(),
            sheet: None,
            frame: String::new(),
            value: String::new(),
        },
        3 => UiWidgetDef::Button {
            action: String::new(),
            argument: String::new(),
            repeat: 0.0,
            shortcut: String::new(),
        },
        4 => UiWidgetDef::Bar {
            value: String::new(),
            fill: UiFill::Color(Rgba::WHITE),
            direction: UiDirection::Row,
        },
        5 => UiWidgetDef::List {
            items: String::new(),
        },
        6 => UiWidgetDef::Slider {
            value: String::new(),
            min: 0.0,
            max: 1.0,
            step: 0.0,
            action: String::new(),
        },
        7 => UiWidgetDef::Toggle {
            value: String::new(),
            action: String::new(),
        },
        8 => UiWidgetDef::Instance {
            ui: AssetRef::new(""),
        },
        9 => UiWidgetDef::Slot,
        10 => UiWidgetDef::Input {
            value: String::new(),
            placeholder: String::new(),
            max: 0,
            action: String::new(),
            submit: String::new(),
        },
        11 => UiWidgetDef::Tabs {
            value: String::new(),
            action: String::new(),
        },
        _ => UiWidgetDef::Panel,
    }
}

pub fn holds_children(widget: &UiWidgetDef) -> bool {
    matches!(
        widget,
        UiWidgetDef::Panel
            | UiWidgetDef::Button { .. }
            | UiWidgetDef::List { .. }
            | UiWidgetDef::Tabs { .. }
    )
}

/// Whether `count` more nodes fit below `parent`, `without` is not counted.
fn room(
    doc: &UiDoc,
    parent: Option<u32>,
    without: Option<u32>,
    count: usize,
) -> Result<(), &'static str> {
    let Some(node) = parent.and_then(|id| doc.def.node(id)) else {
        return Ok(());
    };
    if !holds_children(&node.widget) {
        return Err(NO_CHILDREN);
    }
    if matches!(node.widget, UiWidgetDef::List { .. }) {
        let there = (doc.def.children(parent)).filter(|child| Some(child.id) != without);
        if there.count() + count > 1 {
            return Err(ONE_CHILD);
        }
    }
    Ok(())
}

/// Where something new goes for a selection: into it when it holds nodes,
/// after it otherwise. Parent and child number.
fn place(doc: &UiDoc, selected: Option<u32>) -> (Option<u32>, usize) {
    let Some(node) = selected.and_then(|id| doc.def.node(id)) else {
        return (None, doc.def.children(None).count());
    };
    if holds_children(&node.widget) {
        return (Some(node.id), doc.def.children(Some(node.id)).count());
    }
    let at = doc
        .def
        .children(node.parent)
        .position(|child| child.id == node.id);
    (node.parent, at.map_or(0, |at| at + 1))
}

/// Adds a node for a selection and gives its id.
pub fn add_node(
    doc: &mut UiDoc,
    selected: Option<u32>,
    widget: UiWidgetDef,
) -> Result<u32, &'static str> {
    let (parent, at) = place(doc, selected);
    room(doc, parent, None, 1)?;
    doc.checkpoint(false);
    let id = doc.def.free_id();
    doc.def.nodes.push(UiNodeDef {
        id,
        parent,
        name: KINDS[kind_of(&widget)].to_lowercase(),
        widget,
        ..Default::default()
    });
    doc.def.reparent(id, parent, at);
    doc.touch();
    Ok(id)
}

/// Moves a node below `parent`, before the child `before` or to the end.
pub fn move_node(
    doc: &mut UiDoc,
    id: u32,
    parent: Option<u32>,
    before: Option<u32>,
) -> Result<(), &'static str> {
    if before == Some(id) {
        return Ok(());
    }
    if parent.is_some_and(|parent| doc.def.subtree(id).contains(&parent)) {
        return Err("a node cannot go below itself");
    }
    room(doc, parent, Some(id), 1)?;
    let others: Vec<u32> = (doc.def.children(parent))
        .filter(|child| child.id != id)
        .map(|child| child.id)
        .collect();
    let at = before.and_then(|before| others.iter().position(|other| *other == before));
    // a step is only taken for a move that happens
    let mut moved = doc.def.clone();
    moved.reparent(id, parent, at.unwrap_or(others.len()));
    if moved == doc.def {
        return Ok(());
    }
    doc.checkpoint(false);
    doc.def = moved;
    doc.touch();
    Ok(())
}

pub fn delete_node(doc: &mut UiDoc, id: u32) {
    if doc.def.node(id).is_some() {
        doc.checkpoint(false);
        doc.def.remove(id);
        doc.touch();
    }
}

pub fn duplicate_node(doc: &mut UiDoc, id: u32) -> Result<u32, &'static str> {
    let parent = doc.def.node(id).ok_or("the node is gone")?.parent;
    room(doc, parent, None, 1)?;
    doc.checkpoint(false);
    let copy = doc.def.duplicate(id).ok_or("the node is gone")?;
    doc.touch();
    Ok(copy)
}

/// Puts a panel where the node is and the node into it.
pub fn wrap_node(doc: &mut UiDoc, id: u32) -> Option<u32> {
    let at = doc.def.nodes.iter().position(|node| node.id == id)?;
    doc.checkpoint(false);
    let panel = doc.def.free_id();
    let parent = doc.def.nodes[at].parent.replace(panel);
    doc.def.nodes.insert(
        at,
        UiNodeDef {
            id: panel,
            parent,
            name: "panel".into(),
            ..Default::default()
        },
    );
    doc.touch();
    Some(panel)
}

/// A node with everything below it, the node first.
pub fn copy_node(doc: &UiDoc, id: u32) -> Vec<UiNodeDef> {
    let ids = doc.def.subtree(id);
    let mut nodes: Vec<UiNodeDef> = (doc.def.nodes.iter())
        .filter(|node| ids.contains(&node.id))
        .cloned()
        .collect();
    nodes.sort_by_key(|node| node.id != id);
    nodes
}

/// Adds copied nodes for a selection and gives the id of their top.
pub fn paste_nodes(
    doc: &mut UiDoc,
    selected: Option<u32>,
    nodes: &[UiNodeDef],
) -> Result<u32, &'static str> {
    if nodes.is_empty() {
        return Err("nothing was copied");
    }
    let (parent, at) = place(doc, selected);
    room(doc, parent, None, 1)?;
    doc.checkpoint(false);
    // what hangs on nothing of the copy becomes a child of the parent
    let mut nodes = nodes.to_vec();
    nodes[0].parent = None;
    let new = doc.def.graft(nodes, parent)[0];
    doc.def.reparent(new, parent, at);
    doc.touch();
    Ok(new)
}

/// How many nodes and styles build on a style.
pub fn style_users(def: &UiDef, name: &str) -> usize {
    let nodes = def.nodes.iter().filter(|node| node.look.style == name);
    let styles = def.styles.iter().filter(|style| style.look.style == name);
    nodes.count() + styles.count()
}

fn looks(def: &mut UiDef) -> impl Iterator<Item = &mut UiLookDef> {
    let nodes = def.nodes.iter_mut().map(|node| &mut node.look);
    nodes.chain(def.styles.iter_mut().map(|style| &mut style.look))
}

/// Adds an empty style and returns its name.
pub fn add_style(doc: &mut UiDoc) -> String {
    let taken = |name: &str| doc.def.styles.iter().any(|style| style.name == name);
    let name = (1..)
        .map(|count| match count {
            1 => "style".to_owned(),
            count => format!("style {count}"),
        })
        .find(|name| !taken(name))
        .unwrap_or_default();
    doc.checkpoint(false);
    doc.def.styles.push(UiStyleDef {
        name: name.clone(),
        look: UiLookDef::default(),
    });
    doc.touch();
    name
}

/// Renames a style and everything that uses it. Refuses names that are
/// empty or taken.
pub fn rename_style(doc: &mut UiDoc, old: &str, new: &str) -> bool {
    let new = new.trim();
    let taken = doc.def.styles.iter().any(|style| style.name == new);
    if new.is_empty() || taken || !doc.def.styles.iter().any(|style| style.name == old) {
        return false;
    }
    doc.checkpoint(false);
    for style in &mut doc.def.styles {
        if style.name == old {
            style.name = new.to_owned();
        }
    }
    for look in looks(&mut doc.def) {
        if look.style == old {
            look.style = new.to_owned();
        }
    }
    doc.touch();
    true
}

/// Removes a style, what used it goes on without one.
pub fn delete_style(doc: &mut UiDoc, name: &str) {
    if doc.def.styles.iter().all(|style| style.name != name) {
        return;
    }
    doc.checkpoint(false);
    doc.def.styles.retain(|style| style.name != name);
    for look in looks(&mut doc.def) {
        if look.style == name {
            look.style.clear();
        }
    }
    doc.touch();
}

/// The sample a value starts with, by how the interface reads it.
pub fn sample(name: &str, usage: &UiUsage) -> PropertyValue {
    match usage {
        UiUsage::Flag => PropertyValue::Bool(true),
        UiUsage::Number => PropertyValue::Float(0.5),
        UiUsage::Text(ValueFormat::Plain) => PropertyValue::String(name.to_owned()),
        UiUsage::Text(ValueFormat::Short | ValueFormat::Scientific) => {
            PropertyValue::Big(Big::from_f64(1234.0))
        }
        UiUsage::Text(ValueFormat::Percent) => PropertyValue::Float(0.5),
        UiUsage::Text(_) | UiUsage::Any => PropertyValue::Float(1.0),
        UiUsage::Color => PropertyValue::Color(Rgba::WHITE),
        // none, so the image of the node stays
        UiUsage::Image => PropertyValue::Asset(AssetRef::new("")),
        UiUsage::List { fields } => {
            PropertyValue::List((0..3).map(|index| sample_item(index, fields)).collect())
        }
    }
}

/// An item of a sample list with everything its nodes read.
pub fn sample_item(index: usize, fields: &[UiBinding]) -> PropertyValue {
    let mut values = BTreeMap::new();
    values.insert(
        "id".to_owned(),
        PropertyValue::String(format!("item_{index}")),
    );
    for field in fields {
        if field.name != "id" {
            values.insert(field.name.clone(), sample(&field.name, &field.usage));
        }
    }
    PropertyValue::Struct(values)
}

/// The sample of a binding: the stored one, with what it lacks filled in.
pub fn preview_value(def: &UiDef, binding: &UiBinding) -> PropertyValue {
    let stored = def.preview.values.get(&binding.name);
    match (&binding.usage, stored) {
        (UiUsage::List { fields }, Some(PropertyValue::List(items))) => {
            let item = |(index, item): (usize, &PropertyValue)| {
                let PropertyValue::Struct(mut full) = sample_item(index, fields) else {
                    return item.clone();
                };
                if let PropertyValue::Struct(own) = item {
                    full.extend(
                        own.iter()
                            .map(|(name, value)| (name.clone(), value.clone())),
                    );
                }
                PropertyValue::Struct(full)
            };
            PropertyValue::List(items.iter().enumerate().map(item).collect())
        }
        (UiUsage::List { .. }, _) | (_, None) => sample(&binding.name, &binding.usage),
        (_, Some(stored)) => stored.clone(),
    }
}

/// Every value the interface reads with its sample, also what the
/// interfaces of its tooltips read.
pub fn preview_values_in(def: &UiDef, interfaces: &[UiDoc]) -> Vec<(UiBinding, PropertyValue)> {
    let other = |reference: &AssetRef| {
        let doc = (interfaces.iter()).find(|doc| doc.path.as_str() == reference.as_str())?;
        Some(doc.def.bindings())
    };
    let bindings = def.bindings_with(&other);
    let value = |binding: UiBinding| {
        let value = preview_value(def, &binding);
        (binding, value)
    };
    bindings.into_iter().map(value).collect()
}

/// The node a click at `point` selects: the smallest one there, of equal
/// ones the later. A click on the selection or on what holds it goes one up.
/// `rects` are in the order of the tree.
pub fn pick(def: &UiDef, rects: &[(u32, Rect)], point: Vec2, selected: Option<u32>) -> Option<u32> {
    let area = |rect: &Rect| rect.width() * rect.height();
    let mut found: Option<&(u32, Rect)> = None;
    for entry in rects.iter().filter(|(_, rect)| rect.contains(point)) {
        if found.is_none_or(|(_, best)| area(&entry.1) <= area(best)) {
            found = Some(entry);
        }
    }
    let deepest = found?.0;
    let Some(selected) = selected else {
        return Some(deepest);
    };
    let mut at = Some(deepest);
    // bounded, a broken document may hold a cycle
    for _ in 0..=def.nodes.len() {
        let Some(id) = at else {
            break;
        };
        let parent = def.node(id).and_then(|node| node.parent);
        if id == selected {
            return parent.or(Some(deepest));
        }
        at = parent;
    }
    Some(deepest)
}

/// The offset of a pinned node after the pointer moved it by `delta`
/// reference pixels. Offsets from the right and the bottom grow inwards.
pub fn dragged(corner: UiCorner, offset: Vec2, delta: Vec2, one_axis: bool, whole: bool) -> Vec2 {
    use UiCorner::*;
    let mut delta = delta;
    if one_axis {
        if delta.x.abs() >= delta.y.abs() {
            delta.y = 0.0;
        } else {
            delta.x = 0.0;
        }
    }
    let sign = Vec2::new(
        if matches!(corner, TopRight | Right | BottomRight) {
            -1.0
        } else {
            1.0
        },
        if matches!(corner, BottomLeft | Bottom | BottomRight) {
            -1.0
        } else {
            1.0
        },
    );
    let moved = offset + delta * sign;
    if whole { moved.round() } else { moved }
}

/// The size of a node after the handle on side `handle` (-1, 0 or 1 on each
/// axis) was pulled by `delta` reference pixels.
pub fn resized(size: Vec2, handle: Vec2, delta: Vec2, whole: bool) -> Vec2 {
    let size = (size + delta * handle).max(Vec2::ONE);
    if whole { size.round() } else { size }
}

#[cfg(test)]
mod tests {
    use mge_format::UiDef;

    use super::*;

    fn doc() -> UiDoc {
        let mut doc = UiDoc::new("hud".into(), "ui/hud.ui.ron".into(), UiDef::default());
        let root = add_node(&mut doc, None, UiWidgetDef::Panel).unwrap();
        add_node(&mut doc, Some(root), widget_of(1)).unwrap();
        add_node(&mut doc, Some(root), widget_of(5)).unwrap();
        doc
    }

    fn below(doc: &UiDoc, parent: Option<u32>) -> Vec<u32> {
        doc.def.children(parent).map(|node| node.id).collect()
    }

    #[test]
    fn a_new_node_goes_into_a_panel_and_after_a_text() {
        let mut doc = doc();
        assert_eq!(below(&doc, Some(1)), [2, 3]);
        let after = add_node(&mut doc, Some(2), widget_of(3)).unwrap();
        assert_eq!(below(&doc, Some(1)), [2, after, 3]);
        doc.undo();
        assert_eq!(below(&doc, Some(1)), [2, 3]);
    }

    #[test]
    fn a_list_takes_one_child_only() {
        let mut doc = doc();
        add_node(&mut doc, Some(3), UiWidgetDef::Panel).unwrap();
        assert_eq!(
            add_node(&mut doc, Some(3), UiWidgetDef::Panel),
            Err(ONE_CHILD)
        );
        assert_eq!(move_node(&mut doc, 2, Some(3), None), Err(ONE_CHILD));
        // its own child may be dropped on it again
        assert_eq!(move_node(&mut doc, 4, Some(3), None), Ok(()));
        assert_eq!(duplicate_node(&mut doc, 4), Err(ONE_CHILD));
    }

    #[test]
    fn moving_reorders_and_refuses_what_cannot_be() {
        let mut doc = doc();
        move_node(&mut doc, 3, Some(1), Some(2)).unwrap();
        assert_eq!(below(&doc, Some(1)), [3, 2]);
        assert!(move_node(&mut doc, 1, Some(3), None).is_err());
        assert_eq!(move_node(&mut doc, 3, Some(2), None), Err(NO_CHILDREN));
        move_node(&mut doc, 2, None, Some(1)).unwrap();
        assert_eq!(below(&doc, None), [2, 1]);
    }

    #[test]
    fn wrapping_keeps_the_place_and_pasting_gives_new_ids() {
        let mut doc = doc();
        let panel = wrap_node(&mut doc, 2).unwrap();
        assert_eq!(below(&doc, Some(1)), [panel, 3]);
        assert_eq!(below(&doc, Some(panel)), [2]);
        let copied = copy_node(&doc, panel);
        assert_eq!(copied.len(), 2);
        let pasted = paste_nodes(&mut doc, Some(1), &copied).unwrap();
        assert_eq!(below(&doc, Some(1)), [panel, 3, pasted]);
        assert_eq!(doc.def.children(Some(pasted)).count(), 1);
        delete_node(&mut doc, panel);
        assert_eq!(below(&doc, Some(1)), [3, pasted]);
        assert!(doc.def.node(2).is_none());
    }

    #[test]
    fn editing_a_node_can_be_undone() {
        let mut doc = doc();
        let before = doc.def.clone();
        let text = below(&doc, below(&doc, None).first().copied())[0];
        duplicate_node(&mut doc, text).unwrap();
        delete_node(&mut doc, text);
        let after = doc.def.clone();
        assert_ne!(before, after);
        doc.undo();
        doc.undo();
        assert_eq!(doc.def, before);
        doc.redo();
        doc.redo();
        assert_eq!(doc.def, after);
    }

    #[test]
    fn the_deepest_node_under_the_cursor_is_picked() {
        let doc = doc();
        let root = below(&doc, None)[0];
        let inner = below(&doc, Some(root));
        let rect = |x: f32, y: f32, w: f32, h: f32| Rect::new(x, y, x + w, y + h);
        let rects = vec![
            (root, rect(0.0, 0.0, 100.0, 100.0)),
            (inner[0], rect(10.0, 10.0, 50.0, 20.0)),
            (inner[1], rect(10.0, 40.0, 50.0, 20.0)),
        ];
        let at = Vec2::new(20.0, 20.0);
        assert_eq!(pick(&doc.def, &rects, at, None), Some(inner[0]));
        // a second click walks up, a third one comes back down
        assert_eq!(pick(&doc.def, &rects, at, Some(inner[0])), Some(root));
        assert_eq!(pick(&doc.def, &rects, at, Some(root)), Some(inner[0]));
        assert_eq!(
            pick(&doc.def, &rects, Vec2::new(80.0, 80.0), Some(inner[1])),
            Some(root)
        );
        assert_eq!(pick(&doc.def, &rects, Vec2::new(200.0, 0.0), None), None);
    }

    #[test]
    fn dragging_changes_the_anchor_offset() {
        let start = Vec2::new(10.0, 10.0);
        let delta = Vec2::new(4.4, -2.0);
        assert_eq!(
            dragged(UiCorner::TopLeft, start, delta, false, true),
            Vec2::new(14.0, 8.0)
        );
        // from the right and the bottom the offset grows inwards
        assert_eq!(
            dragged(UiCorner::BottomRight, start, delta, false, true),
            Vec2::new(6.0, 12.0)
        );
        assert_eq!(
            dragged(UiCorner::Center, start, delta, true, true),
            Vec2::new(14.0, 10.0)
        );
        assert_eq!(
            resized(Vec2::splat(50.0), Vec2::new(-1.0, 1.0), delta, true),
            Vec2::new(46.0, 48.0)
        );
        assert_eq!(
            resized(Vec2::splat(2.0), Vec2::X, Vec2::new(-9.0, 0.0), true),
            Vec2::new(1.0, 2.0)
        );
    }

    #[test]
    fn samples_follow_what_the_interface_reads() {
        let mut doc = doc();
        let root = below(&doc, None)[0];
        let inner = below(&doc, Some(root));
        doc.def
            .nodes
            .iter_mut()
            .find(|node| node.id == inner[0])
            .unwrap()
            .widget = UiWidgetDef::Text {
            text: "{money:short}".into(),
        };
        let values = preview_values_in(&doc.def, &[]);
        assert!(matches!(
            values.iter().find(|(binding, _)| binding.name == "money"),
            Some((_, PropertyValue::Big(_)))
        ));
        // a stored sample wins over the made up one
        doc.def
            .preview
            .values
            .insert("money".into(), PropertyValue::Float(3.0));
        let values = preview_values_in(&doc.def, &[]);
        assert!(matches!(
            values.iter().find(|(binding, _)| binding.name == "money"),
            Some((_, PropertyValue::Float(_)))
        ));
    }

    #[test]
    fn what_changes_nothing_takes_no_undo_step() {
        let mut doc = doc();
        // node 3 is already the last child of 1
        move_node(&mut doc, 3, Some(1), None).unwrap();
        delete_style(&mut doc, "missing");
        // the next undo takes back the last real step, the third node
        doc.undo();
        assert_eq!(below(&doc, Some(1)), [2]);
    }
}
