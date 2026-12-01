//! Editor state: the open project, selection and all document mutations.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use bevy_egui::egui;
use mge_format::{
    ComponentDef, EntityDef, EntityId, MapKind, MapSettings, PrefabInstanceDef, TilemapLayerDef,
    next_entity_id,
};

use crate::{
    history::Edit,
    project::{MapDoc, Project},
};

/// What the preview has to do to match the document again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Sync {
    #[default]
    None,
    /// Only transforms changed, patch the spawned entities.
    Transforms,
    /// Only tiles changed, patch the spawned tile layers.
    Tiles,
    /// Respawn the map.
    Rebuild,
}

/// Tileset of the selected tile layer in a form egui can draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub texture: egui::TextureId,
    pub image_size: UVec2,
}

#[derive(Resource)]
pub struct Editor {
    pub project: Project,
    pub active_map: usize,
    /// Prefab that is edited instead of the active map.
    pub active_prefab: Option<usize>,
    pub show_colliders: bool,
    /// Tile the brush places, `None` while tiles are not painted.
    pub tile_brush: Option<u16>,
    pub palette: Option<Palette>,
    pub selection: Option<EntityId>,
    pub sync: Sync,
    pub status: String,
    /// Viewport tab in logical window coordinates.
    pub viewport: Option<Rect>,
    pub viewport_hovered: bool,
    /// Set by the ui to make the camera frame the selection.
    pub focus_requested: bool,
    /// Material shown in the inspector instead of the selected entity.
    pub selected_material: Option<usize>,
    /// Set by the ui to open the import dialog.
    pub import_requested: bool,
    pub export_requested: bool,
    /// Way out of the project the user asked for.
    pub leave: Option<Leave>,
    /// The user decided to drop unsaved changes.
    pub leave_confirmed: bool,
    /// Folder dialog for another project the user asked for.
    pub project_requested: Option<crate::recent::Pick>,
    /// Respawn the map once the edited material is loaded again.
    pub rebuild_after_reload: bool,
}

/// What happens after the project is left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    Quit,
    Open(std::path::PathBuf),
}

