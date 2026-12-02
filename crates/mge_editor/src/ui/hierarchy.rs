//! Entity tree of the active map or prefab.

use std::collections::{BTreeMap, HashSet};

use bevy_egui::egui;
use mge_format::{AssetRef, ComponentDef, EntityDef, EntityId};

use crate::{
    state::{Editor, Rename, RenameTarget},
    theme::{self, icon},
};

enum Action {
    Select(EntityId),
    Focus(EntityId),
    Copy(EntityId),
    Paste,
    Duplicate(EntityId),
    Delete(EntityId),
    MakePrefab(EntityId),
    EditPrefab(AssetRef),
    Rename(EntityId),
    /// Component index of a collider the gizmo takes.
    Grab(usize),
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut action = None;
    let mut rows = Vec::new();
    let mut rename = editor.rename.take();
    let mut renamed = None;
    // registered first, so the rows stay on top of it
    let background = ui.interact(
        ui.available_rect_before_wrap(),
        ui.id().with("background"),
        egui::Sense::click(),
    );
    {
        let entities = &editor.map().def.entities;
        let known: HashSet<EntityId> = entities.iter().map(|entity| entity.id).collect();
        let mut children: BTreeMap<Option<EntityId>, Vec<&EntityDef>> = BTreeMap::new();
        for entity in entities {
            // entities with a missing parent are shown at the top level
            let parent = entity.parent.filter(|parent| known.contains(parent));
            children.entry(parent).or_default().push(entity);
        }
        let tree = Tree {
            children,
            selection: editor.selection,
            grabbed: editor.sub_selection,
        };
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut out = Out {
                action: &mut action,
                rows: &mut rows,
                rename: &mut rename,
                renamed: &mut renamed,
            };
            tree.show(ui, None, 0, &mut out);
            if entities.is_empty() {
                ui.add_space(8.0);
                ui.weak("Nothing here yet. Use Add in the toolbar.");
            }
        });
    }

    editor.rename = rename;
    if let Some(keep) = renamed {
        editor.finish_rename(keep);
    }
    let f2 = editor.keyboard_free && ui.input(|input| input.key_pressed(egui::Key::F2));
    if let Some(id) = editor.selection.filter(|_| f2) {
        action = Some(Action::Rename(id));
    }

    // the menus need the editor mutably, so they are drawn after the tree
    for (id, response) in rows {
        response.context_menu(|ui| row_menu(ui, editor, id, &mut action));
    }
    background.context_menu(|ui| {
        if theme::menu_item_enabled(ui, !editor.clipboard.is_empty(), icon::CLIPBOARD, "Paste") {
            action = Some(Action::Paste);
        }
        ui.menu_button("Add", |ui| super::add_menu(ui, editor, None));
    });
    if background.clicked() {
        editor.select(None);
    }

    match action {
        Some(Action::Select(id)) => {
            editor.select(Some(id));
            editor.sub_selection = None;
        }
        Some(Action::Grab(component)) => editor.sub_selection = Some(component),
        Some(Action::Focus(id)) => {
            editor.select(Some(id));
            editor.focus_requested = true;
        }
        Some(Action::Copy(id)) => editor.copy(id),
        Some(Action::Paste) => editor.paste(),
        Some(Action::Duplicate(id)) => editor.duplicate(id),
        Some(Action::Delete(id)) => editor.delete(id),
        Some(Action::MakePrefab(id)) => editor.make_prefab(id),
        Some(Action::Rename(id)) => {
            editor.select(Some(id));
            editor.start_rename(RenameTarget::Entity(id));
        }
        Some(Action::EditPrefab(prefab)) => {
            let index = editor.project.prefabs.iter().position(|p| p.path == prefab);
            match index {
                Some(index) => editor.open_prefab(index),
                None => editor.status = format!("{} is not part of the project", prefab.as_str()),
            }
        }
        None => {}
    }
}

