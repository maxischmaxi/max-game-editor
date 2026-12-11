//! Undoable edits of a map or prefab document.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bevy::math::IVec2;
use mge_format::{
    AssetRef, ColliderShape, ComponentDef, CueDef, EntityDef, EntityId, MapDef, MapSettings,
    MaterialDef, References, SkyDef, TerrainDef, WorldDef,
};
use mge_runtime::terrain::{TerrainField, TerrainPatch};

/// Edits of the same entity within this window collapse into one undo step.
pub const COALESCE_WINDOW: Duration = Duration::from_millis(600);

fn same_kind(a: &Edit, b: &Edit) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Memory the terrain snapshots of the undo steps may take, older steps go first.
const TERRAIN_BUDGET: usize = 256 << 20;
/// Most steps a document keeps, the oldest go first.
const MOST_STEPS: usize = 2000;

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
    /// Puts entities at their index, in ascending order.
    Insert(Vec<(usize, EntityDef)>),
    Settings {
        before: Box<MapSettings>,
        after: Box<MapSettings>,
    },
    /// Layers, scatter kinds and size of the terrain, `None` is no terrain.
    /// The list of tiles is not part of it, it follows the tiles themselves.
    TerrainDef {
        before: Option<Box<TerrainDef>>,
        after: Option<Box<TerrainDef>>,
    },
    /// The sky of the map, `None` is no sky.
    Sky {
        before: Option<Box<SkyDef>>,
        after: Option<Box<SkyDef>>,
    },
    /// The sea of the map, `None` is no sea.
    Sea {
        before: Option<Box<mge_format::SeaDef>>,
        after: Option<Box<mge_format::SeaDef>>,
    },
    /// How the map is walked and where its baked mesh is.
    Nav {
        before: Box<mge_format::NavSettingsDef>,
        after: Box<mge_format::NavSettingsDef>,
    },
    /// Heights, weights, holes and objects of the touched tiles.
    Terrain(TerrainPatch),
    /// Tiles of a layer as cell, tile before and tile after. A stroke stays this
    /// small, the layer itself is never copied.
    Tiles {
        entity: EntityId,
        cells: Vec<(IVec2, u16, u16)>,
    },
    /// Several edits that form one undo step.
    Group(Vec<Edit>),
}

/// Names an entity in a label, its id when it has no name.
fn named(entity: &EntityDef) -> String {
    match entity.name.is_empty() {
        true => format!("#{}", entity.id.0),
        false => entity.name.clone(),
    }
}

/// Names a list of entities in a label.
fn many<'a>(verb: &str, mut entities: impl ExactSizeIterator<Item = &'a EntityDef>) -> String {
    match entities.len() {
        1 => format!("{verb} {}", named(entities.next().unwrap())),
        n => format!("{verb} {n} entities"),
    }
}

/// What turning a part of the map on, off or changing it is called.
fn toggled<T>(what: &str, before: &Option<T>, after: &Option<T>) -> String {
    match (before, after) {
        (None, Some(_)) => format!("Add {what}"),
        (Some(_), None) => format!("Remove {what}"),
        _ => format!("Change {what}"),
    }
}