impl Editor {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            active_map: 0,
            active_prefab: None,
            show_colliders: true,
            tile_brush: None,
            palette: None,
            selection: None,
            sync: Sync::Rebuild,
            status: String::new(),
            viewport: None,
            viewport_hovered: false,
            focus_requested: false,
            selected_material: None,
            import_requested: false,
            export_requested: false,
            leave: None,
            leave_confirmed: false,
            project_requested: None,
            rebuild_after_reload: false,
        }
    }

    /// The document that is edited, a map or a prefab.
    pub fn map(&self) -> &MapDoc {
        match self.active_prefab {
            Some(index) => &self.project.prefabs[index],
            None => &self.project.maps[self.active_map],
        }
    }

    /// Whether the edited document is shown with the 2d or the 3d camera.
    pub fn view_kind(&self) -> MapKind {
        if self.active_prefab.is_none() {
            return self.map().def.kind;
        }
        // prefabs have no kind, flat content decides
        let flat = self.map().def.entities.iter().any(|entity| {
            entity.components.iter().any(|component| {
                matches!(
                    component,
                    ComponentDef::Sprite(_) | ComponentDef::TilemapLayer(_)
                )
            })
        });
        if flat { MapKind::D2 } else { MapKind::D3 }
    }

    fn map_mut(&mut self) -> &mut MapDoc {
        match self.active_prefab {
            Some(index) => &mut self.project.prefabs[index],
            None => &mut self.project.maps[self.active_map],
        }
    }

    pub fn entity(&self, id: EntityId) -> Option<&EntityDef> {
        self.map().def.entities.iter().find(|e| e.id == id)
    }

    /// Tile layer of the selected entity.
    pub fn selected_layer(&self) -> Option<&TilemapLayerDef> {
        let entity = self.entity(self.selection?)?;
        entity.components.iter().find_map(|component| match component {
            ComponentDef::TilemapLayer(layer) => Some(layer),
            _ => None,
        })
    }

    /// Whether clicks in the viewport place tiles instead of selecting.
    pub fn painting(&self) -> bool {
        self.tile_brush.is_some() && self.selected_layer().is_some()
    }

    /// Places a tile on the selected layer.
    pub fn paint_tile(&mut self, cell: IVec2, tile: u16) {
        let Some(mut entity) = self.selection.and_then(|id| self.entity(id)).cloned() else {
            return;
        };
        let changed = entity.components.iter_mut().any(|component| match component {
            ComponentDef::TilemapLayer(layer) => layer.set_tile(cell, tile),
            _ => false,
        });
        if changed {
            // the spawned layer is patched, a stroke must not respawn the map
            let pending = self.sync;
            self.set_entity(entity, true);
            self.sync = pending.max(Sync::Tiles);
        }
    }

    /// Selects an entity, which also takes the inspector back from a material.
    pub fn select(&mut self, id: Option<EntityId>) {
        self.selection = id;
        self.selected_material = None;
    }

    pub fn switch_map(&mut self, index: usize) {
        let changes = index != self.active_map || self.active_prefab.is_some();
        if changes && index < self.project.maps.len() {
            self.leave_prefab();
            self.active_map = index;
            self.selection = None;
            self.sync = Sync::Rebuild;
        }
    }

    pub fn rename_map(&mut self, name: &str) {
        if let Err(error) = self.project.rename_map(self.active_map, name) {
            self.status = format!("could not rename the map: {error}");
        }
    }

    /// Deletes the open map and shows the one before it.
    pub fn delete_map(&mut self) {
        let name = self.project.maps[self.active_map].name.clone();
        match self.project.remove_map(self.active_map) {
            Ok(()) => {
                self.active_map = self.active_map.saturating_sub(1);
                self.selection = None;
                self.sync = Sync::Rebuild;
                self.status = format!("deleted map {name}");
            }
            Err(error) => self.status = format!("could not delete the map: {error}"),
        }
    }

    /// Edits a prefab instead of the map.
    pub fn open_prefab(&mut self, index: usize) {
        if self.active_prefab != Some(index) && index < self.project.prefabs.len() {
            self.leave_prefab();
            self.active_prefab = Some(index);
            self.selection = None;
            self.selected_material = None;
            self.sync = Sync::Rebuild;
        }
    }

    /// Writes the edited prefab so the maps using it show the changes.
    fn leave_prefab(&mut self) {
        if let Some(index) = self.active_prefab.take()
            && let Err(error) = self.project.write_prefab(index)
        {
            self.status = format!("could not write prefab: {error}");
        }
    }

    /// Adds an instance of a prefab and selects it.
    pub fn place_prefab(&mut self, index: usize) {
        let prefab = &self.project.prefabs[index];
        let name = prefab.name.clone();
        let instance = ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: prefab.path.clone(),
            overrides: Vec::new(),
        });
        self.add_entity(&name, None, vec![instance]);
    }

    /// Moves an entity with its descendants into a new prefab and leaves an
    /// instance of it in their place.
    pub fn make_prefab(&mut self, id: EntityId) {
        let Some(root) = self.entity(id).cloned() else {
            return;
        };
        let subtree = self.subtree(id);
        let removed: Vec<(usize, EntityDef)> = self
            .map()
            .def
            .entities
            .iter()
            .enumerate()
            .filter(|(_, e)| subtree.contains(&e.id))
            .map(|(index, e)| (index, e.clone()))
            .collect();
        let entities = removed
            .iter()
            .map(|(_, entity)| {
                let mut entity = entity.clone();
                // the instance carries the placement of the root
                if entity.id == id {
                    entity.parent = None;
                    entity.transform = Default::default();
                }
                entity
            })
            .collect();
        let index = match self.project.add_prefab(entities) {
            Ok(index) => index,
            Err(error) => {
                self.status = format!("could not create prefab: {error}");
                return;
            }
        };
        let mut instance = EntityDef::new(id, root.name);
        instance.parent = root.parent;
        instance.transform = root.transform;
        instance.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: self.project.prefabs[index].path.clone(),
            overrides: Vec::new(),
        })];
        let edit = Edit::Group(vec![Edit::Remove(removed), Edit::Add(vec![instance])]);
        self.apply(edit, false);
        self.status = format!("created {}", self.project.prefabs[index].name);
    }

    fn request(&mut self, edit: &Edit) {
        let sync = if edit.transform_only() {
            Sync::Transforms
        } else {
            Sync::Rebuild
        };
        self.sync = self.sync.max(sync);
    }

    /// Applies an edit and records it for undo.
    pub fn apply(&mut self, edit: Edit, coalesce: bool) {
        self.request(&edit);
        let map = self.map_mut();
        edit.apply(&mut map.def);
        map.history.push(edit, coalesce);
        map.dirty = true;
    }

    pub fn undo(&mut self) {
        let map = self.map_mut();
        if let Some(edit) = map.history.undo(&mut map.def).cloned() {
            map.dirty = true;
            self.request(&edit);
            self.drop_stale_selection();
        }
    }

    pub fn redo(&mut self) {
        let map = self.map_mut();
        if let Some(edit) = map.history.redo(&mut map.def).cloned() {
            map.dirty = true;
            self.request(&edit);
            self.drop_stale_selection();
        }
    }

    fn drop_stale_selection(&mut self) {
        if self.selection.is_some_and(|id| self.entity(id).is_none()) {
            self.selection = None;
        }
    }

    /// Replaces an entity if `after` differs from the document.
    pub fn set_entity(&mut self, after: EntityDef, coalesce: bool) {
        let Some(before) = self.entity(after.id) else {
            return;
        };
        if *before == after {
            return;
        }
        let edit = Edit::Entity {
            before: Box::new(before.clone()),
            after: Box::new(after),
        };
        self.apply(edit, coalesce);
    }

    pub fn set_settings(&mut self, after: MapSettings) {
        let before = self.map().def.settings;
        if before != after {
            self.apply(Edit::Settings { before, after }, false);
        }
    }

    /// Adds an entity and selects it.
    pub fn add_entity(
        &mut self,
        name: &str,
        parent: Option<EntityId>,
        components: Vec<ComponentDef>,
    ) -> EntityId {
        let id = self.map().def.next_entity_id();
        let mut entity = EntityDef::new(id, self.unique_name(name));
        entity.parent = parent;
        entity.components = components;
        self.apply(Edit::Add(vec![entity]), false);
        self.selection = Some(id);
        id
    }

    /// Removes an entity together with its descendants.
    pub fn delete(&mut self, id: EntityId) {
        let doomed = self.subtree(id);
        let removed: Vec<(usize, EntityDef)> = self
            .map()
            .def
            .entities
            .iter()
            .enumerate()
            .filter(|(_, e)| doomed.contains(&e.id))
            .map(|(index, e)| (index, e.clone()))
            .collect();
        if removed.is_empty() {
            return;
        }
        self.apply(Edit::Remove(removed), false);
        self.drop_stale_selection();
    }

    /// Copies an entity together with its descendants and selects the copy.
    pub fn duplicate(&mut self, id: EntityId) {
        let subtree = self.subtree(id);
        let entities = &self.map().def.entities;
        let first = next_entity_id(entities).0;
        let ids: HashMap<EntityId, EntityId> = entities
            .iter()
            .filter(|e| subtree.contains(&e.id))
            .zip(first..)
            .map(|(entity, next)| (entity.id, EntityId(next)))
            .collect();
        let mut copies: Vec<EntityDef> = entities
            .iter()
            .filter(|e| subtree.contains(&e.id))
            .cloned()
            .collect();
        for copy in &mut copies {
            let is_root = copy.id == id;
            copy.id = ids[&copy.id];
            if is_root {
                copy.name = self.unique_name(&copy.name);
            } else {
                copy.parent = copy.parent.map(|parent| ids[&parent]);
            }
        }
        let Some(new_root) = ids.get(&id).copied() else {
            return;
        };
        self.apply(Edit::Add(copies), false);
        self.selection = Some(new_root);
    }

    /// `id` and everything below it.
    fn subtree(&self, id: EntityId) -> HashSet<EntityId> {
        let entities = &self.map().def.entities;
        let mut found = HashSet::from([id]);
        // parents may come after their children, so repeat until nothing is added
        loop {
            let before = found.len();
            for entity in entities {
                if entity.parent.is_some_and(|parent| found.contains(&parent)) {
                    found.insert(entity.id);
                }
            }
            if found.len() == before {
                return found;
            }
        }
    }

    fn unique_name(&self, base: &str) -> String {
        let taken: HashSet<&str> = self
            .map()
            .def
            .entities
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        if !taken.contains(base) {
            return base.to_owned();
        }
        let stem = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        (2..)
            .map(|n| format!("{stem}_{n}"))
            .find(|name| !taken.contains(name.as_str()))
            .expect("a free name always exists")
    }

    pub fn save(&mut self) {
        self.status = match self.project.save() {
            Ok(()) => "saved".to_owned(),
            Err(error) => format!("save failed: {error}"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pillar() -> EntityDef {
        let mut entity = EntityDef::new(EntityId(7), "pillar");
        entity.transform.translation.x = 3.0;
        entity
    }

    #[test]
    fn make_prefab_leaves_an_instance_and_can_be_undone() {
        let root = std::env::temp_dir().join(format!("mge_editor_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        // a new map starts with its own entities
        let base = editor.map().def.entities.len();
        editor.apply(Edit::Add(vec![pillar()]), false);
        let mut child = EntityDef::new(EntityId(8), "top");
        child.parent = Some(EntityId(7));
        editor.apply(Edit::Add(vec![child]), false);

        editor.make_prefab(EntityId(7));
        let entities = &editor.map().def.entities;
        assert_eq!(entities.len(), base + 1);
        let instance = entities.last().unwrap();
        assert_eq!(instance.id, EntityId(7));
        assert_eq!(instance.transform.translation.x, 3.0);
        assert!(matches!(
            instance.components[..],
            [ComponentDef::PrefabInstance(_)]
        ));
        let prefab = &editor.project.prefabs[0];
        assert_eq!(prefab.def.entities.len(), 2);
        assert_eq!(prefab.def.entities[0].transform.translation.x, 0.0);
        assert!(root.join(prefab.path.as_str()).exists());

        // editing the prefab works on its entities, leaving returns to the map
        editor.open_prefab(0);
        assert_eq!(editor.map().def.entities.len(), 2);
        editor.switch_map(0);
        assert_eq!(editor.map().def.entities.len(), base + 1);

        editor.undo();
        assert_eq!(editor.map().def.entities.len(), base + 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn painting_tiles_patches_the_layer_and_can_be_undone() {
        let root = std::env::temp_dir().join(format!("mge_editor_tiles_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let layer = TilemapLayerDef {
            tileset: mge_format::AssetRef::new("assets/tiles.png"),
            tile_size: UVec2::splat(16),
            world_tile_size: Vec2::ONE,
            chunk_size: 32,
            chunks: Vec::new(),
        };
        let id = editor.add_entity("tiles", None, vec![ComponentDef::TilemapLayer(layer)]);
        editor.select(Some(id));
        editor.sync = Sync::None;

        editor.paint_tile(IVec2::new(-1, 40), 3);
        assert_eq!(editor.sync, Sync::Tiles);
        assert_eq!(editor.selected_layer().unwrap().tile(IVec2::new(-1, 40)), 3);

        // painting the same tile again changes nothing
        editor.sync = Sync::None;
        editor.paint_tile(IVec2::new(-1, 40), 3);
        assert_eq!(editor.sync, Sync::None);

        editor.undo();
        assert!(editor.selected_layer().unwrap().chunks.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn maps_can_be_renamed_and_deleted() {
        let root = std::env::temp_dir().join(format!("mge_editor_maps_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Project::open(&root).unwrap());
        let first = editor.map().name.clone();
        let index = editor.project.add_map(MapKind::D2);
        editor.switch_map(index);
        editor.save();
        let old_file = root.join(editor.map().path.as_str());
        assert!(old_file.exists());

        editor.rename_map("cave");
        assert!(!old_file.exists());
        assert!(root.join("maps/cave.map.ron").exists());
        editor.rename_map(&first);
        assert_eq!(editor.map().name, "cave", "taken names are refused");

        // the renamed map is found again after reopening the project
        let reopened = Project::open(&root).unwrap();
        assert!(reopened.maps.iter().any(|map| map.name == "cave"));

        editor.delete_map();
        assert_eq!(editor.map().name, first);
        assert!(!root.join("maps/cave.map.ron").exists());
        editor.delete_map();
        assert_eq!(editor.project.maps.len(), 1, "the last map stays");
        let _ = std::fs::remove_dir_all(&root);
    }
}
