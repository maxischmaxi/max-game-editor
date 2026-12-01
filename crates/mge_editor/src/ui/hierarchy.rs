//! Entity tree of the active map or prefab.

use std::collections::BTreeMap;

use bevy_egui::egui;
use mge_format::{AssetRef, ComponentDef, EntityDef, EntityId};

use crate::{state::Editor, theme};

enum Action {
    Select(EntityId),
    Duplicate(EntityId),
    Delete(EntityId),
    MakePrefab(EntityId),
    EditPrefab(AssetRef),
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut action = None;
    let mut add_below = None;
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
            tree.show(ui, None, 0, &mut action, &mut add_below);
            if entities.is_empty() {
                ui.add_space(8.0);
                ui.weak("Nothing here yet. Use Add in the toolbar.");
            }
        });
    }

    // the add menu needs the editor mutably, so it is drawn after the tree
    if let Some((id, response)) = add_below {
        response.context_menu(|ui| {
            ui.menu_button("Add Child", |ui| super::add_menu(ui, editor, Some(id)));
        });
    }
    match action {
        Some(Action::Select(id)) => editor.select(Some(id)),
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
        add_below: &mut Option<(EntityId, egui::Response)>,
    ) {
        let Some(entities) = self.children.get(&parent) else {
            return;
        };
        for entity in entities {
            let instance = entity.components.iter().find_map(|component| match component {
                ComponentDef::PrefabInstance(instance) => Some(&instance.prefab),
                _ => None,
            });
            let is_instance = instance.is_some();
            let selected = self.selection == Some(entity.id);
            let response = theme::list_row(ui, selected, depth, entity_icon(entity), &entity.name);
            if response.clicked() {
                *action = Some(Action::Select(entity.id));
            }
            response.context_menu(|ui| {
                if ui.button("Duplicate").clicked() {
                    *action = Some(Action::Duplicate(entity.id));
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    *action = Some(Action::Delete(entity.id));
                    ui.close();
                }
                ui.separator();
                match instance {
                    Some(prefab) => {
                        if ui.button("Edit Prefab").clicked() {
                            *action = Some(Action::EditPrefab(prefab.clone()));
                            ui.close();
                        }
                    }
                    None => {
                        if ui.button("Make Prefab").clicked() {
                            *action = Some(Action::MakePrefab(entity.id));
                            ui.close();
                        }
                    }
                }
            });
            // children of a prefab instance come from the prefab
            if !is_instance && self.selection == Some(entity.id) {
                *add_below = Some((entity.id, response));
            }
            self.show(ui, Some(entity.id), depth + 1, action, add_below);
        }
    }
}

/// Icon telling what an entity mainly is.
fn entity_icon(entity: &EntityDef) -> &'static str {
    use theme::icon;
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