impl Edit {
    /// What the step did, as the undo panel lists it.
    pub fn label(&self) -> String {
        match self {
            Edit::Entity { before, after } => {
                let verb = if before.name != after.name {
                    return format!("Rename {} to {}", named(before), named(after));
                } else if before.parent != after.parent {
                    "Reparent"
                } else if before.components == after.components
                    && before.transform != after.transform
                {
                    "Move"
                } else if before.components.len() < after.components.len() {
                    "Add component to"
                } else if before.components.len() > after.components.len() {
                    "Remove component from"
                } else {
                    "Change"
                };
                format!("{verb} {}", named(after))
            }
            Edit::Add(entities) => many("Add", entities.iter()),
            Edit::Remove(entities) => many("Delete", entities.iter().map(|(_, entity)| entity)),
            Edit::Insert(entities) => many("Insert", entities.iter().map(|(_, entity)| entity)),
            Edit::Settings { .. } => "Change map settings".to_owned(),
            Edit::TerrainDef { before, after } => toggled("terrain", before, after),
            Edit::Sky { before, after } => toggled("sky", before, after),
            Edit::Sea { before, after } => toggled("sea", before, after),
            Edit::Nav { .. } => "Change navigation".to_owned(),
            Edit::Terrain(_) => "Shape terrain".to_owned(),
            Edit::Tiles { cells, .. } => match cells.len() {
                1 => "Paint a tile".to_owned(),
                n => format!("Paint {n} tiles"),
            },
            Edit::Group(edits) => match edits.as_slice() {
                [] => "Nothing".to_owned(),
                [one] => one.label(),
                // the same thing done to many reads as one
                [first, rest @ ..] if rest.iter().all(|edit| same_kind(first, edit)) => match first
                {
                    Edit::Entity { .. } => format!("Change {} entities", edits.len()),
                    _ => first.label(),
                },
                [first, rest @ ..] => format!("{} and {} more", first.label(), rest.len()),
            },
        }
    }

    pub fn apply(&self, map: &mut MapDef, field: &mut TerrainField) {
        match self {
            Edit::Entity { after, .. } => replace(map, after),
            Edit::Add(entities) => map.entities.extend(entities.iter().cloned()),
            Edit::Remove(entities) => {
                for (index, _) in entities.iter().rev() {
                    map.entities.remove(*index);
                }
            }
            Edit::Insert(entities) => {
                for (index, entity) in entities {
                    let index = (*index).min(map.entities.len());
                    map.entities.insert(index, entity.clone());
                }
            }
            Edit::Settings { after, .. } => map.settings = **after,
            Edit::TerrainDef { after, .. } => map.terrain = after.as_deref().cloned(),
            Edit::Sky { after, .. } => map.sky = after.as_deref().cloned(),
            Edit::Sea { after, .. } => map.sea = after.as_deref().cloned(),
            Edit::Nav { after, .. } => map.nav = (**after).clone(),
            Edit::Terrain(patch) => field.apply(patch),
            Edit::Tiles { entity, cells } => {
                let cells = cells.iter().map(|(cell, _, after)| (*cell, *after));
                set_tiles(map, *entity, cells);
            }
            Edit::Group(edits) => edits.iter().for_each(|edit| edit.apply(map, field)),
        }
    }

