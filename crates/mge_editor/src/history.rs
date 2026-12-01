//! Undoable edits of a map or prefab document.

use std::time::{Duration, Instant};

use mge_format::{EntityDef, MapDef, MapSettings};

/// Edits of the same entity within this window collapse into one undo step.
const COALESCE_WINDOW: Duration = Duration::from_millis(600);

#[derive(Debug, Clone)]
pub enum Edit {
    /// Replaces one entity, `before` and `after` share the id.
    Entity {
        before: Box<EntityDef>,
        after: Box<EntityDef>,
    },
    /// Appends entities.
    Add(Vec<EntityDef>),
    /// Removes entities, stored with their index in ascending order.
    Remove(Vec<(usize, EntityDef)>),
    Settings {
        before: MapSettings,
        after: MapSettings,
    },
    /// Several edits that form one undo step.
    Group(Vec<Edit>),
}

impl Edit {
    pub fn apply(&self, map: &mut MapDef) {
        match self {
            Edit::Entity { after, .. } => replace(map, after),
            Edit::Add(entities) => map.entities.extend(entities.iter().cloned()),
            Edit::Remove(entities) => {
                for (index, _) in entities.iter().rev() {
                    map.entities.remove(*index);
                }
            }
            Edit::Settings { after, .. } => map.settings = *after,
            Edit::Group(edits) => edits.iter().for_each(|edit| edit.apply(map)),
        }
    }

    pub fn revert(&self, map: &mut MapDef) {
        match self {
            Edit::Entity { before, .. } => replace(map, before),
            Edit::Add(entities) => {
                let len = map.entities.len() - entities.len();
                map.entities.truncate(len);
            }
            Edit::Remove(entities) => {
                for (index, entity) in entities {
                    map.entities.insert(*index, entity.clone());
                }
            }
            Edit::Settings { before, .. } => map.settings = *before,
            Edit::Group(edits) => edits.iter().rev().for_each(|edit| edit.revert(map)),
        }
    }

    /// True if only transforms differ, the preview can then be patched in place.
    pub fn transform_only(&self) -> bool {
        match self {
            Edit::Entity { before, after } => {
                let mut moved = (**before).clone();
                moved.transform = after.transform;
                moved == **after
            }
            _ => false,
        }
    }
}

fn replace(map: &mut MapDef, entity: &EntityDef) {
    if let Some(slot) = map.entities.iter_mut().find(|e| e.id == entity.id) {
        *slot = entity.clone();
    }
}

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    last_push: Option<Instant>,
}

impl History {
    /// Records an edit that was already applied.
    pub fn push(&mut self, edit: Edit, coalesce: bool) {
        self.redo.clear();
        let recent = self
            .last_push
            .is_some_and(|at| at.elapsed() < COALESCE_WINDOW);
        self.last_push = Some(Instant::now());
        if coalesce
            && recent
            && let Edit::Entity { after, .. } = &edit
            && let Some(Edit::Entity {
                before: last_before,
                after: last_after,
            }) = self.undo.last_mut()
            && last_before.id == after.id
        {
            *last_after = after.clone();
            return;
        }
        self.undo.push(edit);
    }

    pub fn undo(&mut self, map: &mut MapDef) -> Option<&Edit> {
        let edit = self.undo.pop()?;
        edit.revert(map);
        self.last_push = None;
        self.redo.push(edit);
        self.redo.last()
    }

    pub fn redo(&mut self, map: &mut MapDef) -> Option<&Edit> {
        let edit = self.redo.pop()?;
        edit.apply(map);
        self.last_push = None;
        self.undo.push(edit);
        self.undo.last()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{EntityId, TransformDef};

    fn entity(id: u64) -> EntityDef {
        EntityDef::new(EntityId(id), format!("e{id}"))
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut map = MapDef::default();
        let mut history = History::default();

        let add = Edit::Add(vec![entity(1), entity(2), entity(3)]);
        add.apply(&mut map);
        history.push(add, false);

        let remove = Edit::Remove(vec![(0, entity(1)), (2, entity(3))]);
        remove.apply(&mut map);
        history.push(remove, false);
        assert_eq!(map.entities.len(), 1);

        history.undo(&mut map);
        let ids: Vec<u64> = map.entities.iter().map(|e| e.id.0).collect();
        assert_eq!(ids, [1, 2, 3]);

        history.undo(&mut map);
        assert!(map.entities.is_empty());
        history.redo(&mut map);
        history.redo(&mut map);
        assert_eq!(map.entities.len(), 1);
        assert!(!history.can_redo());
    }

    #[test]
    fn coalesces_edits_of_one_entity() {
        let mut history = History::default();
        let mut map = MapDef::default();
        map.entities.push(entity(1));
        for x in 1..=3 {
            let before = map.entities[0].clone();
            let mut after = before.clone();
            after.transform = TransformDef::from_translation([x as f32, 0.0, 0.0].into());
            let edit = Edit::Entity {
                before: Box::new(before),
                after: Box::new(after),
            };
            assert!(edit.transform_only());
            edit.apply(&mut map);
            history.push(edit, true);
        }
        history.undo(&mut map);
        assert_eq!(map.entities[0].transform, TransformDef::IDENTITY);
        assert!(!history.can_undo());
    }
}
