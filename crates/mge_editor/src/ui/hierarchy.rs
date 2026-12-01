//! Entity tree of the active map or prefab.

use std::collections::BTreeMap;

use bevy_egui::egui;
use mge_format::{AssetRef, ComponentDef, EntityDef, EntityId};

use crate::{
    state::Editor,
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
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut action = None;
    let mut rows = Vec::new();
    // registered first, so the rows stay on top of it
    let background = ui.interact(
        ui.available_rect_before_wrap(),
        ui.id().with("background"),
        egui::Sense::click(),
    );
    {
        let entities = &editor.map().def.entities;
        let mut children: BTreeMap<Option<EntityId>, Vec<&EntityDef>> = BTreeMap::new();
        for entity in entities {
            // entities with a missing parent are shown at the top level
            let parent = entity
                .parent
                .filter(|parent| entities.iter().any(|other| other.id == *parent));
            children.entry(parent).or_default().push(entity);
        }
        let tree = Tree {
            children,
            selection: editor.selection,
        };
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            tree.show(ui, None, 0, &mut action, &mut rows);
            if entities.is_empty() {
                ui.add_space(8.0);
                ui.weak("Nothing here yet. Use Add in the toolbar.");
            }
        });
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
        Some(Action::Select(id)) => editor.select(Some(id)),
        Some(Action::Focus(id)) => {
            editor.select(Some(id));
            editor.focus_requested = true;
        }
        Some(Action::Copy(id)) => editor.copy(id),
        Some(Action::Paste) => editor.paste(),
        Some(Action::Duplicate(id)) => editor.duplicate(id),
        Some(Action::Delete(id)) => editor.delete(id),
        Some(Action::MakePrefab(id)) => editor.make_prefab(id),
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
    let instance = entity.components.iter().find_map(|component| match component {
        ComponentDef::PrefabInstance(instance) => Some(instance.prefab.clone()),
        _ => None,
    });
    let can_paste = !editor.clipboard.is_empty();

    if theme::menu_item(ui, icon::CROSSHAIR, "Focus") {
        *action = Some(Action::Focus(id));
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

struct Tree<'a> {
    children: BTreeMap<Option<EntityId>, Vec<&'a EntityDef>>,
    selection: Option<EntityId>,
}

impl Tree<'_> {
    fn show(
        &self,
        ui: &mut egui::Ui,
        parent: Option<EntityId>,
        depth: usize,
        action: &mut Option<Action>,
        rows: &mut Vec<(EntityId, egui::Response)>,
    ) {
        let Some(entities) = self.children.get(&parent) else {
            return;
        };
        for entity in entities {
            let selected = self.selection == Some(entity.id);
            let response = theme::list_row(ui, selected, depth, entity_icon(entity), &entity.name);
            if response.clicked() {
                *action = Some(Action::Select(entity.id));
            }
            rows.push((entity.id, response));
            self.show(ui, Some(entity.id), depth + 1, action, rows);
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