    pub fn revert(&self, map: &mut MapDef, field: &mut TerrainField) {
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
            Edit::Insert(entities) => {
                for (index, _) in entities.iter().rev() {
                    let index = (*index).min(map.entities.len() - 1);
                    map.entities.remove(index);
                }
            }
            Edit::Settings { before, .. } => map.settings = **before,
            Edit::TerrainDef { before, .. } => map.terrain = before.as_deref().cloned(),
            Edit::Sky { before, .. } => map.sky = before.as_deref().cloned(),
            Edit::Sea { before, .. } => map.sea = before.as_deref().cloned(),
            Edit::Nav { before, .. } => map.nav = (**before).clone(),
            Edit::Terrain(patch) => field.revert(patch),
            Edit::Tiles { entity, cells } => {
                let cells = cells.iter().rev().map(|(cell, before, _)| (*cell, *before));
                set_tiles(map, *entity, cells);
            }
            Edit::Group(edits) => edits.iter().rev().for_each(|edit| edit.revert(map, field)),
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

    /// The entities the preview spawns again for the edit, `None` if the whole map has to.
    pub fn respawned(&self) -> Option<Vec<EntityId>> {
        match self {
            Edit::Entity { after, .. } => Some(vec![after.id]),
            Edit::Add(entities) => Some(entities.iter().map(|entity| entity.id).collect()),
            Edit::Remove(entities) | Edit::Insert(entities) => {
                Some(entities.iter().map(|(_, entity)| entity.id).collect())
            }
            Edit::Group(edits) => {
                let mut all = Vec::new();
                for edit in edits {
                    all.extend(edit.respawned()?);
                }
                Some(all)
            }
            _ => None,
        }
    }

    /// The entity whose spawned copy can be patched in place, if the edit allows that.
    pub fn patchable(&self) -> Option<EntityId> {
        let Edit::Entity { before, after } = self else {
            return None;
        };
        if before.components.len() != after.components.len() {
            return None;
        }
        let mut eased = (**before).clone();
        eased.name = after.name.clone();
        eased.transform = after.transform;
        eased.tags = after.tags.clone();
        eased.properties = after.properties.clone();
        for (old, new) in eased.components.iter_mut().zip(&after.components) {
            let follows = match (&*old, new) {
                (ComponentDef::Light(a), ComponentDef::Light(b)) => {
                    std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
                }
                (ComponentDef::Camera(_), ComponentDef::Camera(_))
                | (ComponentDef::DepthOfField(_), ComponentDef::DepthOfField(_))
                | (ComponentDef::RigidBody(_), ComponentDef::RigidBody(_))
                | (ComponentDef::Marker(_), ComponentDef::Marker(_))
                | (ComponentDef::Interactable(_), ComponentDef::Interactable(_)) => true,
                // another normal map has to be loaded
                (ComponentDef::Water(a), ComponentDef::Water(b)) => {
                    a.look.normal_map == b.look.normal_map
                }
                // another image has to be loaded
                (ComponentDef::Decal(a), ComponentDef::Decal(b)) => a.image == b.image,
                (ComponentDef::ReflectionProbe(_), ComponentDef::ReflectionProbe(_)) => true,
                (ComponentDef::LightVolume(_), ComponentDef::LightVolume(_)) => true,
                (ComponentDef::FogVolume(_), ComponentDef::FogVolume(_)) => true,
                // mesh and baked shapes load assets, those need a respawn
                (ComponentDef::Collider(a), ComponentDef::Collider(b)) => {
                    a.shape == b.shape || (plain(&a.shape) && plain(&b.shape))
                }
                _ => false,
            };
            if follows {
                *old = new.clone();
            }
        }
        (eased == **after).then_some(after.id)
    }

    /// True if nothing but the terrain changes, the spawned entities then stay.
    pub fn terrain_only(&self) -> bool {
        match self {
            Edit::TerrainDef { .. } | Edit::Terrain(_) => true,
            Edit::Group(edits) => edits.iter().all(Edit::terrain_only),
            _ => false,
        }
    }

    /// True if nothing but the sky changes, the preview swaps it in place.
    pub fn sky_only(&self) -> bool {
        match self {
            Edit::Sky { .. } => true,
            Edit::Group(edits) => edits.iter().all(Edit::sky_only),
            _ => false,
        }
    }

    /// True if nothing but the sea changes, the preview swaps it in place.
    pub fn sea_only(&self) -> bool {
        match self {
            Edit::Sea { .. } => true,
            Edit::Group(edits) => edits.iter().all(Edit::sea_only),
            _ => false,
        }
    }

    /// True if only the navigation settings change, nothing spawned shows them.
    pub fn nav_only(&self) -> bool {
        match self {
            Edit::Nav { .. } => true,
            Edit::Group(edits) => edits.iter().all(Edit::nav_only),
            _ => false,
        }
    }

    /// Tiles the edit touches.
    pub fn tiles(&self, found: &mut Vec<IVec2>) {
        match self {
            Edit::Terrain(patch) => found.extend(patch.tiles.iter().map(|tile| tile.coord)),
            Edit::Group(edits) => edits.iter().for_each(|edit| edit.tiles(found)),
            _ => {}
        }
    }

    /// Calls `visit` for every asset reference the edit keeps.
    fn visit_refs(&mut self, visit: &mut dyn FnMut(&mut AssetRef)) {
        match self {
            Edit::Entity { before, after } => {
                before.visit_refs(visit);
                after.visit_refs(visit);
            }
            Edit::Add(entities) => entities.iter_mut().for_each(|e| e.visit_refs(visit)),
            Edit::Remove(entities) | Edit::Insert(entities) => {
                entities.iter_mut().for_each(|(_, e)| e.visit_refs(visit))
            }
            Edit::TerrainDef { before, after } => {
                for def in [before, after].into_iter().flatten() {
                    def.visit_refs(visit);
                }
            }
            Edit::Sea { before, after } => {
                for sea in [before, after].into_iter().flatten() {
                    if let Some(map) = &mut sea.look.normal_map {
                        visit(map);
                    }
                }
            }
            Edit::Sky { before, after } => {
                for shader in [before, after]
                    .into_iter()
                    .flatten()
                    .filter_map(|sky| sky.shader.as_mut())
                {
                    visit(&mut shader.shader);
                    for texture in &mut shader.textures {
                        visit(&mut texture.texture);
                    }
                }
            }
            Edit::Group(edits) => edits.iter_mut().for_each(|edit| edit.visit_refs(visit)),
            Edit::Nav { before, after } => {
                for settings in [before, after] {
                    if let Some(mesh) = &mut settings.mesh {
                        visit(mesh);
                    }
                }
            }
            Edit::Settings { .. } | Edit::Terrain(_) | Edit::Tiles { .. } => {}
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Edit::Terrain(patch) => patch.bytes(),
            Edit::Group(edits) => edits.iter().map(Edit::bytes).sum(),
            _ => 0,
        }
    }
}

fn set_tiles(map: &mut MapDef, entity: EntityId, cells: impl Iterator<Item = (IVec2, u16)>) {
    let layer = map
        .entities
        .iter_mut()
        .find(|other| other.id == entity)
        .and_then(|entity| {
            entity
                .components
                .iter_mut()
                .find_map(|component| match component {
                    ComponentDef::TilemapLayer(layer) => Some(layer),
                    _ => None,
                })
        });
    if let Some(layer) = layer {
        for (cell, tile) in cells {
            layer.set_tile(cell, tile);
        }
    }
}

fn replace(map: &mut MapDef, entity: &EntityDef) {
    if let Some(slot) = map.entities.iter_mut().find(|e| e.id == entity.id) {
        *slot = entity.clone();
    }
}

/// Number that orders the steps of all histories.
static NEXT_STAMP: AtomicU64 = AtomicU64::new(1);

fn stamp() -> u64 {
    NEXT_STAMP.fetch_add(1, Ordering::Relaxed)
}

/// The stamp the next step gets.
pub fn next_stamp() -> u64 {
    NEXT_STAMP.load(Ordering::Relaxed)
}

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    // stamps of the steps, same order as the edits
    undo_stamps: Vec<u64>,
    redo_stamps: Vec<u64>,
    last_push: Option<Instant>,
}