fn row_menu(ui: &mut egui::Ui, editor: &mut Editor, id: EntityId, action: &mut Option<Action>) {
    let Some(entity) = editor.entity(id) else {
        return;
    };
    let name = entity.name.clone();
    let instance = entity
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::PrefabInstance(instance) => Some(instance.prefab.clone()),
            _ => None,
        });
    let can_paste = !editor.clipboard.is_empty();

    if theme::menu_item(ui, icon::CROSSHAIR, "Focus") {
        *action = Some(Action::Focus(id));
    }
    if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
        *action = Some(Action::Rename(id));
    }
    ui.separator();
    if theme::menu_item(ui, icon::COPY, "Copy") {
        *action = Some(Action::Copy(id));
    }
    if theme::menu_item_enabled(ui, can_paste, icon::CLIPBOARD, "Paste") {
        *action = Some(Action::Paste);
    }
    if theme::menu_item(ui, icon::COPY, "Duplicate") {
        *action = Some(Action::Duplicate(id));
    }
    theme::copy_item(ui, "Copy Name", &name);
    ui.separator();
    match instance {
        Some(prefab) => {
            if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Edit Prefab") {
                *action = Some(Action::EditPrefab(prefab));
            }
        }
        None => {
            // children of a prefab instance come from the prefab
            ui.menu_button("Add Child", |ui| super::add_menu(ui, editor, Some(id)));
            if theme::menu_item(ui, icon::PACKAGE, "Make Prefab") {
                *action = Some(Action::MakePrefab(id));
            }
        }
    }
    ui.separator();
    if theme::menu_item(ui, icon::TRASH, "Delete") {
        *action = Some(Action::Delete(id));
    }
}

/// What drawing the tree hands back.
struct Out<'a> {
    action: &'a mut Option<Action>,
    rows: &'a mut Vec<(EntityId, egui::Response)>,
    rename: &'a mut Option<Rename>,
    renamed: &'a mut Option<bool>,
}

struct Tree<'a> {
    children: BTreeMap<Option<EntityId>, Vec<&'a EntityDef>>,
    selection: Option<EntityId>,
    grabbed: Option<usize>,
}

impl Tree<'_> {
    fn show(&self, ui: &mut egui::Ui, parent: Option<EntityId>, depth: usize, out: &mut Out) {
        let Some(entities) = self.children.get(&parent) else {
            return;
        };
        for entity in entities {
            let here = |target: &RenameTarget| *target == RenameTarget::Entity(entity.id);
            if !super::rename_field(ui, out.rename, here, depth, out.renamed) {
                let selected = self.selection == Some(entity.id);
                let response =
                    theme::list_row(ui, selected, depth, entity_icon(entity), &entity.name);
                if response.double_clicked() {
                    *out.action = Some(Action::Rename(entity.id));
                } else if response.clicked() {
                    *out.action = Some(Action::Select(entity.id));
                }
                out.rows.push((entity.id, response));
                if selected {
                    self.colliders(ui, entity, depth + 1, out);
                }
            }
            self.show(ui, Some(entity.id), depth + 1, out);
        }
    }
}

impl Tree<'_> {
    /// Colliders of the selected entity, each can be moved on its own.
    fn colliders(&self, ui: &mut egui::Ui, entity: &EntityDef, depth: usize, out: &mut Out) {
        let colliders = entity
            .components
            .iter()
            .enumerate()
            .filter(|(_, component)| matches!(component, ComponentDef::Collider { .. }));
        for (number, (index, _)) in colliders.enumerate() {
            let name = format!("Collider {}", number + 1);
            let grabbed = self.grabbed == Some(index);
            ui.push_id(("collider", entity.id.0, index), |ui| {
                if theme::list_row(ui, grabbed, depth, icon::BOUNDING_BOX, &name).clicked() {
                    *out.action = Some(Action::Grab(index));
                }
            });
        }
    }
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