impl History {
    /// Follows a renamed file, so older steps do not bring the old path back.
    pub fn redirect(&mut self, old: &AssetRef, new: &AssetRef) {
        for edit in self.undo.iter_mut().chain(&mut self.redo) {
            edit.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                }
            });
        }
    }

    /// The next edit starts a step of its own, however soon it comes.
    pub fn seal(&mut self) {
        self.last_push = None;
    }

    /// Records an edit that was already applied.
    pub fn push(&mut self, edit: Edit, coalesce: bool) {
        self.clear_redo();
        let recent = self
            .last_push
            .is_some_and(|at| at.elapsed() < COALESCE_WINDOW);
        self.last_push = Some(Instant::now());
        let merged = match (&edit, self.undo.last_mut()) {
            _ if !(coalesce && recent) => false,
            (
                Edit::Entity { after, .. },
                Some(Edit::Entity {
                    before: last_before,
                    after: last_after,
                }),
            ) if last_before.id == after.id => {
                *last_after = after.clone();
                true
            }
            (
                Edit::TerrainDef { after, .. },
                Some(Edit::TerrainDef {
                    after: last_after, ..
                }),
            ) => {
                *last_after = after.clone();
                true
            }
            (
                Edit::Sea { after, .. },
                Some(Edit::Sea {
                    before: Some(_),
                    after: last_after @ Some(_),
                }),
            ) if after.is_some() => {
                *last_after = after.clone();
                true
            }
            // adding and removing the sky stay steps of their own
            (
                Edit::Sky { after, .. },
                Some(Edit::Sky {
                    before: Some(_),
                    after: last_after @ Some(_),
                }),
            ) if after.is_some() => {
                *last_after = after.clone();
                true
            }
            // the same entities changed together, as from the inspector of several
            (Edit::Group(edits), Some(Edit::Group(last)))
                if edits.len() == last.len()
                    && edits.iter().zip(last.iter()).all(|pair| {
                        matches!(pair, (Edit::Entity { after, .. }, Edit::Entity { before, .. })
                            if after.id == before.id)
                    }) =>
            {
                for (edit, last) in edits.iter().zip(last.iter_mut()) {
                    if let (Edit::Entity { after, .. }, Edit::Entity { after: last, .. }) =
                        (edit, last)
                    {
                        *last = after.clone();
                    }
                }
                true
            }
            _ => false,
        };
        // a stroke grows cell by cell
        let merged = merged
            || match (&edit, self.undo.last_mut()) {
                (
                    Edit::Tiles { entity, cells },
                    Some(Edit::Tiles {
                        entity: last,
                        cells: stroke,
                    }),
                ) if coalesce && recent && last == entity => {
                    stroke.extend(cells);
                    true
                }
                _ => false,
            };
        if merged {
            *self.undo_stamps.last_mut().unwrap() = stamp();
            return;
        }
        let heavy = edit.bytes() > 0;
        self.undo.push(edit);
        self.undo_stamps.push(stamp());
        if heavy {
            let mut bytes: usize = self.undo.iter().map(Edit::bytes).sum();
            while bytes > TERRAIN_BUDGET && self.undo.len() > 1 {
                bytes -= self.undo.remove(0).bytes();
                self.undo_stamps.remove(0);
            }
        }
        if self.undo.len() > MOST_STEPS {
            let over = self.undo.len() - MOST_STEPS;
            self.undo.drain(..over);
            self.undo_stamps.drain(..over);
        }
    }

    pub fn undo(&mut self, map: &mut MapDef, field: &mut TerrainField) -> Option<&Edit> {
        let edit = self.undo.pop()?;
        edit.revert(map, field);
        self.last_push = None;
        self.redo.push(edit);
        self.redo_stamps.extend(self.undo_stamps.pop());
        self.redo.last()
    }

    pub fn redo(&mut self, map: &mut MapDef, field: &mut TerrainField) -> Option<&Edit> {
        let edit = self.redo.pop()?;
        edit.apply(map, field);
        self.last_push = None;
        self.undo.push(edit);
        self.undo_stamps.extend(self.redo_stamps.pop());
        self.undo.last()
    }

    pub fn clear_redo(&mut self) {
        self.redo.clear();
        self.redo_stamps.clear();
    }

    /// Stamp of the step `undo` would take back.
    pub fn undo_stamp(&self) -> Option<u64> {
        self.undo_stamps.last().copied()
    }

    /// Steps that can be taken back, oldest first, and those that can be
    /// brought back, the next one first.
    pub fn steps(&self) -> (Vec<Step>, Vec<Step>) {
        let list = |edits: &[Edit], stamps: &[u64]| -> Vec<Step> {
            (edits.iter().zip(stamps))
                .map(|(edit, stamp)| Step {
                    stamp: *stamp,
                    label: edit.label(),
                    project: false,
                })
                .collect()
        };
        let mut redo = list(&self.redo, &self.redo_stamps);
        redo.reverse();
        (list(&self.undo, &self.undo_stamps), redo)
    }

    /// Stamp of the step `redo` would bring back.
    pub fn redo_stamp(&self) -> Option<u64> {
        self.redo_stamps.last().copied()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

/// Edit of something that belongs to the project and not to one map.
#[derive(Debug, Clone)]
pub enum ProjectEdit {
    Material {
        path: AssetRef,
        before: Box<MaterialDef>,
        after: Box<MaterialDef>,
    },
    DefaultMap {
        before: Option<String>,
        after: Option<String>,
    },
    /// Files and materials an import brought in, undo puts them into the trash.
    Imported {
        paths: Vec<String>,
        /// What undo took away, for redo.
        taken: Option<Box<crate::project::Taken>>,
    },
    /// A document or file got a new name: `from` and `to` are names, paths for a file.
    Renamed {
        kind: Named,
        from: String,
        to: String,
    },
    /// Settings of the world: name, layers, languages, fonts, audio buses and the like.
    World {
        before: Box<WorldDef>,
        after: Box<WorldDef>,
        /// Cues the change moved to other buses, by path, before and after.
        cues: Vec<(AssetRef, CueDef, CueDef)>,
    },
    /// Files and documents that went into the trash.
    Deleted {
        label: String,
        again: Again,
        taken: Box<crate::project::Taken>,
    },
}

/// The kinds of things a rename step names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Map,
    Material,
    Prefab,
    Interface,
    Cue,
    Effect,
    Sheet,
    Table,
    Text,
    File,
}

/// What redo deletes once more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Again {
    /// Files and documents by their path in the project.
    Paths(Vec<String>),
    /// A map by its name.
    Map(String),
}

impl ProjectEdit {
    pub fn label(&self) -> String {
        match self {
            ProjectEdit::Material { path, .. } => {
                let name = path.as_str().rsplit('/').next().unwrap_or(path.as_str());
                let name = name.split('.').next().unwrap_or(name);
                format!("Change material {name}")
            }
            ProjectEdit::DefaultMap {
                after: Some(map), ..
            } => format!("Start with map {map}"),
            ProjectEdit::DefaultMap { after: None, .. } => "Clear the start map".to_owned(),
            ProjectEdit::Deleted { label, .. } => label.clone(),
            ProjectEdit::World { .. } => "Change world settings".to_owned(),
            ProjectEdit::Imported { paths, .. } if paths.len() == 1 => {
                let name = paths[0].rsplit('/').next().unwrap_or(&paths[0]);
                format!("Import {name}")
            }
            ProjectEdit::Imported { paths, .. } => format!("Import {} files", paths.len()),
            ProjectEdit::Renamed { from, to, .. } => {
                let short = |name: &str| name.rsplit('/').next().unwrap_or(name).to_owned();
                format!("Rename {} to {}", short(from), short(to))
            }
        }
    }
}

/// Steps of undo of a document that is kept whole before each change.
#[derive(Debug)]
pub struct Snapshots<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    undo_stamps: Vec<u64>,
    redo_stamps: Vec<u64>,
    edited: Option<Instant>,
    limit: usize,
}

impl<T: Clone> Snapshots<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            undo_stamps: Vec::new(),
            redo_stamps: Vec::new(),
            edited: None,
            limit,
        }
    }

    /// Remembers `now` before a change. Changes in quick succession form
    /// one step when `coalesce` is set.
    pub fn checkpoint(&mut self, now: &T, coalesce: bool) {
        let time = Instant::now();
        let joins = coalesce
            && (self.edited).is_some_and(|edited| time.duration_since(edited) < COALESCE_WINDOW);
        self.edited = Some(time);
        if joins && !self.undo.is_empty() {
            return;
        }
        self.undo.push(now.clone());
        self.undo_stamps.push(stamp());
        if self.undo.len() > self.limit {
            self.undo.remove(0);
            self.undo_stamps.remove(0);
        }
        self.redo.clear();
        self.redo_stamps.clear();
    }

    /// Takes the newest step back into `def`, false when there is none.
    pub fn undo(&mut self, def: &mut T) -> bool {
        let Some(before) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(def, before));
        self.redo_stamps.extend(self.undo_stamps.pop());
        self.edited = None;
        true
    }

    /// Brings the next step back into `def`, false when there is none.
    pub fn redo(&mut self, def: &mut T) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(def, after));
        self.undo_stamps.extend(self.redo_stamps.pop());
        self.edited = None;
        true
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// Takes back the steps from `mark` on for good. Answers whether there were any.
    pub fn drop_after(&mut self, mark: u64, def: &mut T) -> bool {
        let mut dropped = false;
        while self.undo_stamps.last().is_some_and(|stamp| *stamp >= mark) {
            dropped |= self.undo(def);
        }
        if dropped {
            self.redo.clear();
            self.redo_stamps.clear();
        }
        dropped
    }
}

impl<T> Snapshots<T> {
    /// Forgets the steps from `mark` on and leaves the document as it is.
    /// Answers the state before the first of them.
    pub fn forget_after(&mut self, mark: u64) -> Option<T> {
        let from = self.undo_stamps.iter().position(|stamp| *stamp >= mark)?;
        self.undo_stamps.truncate(from);
        self.undo.drain(from..).next()
    }

    /// The stamps of the steps that can be taken back, oldest first, and of
    /// those that can be brought back, the next one last.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        (&self.undo_stamps, &self.redo_stamps)
    }
}

/// One step of undo as the undo panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub stamp: u64,
    pub label: String,
    /// A step of the project rather than of the open map or prefab.
    pub project: bool,
}

/// The steps of a map and of the project in the order they were done:
/// what can be taken back, oldest first, then what can be brought back,
/// the next one first.
pub fn timeline(map: &History, project: &ProjectHistory) -> (Vec<Step>, Vec<Step>) {
    let (mut undo, mut redo) = map.steps();
    let (project_undo, project_redo) = project.steps();
    undo.extend(project_undo);
    undo.sort_by_key(|step| step.stamp);
    redo.extend(project_redo);
    redo.sort_by_key(|step| step.stamp);
    (undo, redo)
}

#[derive(Debug, Default)]
pub struct ProjectHistory {
    undo: Vec<(u64, ProjectEdit)>,
    redo: Vec<(u64, ProjectEdit)>,
    last_push: Option<Instant>,
}

impl ProjectHistory {
    /// Follows a renamed file, see [`History::redirect`].
    pub fn redirect(&mut self, old: &AssetRef, new: &AssetRef) {
        let mut swap = |reference: &mut AssetRef| {
            if reference == old {
                *reference = new.clone();
            }
        };
        for (_, edit) in self.undo.iter_mut().chain(&mut self.redo) {
            if let ProjectEdit::Material {
                path,
                before,
                after,
            } = edit
            {
                swap(path);
                before.visit_refs(&mut swap);
                after.visit_refs(&mut swap);
            }
        }
    }

    /// Renamed maps keep their place as the default map.
    pub fn rename_map(&mut self, old: &str, new: &str) {
        for (_, edit) in self.undo.iter_mut().chain(&mut self.redo) {
            if let ProjectEdit::DefaultMap { before, after } = edit {
                for name in [before, after].into_iter().flatten() {
                    if name == old {
                        *name = new.to_owned();
                    }
                }
            }
        }
    }

    /// Records an edit that was already applied.
    pub fn push(&mut self, edit: ProjectEdit) {
        self.redo.clear();
        let recent = self
            .last_push
            .is_some_and(|at| at.elapsed() < COALESCE_WINDOW);
        self.last_push = Some(Instant::now());
        if recent
            && let ProjectEdit::Material { path, after, .. } = &edit
            && let Some((
                last_stamp,
                ProjectEdit::Material {
                    path: last_path,
                    after: last_after,
                    ..
                },
            )) = self.undo.last_mut()
            && last_path == path
        {
            *last_after = after.clone();
            *last_stamp = stamp();
            return;
        }
        self.undo.push((stamp(), edit));
        if self.undo.len() > MOST_STEPS {
            self.undo.remove(0);
        }
    }

    /// Moves the newest step to the redo side and returns it.
    pub fn undo(&mut self) -> Option<ProjectEdit> {
        let step = self.undo.pop()?;
        self.last_push = None;
        self.redo.push(step.clone());
        Some(step.1)
    }

    /// The step that redo brings back next, undo of an import keeps what it took.
    pub fn next_mut(&mut self) -> Option<&mut ProjectEdit> {
        self.redo.last_mut().map(|(_, edit)| edit)
    }

    /// The step that was done last, redo of a delete renews what it took.
    pub fn last_mut(&mut self) -> Option<&mut ProjectEdit> {
        self.undo.last_mut().map(|(_, edit)| edit)
    }

    pub fn redo(&mut self) -> Option<ProjectEdit> {
        let step = self.redo.pop()?;
        self.last_push = None;
        self.undo.push(step.clone());
        Some(step.1)
    }

    pub fn clear_redo(&mut self) {
        self.redo.clear();
    }

    /// How many steps there are; with `seal` a mark `drop_after` goes back to.
    pub fn mark(&self) -> usize {
        self.undo.len()
    }

    /// The next edit is a step of its own, it never grows the one before.
    pub fn seal(&mut self) {
        self.last_push = None;
    }

    /// Takes the steps after `mark` away for good, newest first, without
    /// putting them on the redo side.
    pub fn drop_after(&mut self, mark: usize) -> Vec<ProjectEdit> {
        let at = mark.min(self.undo.len());
        self.last_push = None;
        self.undo.drain(at..).rev().map(|step| step.1).collect()
    }

    pub fn undo_stamp(&self) -> Option<u64> {
        self.undo.last().map(|step| step.0)
    }

    /// Like [`History::steps`].
    pub fn steps(&self) -> (Vec<Step>, Vec<Step>) {
        let list = |steps: &[(u64, ProjectEdit)]| -> Vec<Step> {
            (steps.iter())
                .map(|(stamp, edit)| Step {
                    stamp: *stamp,
                    label: edit.label(),
                    project: true,
                })
                .collect()
        };
        let mut redo = list(&self.redo);
        redo.reverse();
        (list(&self.undo), redo)
    }

    pub fn redo_stamp(&self) -> Option<u64> {
        self.redo.last().map(|step| step.0)
    }
}

/// Shapes that are described by numbers alone.
fn plain(shape: &ColliderShape) -> bool {
    !matches!(
        shape,
        ColliderShape::ConvexHull { .. }
            | ColliderShape::Trimesh { .. }
            | ColliderShape::Baked { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{EntityId, TransformDef};

    fn entity(id: u64) -> EntityDef {
        EntityDef::new(EntityId(id), format!("e{id}"))
    }

    #[test]
    fn changing_a_marker_patches_instead_of_rebuilding() {
        use mge_format::{MarkerDef, MarkerShape};
        let mut before = entity(1);
        before
            .components
            .push(ComponentDef::Marker(MarkerDef::default()));
        let mut after = before.clone();
        after.components[0] = ComponentDef::Marker(MarkerDef {
            kind: "player_start".into(),
            shape: MarkerShape::Sphere { radius: 3.0 },
            ..Default::default()
        });
        let edit = Edit::Entity {
            before: Box::new(before.clone()),
            after: Box::new(after),
        };
        assert_eq!(edit.patchable(), Some(EntityId(1)));

        // a marker that appears needs the entity spawned again
        let added = Edit::Entity {
            before: Box::new(entity(1)),
            after: Box::new(before),
        };
        assert_eq!(added.patchable(), None);
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut map = MapDef::default();
        let mut history = History::default();
        let mut field = TerrainField::default();

        let add = Edit::Add(vec![entity(1), entity(2), entity(3)]);
        add.apply(&mut map, &mut field);
        history.push(add, false);

        let remove = Edit::Remove(vec![(0, entity(1)), (2, entity(3))]);
        remove.apply(&mut map, &mut field);
        history.push(remove, false);
        assert_eq!(map.entities.len(), 1);

        history.undo(&mut map, &mut field);
        let ids: Vec<u64> = map.entities.iter().map(|e| e.id.0).collect();
        assert_eq!(ids, [1, 2, 3]);

        history.undo(&mut map, &mut field);
        assert!(map.entities.is_empty());
        history.redo(&mut map, &mut field);
        history.redo(&mut map, &mut field);
        assert_eq!(map.entities.len(), 1);
        assert!(!history.can_redo());
    }

    #[test]
    fn coalesces_edits_of_one_entity() {
        let mut history = History::default();
        let mut field = TerrainField::default();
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
            edit.apply(&mut map, &mut field);
            history.push(edit, true);
        }
        history.undo(&mut map, &mut field);
        assert_eq!(map.entities[0].transform, TransformDef::IDENTITY);
        assert!(!history.can_undo());
    }
}
