//! A world project on disk: the manifest plus its map documents.

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use bevy::math::{IVec2, Vec3};
use mge_format::{
    AnimClipDef, AnimatorDef, AssetRef, BehaviorDef, BehaviorKind, BehaviorNodeDef,
    ColliderAssetDef, ColumnDef, ColumnKind, ComponentDef, CueDef, CustomMaterialDef, Document,
    EffectDef, EntityDef, EntityId, LightDef, LightKind, LodAssetDef, LodMeshesDef, LodPartMesh,
    LodSource, MapDef, MapKind, MaterialDef, NamedRef, PrefabDef, References, Rgba, RigDef,
    SchemaDef, ShaderParam, SpriteSheetDef, TableDef, TableProblem, TerrainDef, TerrainTile,
    TerrainTileRef, TextDef, TransformDef, UiDef, UiLayoutDef, UiNodeDef, UiSize, WorldDef,
};
use mge_runtime::{SKY_TEMPLATE_SHADER, TEMPLATE_SHADER, terrain::TerrainField};

use crate::history::{History, Snapshots};
use crate::jobs::Job;
use crate::save::{self, Key, Saved, Unit};
use crate::scan::{self, FileMeta, Scan};
use crate::undo_tree::UndoTree;

mod trash;
pub use trash::Taken;
pub(crate) use trash::collect_files;

const MODEL_EXTENSIONS: [&str; 2] = ["glb", "gltf"];
const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "ktx2", "hdr", "exr"];
const SHADER_EXTENSIONS: [&str; 2] = ["wesl", "wgsl"];

fn has_extension(file: &str, extensions: &[&str]) -> bool {
    file.rsplit_once('.').is_some_and(|(_, extension)| {
        extensions
            .iter()
            .any(|known| known.eq_ignore_ascii_case(extension))
    })
}

/// Ending of an animation clip.
pub const CLIP_EXTENSION: &str = ".anim.ron";

pub const ANIMATOR_EXTENSION: &str = ".animator.ron";

pub fn is_animator(file: &str) -> bool {
    file.ends_with(ANIMATOR_EXTENSION)
}

/// Ending of a behavior tree.
pub const BEHAVIOR_EXTENSION: &str = ".behavior.ron";

pub fn is_behavior(file: &str) -> bool {
    file.ends_with(BEHAVIOR_EXTENSION)
}

/// Ending of a data table.
pub const TABLE_EXTENSION: &str = ".table.ron";

pub fn is_table(file: &str) -> bool {
    file.ends_with(TABLE_EXTENSION)
}

/// Ending of an interface.
pub const UI_EXTENSION: &str = ".ui.ron";
/// Ending of a sound cue.
pub const CUE_EXTENSION: &str = ".cue.ron";
/// Sound files the audio backend reads.
pub const SOUND_EXTENSIONS: [&str; 2] = ["ogg", "wav"];

/// Ending of a sprite sheet.
pub const SHEET_EXTENSION: &str = ".sheet.ron";

pub fn is_sheet(file: &str) -> bool {
    file.ends_with(SHEET_EXTENSION)
}

/// Ending of a particle effect.
pub const EFFECT_EXTENSION: &str = ".vfx.ron";

pub fn is_effect(file: &str) -> bool {
    file.ends_with(EFFECT_EXTENSION)
}

/// Ending of a table of texts.
pub const TEXT_EXTENSION: &str = ".text.ron";

pub fn is_text(file: &str) -> bool {
    file.ends_with(TEXT_EXTENSION)
}

pub fn is_cue(file: &str) -> bool {
    file.ends_with(CUE_EXTENSION)
}

pub fn is_sound(file: &str) -> bool {
    has_extension(file, &SOUND_EXTENSIONS)
}

pub fn is_ui(file: &str) -> bool {
    file.ends_with(UI_EXTENSION)
}

pub fn is_clip(file: &str) -> bool {
    file.ends_with(CLIP_EXTENSION)
}

pub fn is_model(file: &str) -> bool {
    has_extension(file, &MODEL_EXTENSIONS)
}

/// Project files a picker offers, by kind.
#[derive(Debug, Default)]
pub struct AssetKinds {
    pub models: Arc<Vec<String>>,
    pub images: Arc<Vec<String>>,
    pub shaders: Arc<Vec<String>>,
    pub animators: Arc<Vec<String>>,
    pub behaviors: Arc<Vec<String>>,
    pub clips: Arc<Vec<String>>,
    pub sounds: Arc<Vec<String>>,
}

impl AssetKinds {
    fn of(files: &[String]) -> Self {
        let pick = |extensions: &[&str]| {
            let files = files.iter().filter(|file| has_extension(file, extensions));
            Arc::new(files.cloned().collect())
        };
        let named = |wanted: fn(&str) -> bool| {
            let files = files.iter().filter(|file| wanted(file));
            Arc::new(files.cloned().collect())
        };
        Self {
            models: pick(&MODEL_EXTENSIONS),
            images: pick(&IMAGE_EXTENSIONS),
            shaders: pick(&SHADER_EXTENSIONS),
            animators: named(is_animator),
            behaviors: named(is_behavior),
            clips: named(is_clip),
            sounds: pick(&SOUND_EXTENSIONS),
        }
    }
}

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(crate) const WORLD_EXTENSION: &str = ".world.ron";
pub(crate) const COLLIDER_EXTENSION: &str = ".collider.ron";
/// Undo steps a collider file keeps.
const COLLIDER_UNDO: usize = 64;

/// Undo steps a clip keeps, as long as they fit into [`CLIP_UNDO_KEYS`].
const CLIP_UNDO: usize = 64;
/// Keys all undo steps of a clip hold together, a long capture has a lot of them.
const CLIP_UNDO_KEYS: usize = 4_000_000;

/// An animation clip that was opened. Clips are read when they are needed,
/// a project can hold a lot of them.
pub struct ClipDoc {
    pub path: AssetRef,
    pub def: AnimClipDef,
    pub dirty: bool,
    /// Counts up with every change, poses that were worked out are thrown away by it.
    pub revision: u32,
    /// What became of the file since it was read or written.
    pub disk: Disk,
    /// The file as it was read or written last.
    stamp: Option<FileStamp>,
    undo: Vec<AnimClipDef>,
    redo: Vec<AnimClipDef>,
    edited: Option<Instant>,
}

/// A file of the project compared with what the editor holds of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Disk {
    #[default]
    Same,
    /// Deleted or moved away by something else.
    Gone,
    /// Written by something else.
    Changed,
    /// Written by something else into what cannot be read.
    Broken,
}

pub(crate) type FileStamp = (std::time::SystemTime, u64);

pub(crate) fn stamp_of(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Name and extension of a file, "idle.anim.ron" -> ("idle", "anim.ron").
pub fn split_file_name(base: &str) -> (&str, &str) {
    for extension in [
        CLIP_EXTENSION,
        ANIMATOR_EXTENSION,
        TABLE_EXTENSION,
        UI_EXTENSION,
        CUE_EXTENSION,
        EFFECT_EXTENSION,
        SHEET_EXTENSION,
        TEXT_EXTENSION,
    ] {
        if let Some(stem) = base.strip_suffix(extension) {
            return (stem, &extension[1..]);
        }
    }
    base.rsplit_once('.').unwrap_or((base, ""))
}

const ANIMATOR_UNDO: usize = 64;
const TABLE_UNDO: usize = 64;
const UI_UNDO: usize = 64;

/// A data table of the world. Tables are small and read with the project.
pub struct TableDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: TableDef,
    pub dirty: bool,
    /// Counts up with every change.
    pub revision: u32,
    steps: Snapshots<TableDef>,
}

impl TableDoc {
    pub fn new(name: String, path: AssetRef, mut def: TableDef) -> Self {
        def.repair();
        Self {
            name,
            path,
            def,
            dirty: false,
            revision: 0,
            steps: Snapshots::new(TABLE_UNDO),
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.steps.checkpoint(&self.def, coalesce);
    }

    pub fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        self.steps.depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.steps.depth().1 > 0
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        self.steps.depth()
    }

    pub fn undo(&mut self) {
        if self.steps.undo(&mut self.def) {
            self.touch();
        }
    }

    pub fn redo(&mut self) {
        if self.steps.redo(&mut self.def) {
            self.touch();
        }
    }

    /// The stamps of its steps, as [`Snapshots::stamps`] gives them.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        self.steps.stamps()
    }

    /// Takes back the steps from `mark` on for good.
    pub fn drop_after(&mut self, mark: u64) {
        if self.steps.drop_after(mark, &mut self.def) {
            self.touch();
        }
    }
}

/// A sound cue of the world, read with the project.
pub struct CueDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: CueDef,
    pub dirty: bool,
    /// Counts the changes, the recovery folder follows it.
    edits: u64,
    steps: Snapshots<CueDef>,
}

impl CueDoc {
    pub fn new(name: String, path: AssetRef, def: CueDef) -> Self {
        Self {
            name,
            path,
            def,
            dirty: false,
            edits: 0,
            steps: Snapshots::new(UI_UNDO),
        }
    }

    pub fn touch(&mut self) {
        self.dirty = true;
        self.edits += 1;
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.edits += 1;
        self.steps.checkpoint(&self.def, coalesce);
    }

    pub fn can_undo(&self) -> bool {
        self.steps.depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.steps.depth().1 > 0
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        self.steps.depth()
    }

    pub fn undo(&mut self) {
        if self.steps.undo(&mut self.def) {
            self.dirty = true;
        }
    }

    pub fn redo(&mut self) {
        if self.steps.redo(&mut self.def) {
            self.dirty = true;
        }
    }

    /// The stamps of its steps, as [`Snapshots::stamps`] gives them.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        self.steps.stamps()
    }

    /// Forgets the steps from `mark` on, answers the cue before them.
    pub fn forget_after(&mut self, mark: u64) -> Option<CueDef> {
        self.steps.forget_after(mark)
    }

    /// Takes back the steps from `mark` on for good.
    pub fn drop_after(&mut self, mark: u64) {
        if self.steps.drop_after(mark, &mut self.def) {
            self.touch();
        }
    }
}

/// A particle effect of the world, read with the project.
pub struct EffectDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: EffectDef,
    pub dirty: bool,
    /// Goes up with every change, the stage follows it.
    pub revision: u64,
    steps: Snapshots<EffectDef>,
}

impl EffectDoc {
    pub fn new(name: String, path: AssetRef, def: EffectDef) -> Self {
        Self {
            name,
            path,
            def,
            dirty: false,
            revision: 0,
            steps: Snapshots::new(UI_UNDO),
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.steps.checkpoint(&self.def, coalesce);
    }

    /// Marks the effect changed.
    pub fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        self.steps.depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.steps.depth().1 > 0
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        self.steps.depth()
    }

    pub fn undo(&mut self) {
        if self.steps.undo(&mut self.def) {
            self.touch();
        }
    }

    pub fn redo(&mut self) {
        if self.steps.redo(&mut self.def) {
            self.touch();
        }
    }

    /// The stamps of its steps, as [`Snapshots::stamps`] gives them.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        self.steps.stamps()
    }

    /// Takes back the steps from `mark` on for good.
    pub fn drop_after(&mut self, mark: u64) {
        if self.steps.drop_after(mark, &mut self.def) {
            self.touch();
        }
    }
}

/// A sprite sheet of the world, read with the project.
pub struct SheetDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: SpriteSheetDef,
    pub dirty: bool,
    /// Goes up with every change.
    pub revision: u64,
    steps: Snapshots<SpriteSheetDef>,
}

impl SheetDoc {
    pub fn new(name: String, path: AssetRef, def: SpriteSheetDef) -> Self {
        Self {
            name,
            path,
            def,
            dirty: false,
            revision: 0,
            steps: Snapshots::new(UI_UNDO),
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.steps.checkpoint(&self.def, coalesce);
    }

    /// Marks the sheet changed.
    pub fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        self.steps.depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.steps.depth().1 > 0
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        self.steps.depth()
    }

    pub fn undo(&mut self) {
        if self.steps.undo(&mut self.def) {
            self.touch();
        }
    }

    pub fn redo(&mut self) {
        if self.steps.redo(&mut self.def) {
            self.touch();
        }
    }

    /// The stamps of its steps, as [`Snapshots::stamps`] gives them.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        self.steps.stamps()
    }

    /// Takes back the steps from `mark` on for good.
    pub fn drop_after(&mut self, mark: u64) {
        if self.steps.drop_after(mark, &mut self.def) {
            self.touch();
        }
    }
}

/// A table of texts of the world, read with the project.
pub struct TextDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: TextDef,
    pub dirty: bool,
    /// Goes up with every change, the key index follows it.
    pub revision: u64,
    steps: Snapshots<TextDef>,
}

impl TextDoc {
    pub fn new(name: String, path: AssetRef, def: TextDef) -> Self {
        Self {
            name,
            path,
            def,
            dirty: false,
            revision: 0,
            steps: Snapshots::new(UI_UNDO),
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.steps.checkpoint(&self.def, coalesce);
    }

    /// Marks the texts changed.
    pub fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        self.steps.depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.steps.depth().1 > 0
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        self.steps.depth()
    }

    pub fn undo(&mut self) {
        if self.steps.undo(&mut self.def) {
            self.touch();
        }
    }

    pub fn redo(&mut self) {
        if self.steps.redo(&mut self.def) {
            self.touch();
        }
    }

    /// The stamps of its steps, as [`Snapshots::stamps`] gives them.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        self.steps.stamps()
    }

    /// Takes back the steps from `mark` on for good.
    pub fn drop_after(&mut self, mark: u64) {
        if self.steps.drop_after(mark, &mut self.def) {
            self.touch();
        }
    }
}

/// An interface of the world, read with the project.
pub struct UiDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: UiDef,
    pub dirty: bool,
    /// Counts up with every change.
    pub revision: u32,
    steps: Snapshots<UiDef>,
}

impl UiDoc {
    pub fn new(name: String, path: AssetRef, def: UiDef) -> Self {
        Self {
            name,
            path,
            def,
            dirty: false,
            revision: 0,
            steps: Snapshots::new(UI_UNDO),
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.steps.checkpoint(&self.def, coalesce);
    }

    pub fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        self.steps.depth().0 > 0
    }

    pub fn can_redo(&self) -> bool {
        self.steps.depth().1 > 0
    }

    /// How many steps can be taken back and brought back.
    pub fn depth(&self) -> (usize, usize) {
        self.steps.depth()
    }

    pub fn undo(&mut self) {
        if self.steps.undo(&mut self.def) {
            self.touch();
        }
    }

    pub fn redo(&mut self) {
        if self.steps.redo(&mut self.def) {
            self.touch();
        }
    }

    /// The stamps of its steps, as [`Snapshots::stamps`] gives them.
    pub fn stamps(&self) -> (&[u64], &[u64]) {
        self.steps.stamps()
    }

    /// Takes back the steps from `mark` on for good.
    pub fn drop_after(&mut self, mark: u64) {
        if self.steps.drop_after(mark, &mut self.def) {
            self.touch();
        }
    }
}

/// What the skeleton of a model means, a file next to it.
pub struct RigDoc {
    pub path: AssetRef,
    pub def: RigDef,
    pub dirty: bool,
    /// Every state it had since it was opened. Going back and changing it starts a branch.
    pub history: UndoTree<RigDef>,
}

impl RigDoc {
    pub fn new(path: AssetRef, def: RigDef) -> Self {
        let history = UndoTree::new(def.clone(), "Opened");
        Self {
            path,
            def,
            dirty: false,
            history,
        }
    }

    /// Makes the step the history went to the state of the rig.
    fn follow(&mut self) {
        let state = self.history.step(self.history.current()).state.clone();
        self.dirty |= state != self.def;
        self.def = state;
    }

    pub fn undo(&mut self) {
        if self.history.undo().is_some() {
            self.follow();
        }
    }

    pub fn redo(&mut self) {
        if self.history.redo().is_some() {
            self.follow();
        }
    }

    pub fn jump(&mut self, step: usize) {
        if self.history.jump(step).is_some() {
            self.follow();
        }
    }
}

/// A graph that was opened, with steps back of its own: each one is the whole graph.
pub struct GraphDoc<D> {
    pub path: AssetRef,
    pub def: D,
    pub dirty: bool,
    /// Counts up with every change, a preview that runs starts over by it.
    pub revision: u32,
    /// Its file was deleted. It is not listed, opened or saved any more.
    pub gone: bool,
    undo: Vec<D>,
    redo: Vec<D>,
    edited: Option<Instant>,
}

/// An animator that was opened.
pub type AnimatorDoc = GraphDoc<AnimatorDef>;

/// A behavior tree that was opened.
pub type BehaviorDoc = GraphDoc<BehaviorDef>;

impl<D: Clone + PartialEq> GraphDoc<D> {
    pub fn new(path: AssetRef, def: D) -> Self {
        Self {
            path,
            def,
            dirty: false,
            revision: 0,
            gone: false,
            undo: Vec::new(),
            redo: Vec::new(),
            edited: None,
        }
    }

    /// Whether this is the document of the file at `path`.
    pub fn is(&self, path: &str) -> bool {
        !self.gone && self.path.as_str() == path
    }

    /// Puts a document that was read or made into the list, in the place of one whose file
    /// was deleted when there is one. Gives back where it is.
    pub fn place(list: &mut Vec<Self>, doc: Self) -> usize {
        match list
            .iter()
            .position(|other| other.gone && other.path == doc.path)
        {
            Some(index) => {
                list[index] = doc;
                index
            }
            None => {
                list.push(doc);
                list.len() - 1
            }
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        let now = Instant::now();
        let joins = coalesce
            && self
                .edited
                .is_some_and(|edited| now.duration_since(edited) < crate::history::COALESCE_WINDOW);
        // a change that stands for itself is not joined by what follows it
        self.edited = coalesce.then_some(now);
        if joins && !self.undo.is_empty() {
            return;
        }
        self.undo.push(self.def.clone());
        if self.undo.len() > ANIMATOR_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Drops the newest checkpoint when nothing changed after it.
    pub fn settle(&mut self) -> bool {
        let changed = self.undo.last().is_none_or(|last| *last != self.def);
        if changed {
            self.dirty = true;
            self.revision += 1;
        } else {
            self.undo.pop();
        }
        changed
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(before) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.def, before));
            self.edited = None;
            self.dirty = true;
            self.revision += 1;
        }
    }

    pub fn redo(&mut self) {
        if let Some(after) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.def, after));
            self.edited = None;
            self.dirty = true;
            self.revision += 1;
        }
    }
}

/// Keys of a clip, what a copy of it costs.
fn clip_keys(def: &AnimClipDef) -> usize {
    def.tracks
        .iter()
        .map(|track| mge_anim::key_times(track).len() * 3)
        .sum::<usize>()
        + 1
}

impl ClipDoc {
    pub fn new(path: AssetRef, def: AnimClipDef, dirty: bool) -> Self {
        Self {
            path,
            def,
            dirty,
            revision: 0,
            disk: Disk::Same,
            stamp: None,
            undo: Vec::new(),
            redo: Vec::new(),
            edited: None,
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        let now = Instant::now();
        let joins = coalesce
            && self
                .edited
                .is_some_and(|edited| now.duration_since(edited) < crate::history::COALESCE_WINDOW);
        self.edited = Some(now);
        if joins && !self.undo.is_empty() {
            return;
        }
        self.undo.push(self.def.clone());
        let mut held: usize = self.undo.iter().map(clip_keys).sum();
        while self.undo.len() > 1 && (self.undo.len() > CLIP_UNDO || held > CLIP_UNDO_KEYS) {
            held -= clip_keys(&self.undo.remove(0));
        }
        self.redo.clear();
    }

    /// Drops the newest checkpoint when nothing changed after it.
    pub fn settle(&mut self) -> bool {
        let changed = self.undo.last().is_none_or(|last| *last != self.def);
        if changed {
            self.dirty = true;
            self.revision += 1;
        } else {
            self.undo.pop();
        }
        changed
    }

    /// Counts a change that is not a step of its own, like one while dragging.
    pub fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(before) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.def, before));
            self.edited = None;
            self.touch();
        }
    }

    pub fn redo(&mut self) {
        if let Some(after) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.def, after));
            self.edited = None;
            self.touch();
        }
    }
}

/// The collision shapes of a model, a file next to it.
pub struct ColliderDoc {
    pub path: AssetRef,
    pub def: ColliderAssetDef,
    pub dirty: bool,
    /// Outline of every baked shape, in the space of the model.
    pub wires: Vec<Vec<[Vec3; 2]>>,
    /// Changes whenever the outlines do, no two outlines share one.
    pub stamp: u64,
    /// Set when the rules changed and the shapes have to be generated again.
    pub stale: Option<Instant>,
    /// Parts the last bake gave no shapes for.
    pub warnings: Vec<String>,
    /// Counts the changes, the recovery folder follows it.
    edits: u64,
    undo: Vec<ColliderAssetDef>,
    redo: Vec<ColliderAssetDef>,
    edited: Option<Instant>,
}

impl ColliderDoc {
    pub fn new(path: AssetRef, def: ColliderAssetDef, dirty: bool) -> Self {
        let mut doc = Self {
            path,
            def,
            dirty,
            wires: Vec::new(),
            stamp: 0,
            stale: None,
            warnings: Vec::new(),
            edits: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            edited: None,
        };
        doc.rewire();
        doc
    }

    /// Draws the outlines again after the baked shapes changed.
    pub fn rewire(&mut self) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.stamp = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.wires = self
            .def
            .baked
            .iter()
            .map(mge_collider::shape_edges)
            .collect();
    }

    /// Brings the baked copies of the hand placed shapes up to date.
    pub fn refresh_manual(&mut self) {
        let manual = |shape: &mge_format::BakedShape| {
            matches!(shape.origin, mge_format::ShapeOrigin::Manual(_))
        };
        self.def.baked.retain(|shape| !manual(shape));
        self.wires.truncate(self.def.baked.len());
        for (index, shape) in self.def.manual.iter().enumerate() {
            let shape = mge_format::BakedShape {
                origin: mge_format::ShapeOrigin::Manual(index as u32),
                pose: TransformDef {
                    scale: Vec3::ONE,
                    ..shape.pose
                },
                geometry: shape.geometry.clone(),
                bone: shape.bone.clone(),
            };
            self.wires.push(mge_collider::shape_edges(&shape));
            self.def.baked.push(shape);
        }
    }

    /// The rules without the shapes they give, those are generated again.
    fn snapshot(&self) -> ColliderAssetDef {
        ColliderAssetDef {
            baked: Vec::new(),
            ..self.def.clone()
        }
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        self.edits += 1;
        let now = Instant::now();
        let joins = coalesce
            && self
                .edited
                .is_some_and(|edited| now.duration_since(edited) < crate::history::COALESCE_WINDOW);
        self.edited = Some(now);
        if joins && !self.undo.is_empty() {
            return;
        }
        self.undo.push(self.snapshot());
        if self.undo.len() > COLLIDER_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Drops the newest checkpoint when nothing changed after it.
    pub fn settle(&mut self) -> bool {
        let changed = self.undo.last().is_none_or(|last| *last != self.snapshot());
        if changed {
            self.dirty = true;
        } else {
            self.undo.pop();
        }
        changed
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(before) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(before);
        }
    }

    pub fn redo(&mut self) {
        if let Some(after) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(after);
        }
    }

    fn restore(&mut self, rules: ColliderAssetDef) {
        let baked = std::mem::take(&mut self.def.baked);
        self.def = ColliderAssetDef { baked, ..rules };
        self.refresh_manual();
        self.edited = None;
        self.dirty = true;
        self.stale = Some(Instant::now());
    }
}

pub(crate) const LOD_EXTENSION: &str = ".lod.ron";
pub(crate) const LOD_MESH_EXTENSION: &str = ".lodmesh.bin";
pub(crate) const RIG_EXTENSION: &str = ".rig.ron";

/// The detail levels of a model, a file next to it.
pub struct LodDoc {
    pub path: AssetRef,
    pub def: LodAssetDef,
    /// Generated geometry of the levels, kept in a file of its own.
    pub meshes: LodMeshesDef,
    pub dirty: bool,
    /// Set when the levels changed and their geometry has to be generated again.
    pub stale: Option<Instant>,
    /// Counts up with every change, so the preview knows when to follow.
    pub revision: u64,
    /// A new file gets its first levels once the size of the model is known.
    pub seed: bool,
    undo: Vec<LodAssetDef>,
    redo: Vec<LodAssetDef>,
    edited: Option<Instant>,
}

impl LodDoc {
    pub fn new(path: AssetRef, def: LodAssetDef, meshes: LodMeshesDef, dirty: bool) -> Self {
        let mut doc = Self {
            path,
            def,
            meshes,
            dirty,
            stale: None,
            revision: 0,
            seed: false,
            undo: Vec::new(),
            redo: Vec::new(),
            edited: None,
        };
        if !doc.fresh() {
            doc.stale = Some(Instant::now());
        }
        doc
    }

    /// Whether the generated geometry belongs to the levels as they are.
    pub fn fresh(&self) -> bool {
        !self.def.has_generated()
            || (self.meshes.levels.len() == self.def.levels.len()
                && self.meshes.source_stamp == self.def.source_stamp)
    }

    /// Triangles of a generated level, counted from the first one after the original.
    pub fn triangles(&self, level: usize) -> Option<usize> {
        let parts = self.meshes.levels.get(level)?;
        Some(parts.iter().map(LodPartMesh::triangles).sum())
    }

    /// Remembers the state before a change. Changes in quick succession
    /// form one undo step when `coalesce` is set.
    pub fn checkpoint(&mut self, coalesce: bool) {
        let now = Instant::now();
        let joins = coalesce
            && self
                .edited
                .is_some_and(|edited| now.duration_since(edited) < crate::history::COALESCE_WINDOW);
        self.edited = Some(now);
        if joins && !self.undo.is_empty() {
            return;
        }
        self.undo.push(self.def.clone());
        if self.undo.len() > COLLIDER_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Drops the newest checkpoint when nothing changed after it.
    pub fn settle(&mut self) -> bool {
        let Some(before) = self.undo.last() else {
            return false;
        };
        if *before == self.def {
            self.undo.pop();
            return false;
        }
        let before = before.clone();
        self.changed_from(&before);
        true
    }

    /// Geometry only has to be made again when what it is made from changed.
    fn changed_from(&mut self, before: &LodAssetDef) {
        let sources = |def: &LodAssetDef| -> Vec<LodSource> {
            def.levels
                .iter()
                .map(|level| level.source.clone())
                .collect()
        };
        if sources(before) != sources(&self.def) {
            self.stale = Some(Instant::now());
        }
        self.dirty = true;
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(before) = self.undo.pop() {
            self.redo.push(self.def.clone());
            self.restore(before);
        }
    }

    pub fn redo(&mut self) {
        if let Some(after) = self.redo.pop() {
            self.undo.push(self.def.clone());
            self.restore(after);
        }
    }

    fn restore(&mut self, def: LodAssetDef) {
        let before = std::mem::replace(&mut self.def, def);
        // the stamp says what the geometry was made from, it is not part of a step
        self.def.source_stamp = before.source_stamp;
        self.edited = None;
        self.changed_from(&before);
    }
}

/// What each map and prefab names, by the revision it was counted at.
#[derive(Default)]
pub struct Usage {
    docs: HashMap<u64, HashMap<String, u32>>,
}

/// Every text between quotes in a document, to ask whether it names a file.
fn strings_of(text: &str) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        rest = &rest[start + 1..];
        let mut end = None;
        let mut escaped = false;
        for (at, letter) in rest.char_indices() {
            match letter {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => {
                    end = Some(at);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        found.insert(rest[..end].to_owned());
        rest = &rest[end + 1..];
    }
    found
}

/// Source of revisions, no two states of any document share one.
static REVISION: AtomicU64 = AtomicU64::new(1);

fn next_revision() -> u64 {
    REVISION.fetch_add(1, Ordering::Relaxed)
}

/// An open map. Prefabs use it too, with their entities in a map of their own.
pub struct MapDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: MapDef,
    pub history: History,
    pub dirty: bool,
    /// Tiles of the terrain, `def.terrain` only lists them.
    pub field: TerrainField,
    /// Tiles whose file is out of date, removed ones included.
    pub dirty_tiles: HashSet<IVec2>,
    /// Changes with every edit of `def`, caches compare it.
    revision: u64,
    /// Where each entity is in `def.entities`, built when first asked.
    index: OnceLock<HashMap<EntityId, usize>>,
    /// Set for a prefab that is a variant of another, `def` holds it whole.
    pub variant: Option<Variant>,
}

/// What a variant is made of besides its entities.
#[derive(Debug, Clone)]
pub struct Variant {
    pub base: AssetRef,
    /// The base as the variant last saw it, what the variant changes is
    /// written against it.
    seen: Vec<EntityDef>,
    /// Overrides of a variant whose base could not be read, kept as they are.
    lost: Option<Vec<mge_format::PrefabOverride>>,
}

impl MapDoc {
    fn new(name: String, path: AssetRef, def: MapDef, dirty: bool) -> Self {
        Self {
            name,
            path,
            def,
            history: History::default(),
            dirty,
            field: TerrainField::default(),
            dirty_tiles: HashSet::new(),
            revision: next_revision(),
            index: OnceLock::new(),
            variant: None,
        }
    }

    /// The file of a prefab, a variant holds what it changes in its base.
    pub fn prefab_def(&self) -> PrefabDef {
        let Some(variant) = &self.variant else {
            return PrefabDef {
                entities: self.def.entities.clone(),
                ..Default::default()
            };
        };
        if let Some(lost) = &variant.lost {
            return PrefabDef {
                base: Some(variant.base.clone()),
                overrides: lost.clone(),
                entities: self.def.entities.clone(),
            };
        }
        let (overrides, entities) = mge_runtime::variant_diff(&variant.seen, &self.def.entities);
        PrefabDef {
            base: Some(variant.base.clone()),
            overrides,
            entities,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Says that `def` changed, call it after every edit.
    pub fn touch(&mut self) {
        self.revision = next_revision();
        self.index = OnceLock::new();
    }

    /// Place of an entity in `def.entities`.
    pub fn position(&self, id: EntityId) -> Option<usize> {
        let entities = &self.def.entities;
        let index = self.index.get_or_init(|| {
            entities
                .iter()
                .enumerate()
                .map(|(index, entity)| (entity.id, index))
                .collect()
        });
        match index.get(&id) {
            Some(&at) if entities.get(at).is_some_and(|entity| entity.id == id) => Some(at),
            // an edit that did not touch the document, search instead of trusting it
            _ => entities.iter().position(|entity| entity.id == id),
        }
    }

    pub fn entity(&self, id: EntityId) -> Option<&EntityDef> {
        self.position(id).map(|at| &self.def.entities[at])
    }

    /// Lists the tiles of the field in the document after the terrain changed.
    pub fn settle_terrain(&mut self, touched: &[IVec2]) {
        self.dirty_tiles.extend(touched);
        let Some(terrain) = &mut self.def.terrain else {
            return;
        };
        self.field.tile_size = terrain.tile_size;
        self.field.cells = terrain.cells;
        terrain.tiles = self
            .field
            .coords()
            .into_iter()
            .map(|coord| TerrainTileRef {
                coord,
                path: TerrainDef::tile_path(&self.name, coord),
            })
            .collect();
    }
}

pub struct MaterialDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: MaterialDef,
    /// Time of the last edit that is not on disk yet.
    pub edited: Option<Instant>,
}

pub struct Project {
    /// Folder all references are relative to.
    pub root: PathBuf,
    /// File name of the manifest inside `root`.
    pub world_file: String,
    pub world: WorldDef,
    pub maps: Vec<MapDoc>,
    pub prefabs: Vec<MapDoc>,
    pub materials: Vec<MaterialDoc>,
    /// Collider files found below `assets`.
    pub colliders: Vec<ColliderDoc>,
    /// Detail level files found below `assets`.
    pub lods: Vec<LodDoc>,
    /// The data tables the world lists.
    pub tables: Vec<TableDoc>,
    /// The interfaces the world lists.
    pub interfaces: Vec<UiDoc>,
    /// The sound cues the world lists.
    pub cues: Vec<CueDoc>,
    /// The particle effects the world lists.
    pub effects: Vec<EffectDoc>,
    /// The sprite sheets the world lists.
    pub sheets: Vec<SheetDoc>,
    /// The tables of texts the world lists.
    pub texts: Vec<TextDoc>,
    /// Animation clips that were opened.
    pub clips: Vec<ClipDoc>,
    /// Animators that were opened.
    pub animators: Vec<AnimatorDoc>,
    /// Behavior trees that were opened.
    pub behaviors: Vec<BehaviorDoc>,
    /// Rigs of the models that were animated.
    pub rigs: Vec<RigDoc>,
    /// Files below `assets`, relative to `root`.
    pub assets: Vec<String>,
    /// The same files by kind, the pickers read them every frame.
    pub kinds: AssetKinds,
    /// The components of the game, as it wrote them. None until it did.
    pub schema: Option<SchemaDef>,
    /// Size and time of the files as the last scan saw them.
    pub meta: HashMap<String, FileMeta>,
    /// A scan a thread is working on.
    /// The texts each map and prefab holds, by revision. Filled when a file is deleted.
    quoted: HashMap<u64, HashSet<String>>,
    scan: Option<Job<Scan>>,
    /// Whether the files changed since that scan began.
    rescan: bool,
    /// A save a thread is writing, with what it was handed.
    saving: Option<(Job<Saved>, Vec<Key>)>,
    /// Whether another save was asked for while that one ran.
    save_again: bool,
    /// What went wrong with a save nobody was waiting for.
    pub save_failed: Option<String>,
    /// Changes whenever the files, materials or prefabs of the project did.
    pub revision: u64,
    pub world_dirty: bool,
    /// Documents something else wrote while the editor held unsaved changes of them.
    /// A save leaves them out until one of the two is chosen.
    pub outside: Vec<(save::Kind, String)>,
    /// How the files of the documents looked when the editor last read or wrote them.
    seen: HashMap<String, FileStamp>,
    /// Where deleted files go while a delete that can be undone runs.
    trash: Option<PathBuf>,
}

impl Project {
    /// Opens the project in `path`, a folder or a world file. An empty or
    /// missing folder becomes a new project.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, &mut |_, _| {})
    }

    /// Like `open`, `report` is told how far the reading is and what is read.
    pub fn open_with(path: &Path, report: &mut dyn FnMut(f32, &str)) -> Result<Self> {
        let (root, world_file) = if path.is_file() {
            let root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            (root, Some(file.into_owned()))
        } else {
            fs::create_dir_all(path)?;
            (path.to_path_buf(), find_world_file(path)?)
        };
        let root = root.canonicalize()?;
        clear_temps(&root);
        match world_file {
            Some(world_file) => Self::load(root, world_file, report),
            None => Self::create(root),
        }
    }

    /// Whether `path` is a folder with a world manifest.
    pub fn is_project(path: &Path) -> bool {
        path.is_dir() && matches!(find_world_file(path), Ok(Some(_)))
    }

    fn load(root: PathBuf, world_file: String, report: &mut dyn FnMut(f32, &str)) -> Result<Self> {
        /// Tiles read between two reports.
        const TILE_BLOCK: usize = 16;
        let world = WorldDef::decode(&fs::read(root.join(&world_file))?)?;
        let mut maps = Vec::new();
        // the maps with their tiles are nearly all there is to read
        let share = 0.9 / world.maps.len().max(1) as f32;
        for (index, map) in world.maps.iter().enumerate() {
            let label = format!("Reading {}", map.name);
            let start = index as f32 * share;
            report(start, &label);
            let doc = read_map(&root, map, &mut |at, total| {
                if at % TILE_BLOCK == 0 {
                    report(start + share * at as f32 / total.max(1) as f32, &label);
                }
            })?;
            maps.push(doc);
        }
        report(0.9, "Reading prefabs and materials");
        let mut prefabs = Vec::new();
        for prefab in &world.prefabs {
            prefabs.push(read_prefab(&root, prefab)?);
        }
        let mut materials = Vec::new();
        for material in &world.materials {
            materials.push(read_material(&root, material)?);
        }
        let mut tables = Vec::new();
        for table in &world.documents {
            if !is_table(table.path.as_str()) {
                continue;
            }
            let def = TableDef::decode(&fs::read(root.join(table.path.as_str()))?)?;
            tables.push(TableDoc::new(table.name.clone(), table.path.clone(), def));
        }
        let mut interfaces = Vec::new();
        for entry in &world.documents {
            if !is_ui(entry.path.as_str()) {
                continue;
            }
            let def = UiDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
            interfaces.push(UiDoc::new(entry.name.clone(), entry.path.clone(), def));
        }
        let mut cues = Vec::new();
        for entry in &world.documents {
            if !is_cue(entry.path.as_str()) {
                continue;
            }
            let def = CueDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
            cues.push(CueDoc::new(entry.name.clone(), entry.path.clone(), def));
        }
        let mut effects = Vec::new();
        for entry in &world.documents {
            if !is_effect(entry.path.as_str()) {
                continue;
            }
            let def = EffectDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
            effects.push(EffectDoc::new(entry.name.clone(), entry.path.clone(), def));
        }
        let mut sheets = Vec::new();
        for entry in &world.documents {
            if !is_sheet(entry.path.as_str()) {
                continue;
            }
            let def = SpriteSheetDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
            sheets.push(SheetDoc::new(entry.name.clone(), entry.path.clone(), def));
        }
        let mut texts = Vec::new();
        for entry in &world.documents {
            if !is_text(entry.path.as_str()) {
                continue;
            }
            let def = TextDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
            texts.push(TextDoc::new(entry.name.clone(), entry.path.clone(), def));
        }
        let mut project = Self {
            root,
            world_file,
            world,
            maps,
            prefabs,
            materials,
            colliders: Vec::new(),
            lods: Vec::new(),
            tables,
            interfaces,
            cues,
            effects,
            sheets,
            texts,
            clips: Vec::new(),
            animators: Vec::new(),
            behaviors: Vec::new(),
            rigs: Vec::new(),
            assets: Vec::new(),
            kinds: AssetKinds::default(),
            schema: None,
            meta: HashMap::new(),
            quoted: HashMap::new(),
            scan: None,
            rescan: false,
            saving: None,
            save_again: false,
            save_failed: None,
            revision: next_revision(),
            world_dirty: false,
            outside: Vec::new(),
            seen: HashMap::new(),
            trash: None,
        };
        if project.maps.is_empty() {
            project.add_map(MapKind::D3);
        }
        let _ = project.reload_schema();
        report(0.95, "Reading assets");
        project.scan_assets();
        // how the files look now, later changes come from something else
        project.check_disk();
        trash::clear_trash(&project.root);
        Ok(project)
    }

    /// Reads the components the game wrote to the project folder.
    /// Returns how many there are.
    pub fn reload_schema(&mut self) -> std::result::Result<usize, String> {
        let file = self.root.join(SchemaDef::FILE);
        let text = fs::read_to_string(&file).map_err(|error| error.to_string())?;
        let schema = SchemaDef::from_ron(&text).map_err(|error| error.to_string())?;
        let count = schema.components.len();
        self.schema = Some(schema);
        Ok(count)
    }

    fn create(root: PathBuf) -> Result<Self> {
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "world".to_owned());
        for dir in ["assets", "maps", "prefabs", "materials"] {
            fs::create_dir_all(root.join(dir))?;
        }
        let mut project = Self {
            world_file: format!("{name}{WORLD_EXTENSION}"),
            world: WorldDef {
                name,
                collision_layers: vec!["default".to_owned()],
                ..Default::default()
            },
            root,
            maps: Vec::new(),
            prefabs: Vec::new(),
            materials: Vec::new(),
            colliders: Vec::new(),
            lods: Vec::new(),
            tables: Vec::new(),
            interfaces: Vec::new(),
            cues: Vec::new(),
            effects: Vec::new(),
            sheets: Vec::new(),
            texts: Vec::new(),
            clips: Vec::new(),
            animators: Vec::new(),
            behaviors: Vec::new(),
            rigs: Vec::new(),
            assets: Vec::new(),
            kinds: AssetKinds::default(),
            schema: None,
            meta: HashMap::new(),
            quoted: HashMap::new(),
            scan: None,
            rescan: false,
            saving: None,
            save_again: false,
            save_failed: None,
            revision: next_revision(),
            world_dirty: true,
            outside: Vec::new(),
            seen: HashMap::new(),
            trash: None,
        };
        project.add_map(MapKind::D3);
        project.save()?;
        Ok(project)
    }

    /// Adds an empty map with a free name and returns its index.
    pub fn add_map(&mut self, kind: MapKind) -> usize {
        let name = (1..)
            .map(|n| format!("map_{n}"))
            .find(|name| self.maps.iter().all(|map| &map.name != name))
            .expect("a free map name always exists");
        let path = AssetRef::new(format!("maps/{name}.map.ron"));
        let mut def = MapDef {
            kind,
            ..Default::default()
        };
        if kind == MapKind::D3 {
            def.entities.push(default_sun());
        }
        self.world.maps.push(NamedRef {
            name: name.clone(),
            path: path.clone(),
        });
        if self.world.default_map.is_none() {
            self.world.default_map = Some(name.clone());
        }
        self.world_dirty = true;
        self.maps.push(MapDoc::new(name, path, def, true));
        self.touch();
        self.maps.len() - 1
    }

    /// Renames a map together with its file.
    pub fn rename_map(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.maps.iter().any(|map| map.name == name) {
            return Err(format!("a map named {name} already exists").into());
        }
        let path = AssetRef::new(format!("maps/{name}.map.ron"));
        let map = &mut self.maps[index];
        let old_file = self.root.join(map.path.as_str());
        if old_file.exists() {
            let new_file = self.root.join(path.as_str());
            if let Some(parent) = new_file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(old_file, new_file)?;
        }
        let old_name = std::mem::replace(&mut map.name, name.to_owned());
        map.path = path.clone();
        self.revision = next_revision();
        // tiles are named after their map
        let tiles = map.field.coords();
        for coord in &tiles {
            let old_tile = self
                .root
                .join(TerrainDef::tile_path(&old_name, *coord).as_str());
            if old_tile.exists() {
                let new_tile = self.root.join(TerrainDef::tile_path(name, *coord).as_str());
                fs::rename(old_tile, new_tile)?;
            }
        }
        if !tiles.is_empty() {
            // the document on disk still lists the old files
            map.settle_terrain(&[]);
            map.dirty = true;
            self.save_map(index)?;
        }
        self.world.maps[index] = NamedRef {
            name: name.to_owned(),
            path,
        };
        if self.world.default_map.as_deref() == Some(old_name.as_str()) {
            self.world.default_map = Some(name.to_owned());
        }
        // the manifest must not point at the old file
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.world_dirty = false;
        Ok(())
    }

    /// Removes a map and its file. The last map of a world stays.
    pub fn remove_map(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        if self.maps.len() < 2 {
            return Err("a world needs at least one map".into());
        }
        let map = self.maps.remove(index);
        self.touch();
        self.world.maps.remove(index);
        // written below, a file that cannot be removed leaves it for the save
        self.world_dirty = true;
        if self.world.default_map.as_deref() == Some(map.name.as_str()) {
            self.world.default_map = self.maps.first().map(|map| map.name.clone());
        }
        let file = self.root.join(map.path.as_str());
        if file.exists() {
            self.discard(&file)?;
        }
        for coord in map.field.coords().into_iter().chain(map.dirty_tiles) {
            let tile = self
                .root
                .join(TerrainDef::tile_path(&map.name, coord).as_str());
            if tile.exists() {
                self.discard(&tile)?;
            }
        }
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.world_dirty = false;
        Ok(())
    }

    /// Writes a map and the tiles of its terrain if they changed.
    fn save_map(&mut self, index: usize) -> Result<()> {
        let map = &mut self.maps[index];
        let file = |coord: IVec2| {
            self.root
                .join(TerrainDef::tile_path(&map.name, coord).as_str())
        };
        // tiles first, the document must never list a file that is not there
        for coord in &map.dirty_tiles {
            if let Some(tile) = map.field.tile(*coord) {
                write(&file(*coord), tile.to_bytes()?)?;
            }
        }
        if map.dirty {
            write(&self.root.join(map.path.as_str()), map.def.to_ron()?)?;
            map.dirty = false;
        }
        for coord in &map.dirty_tiles {
            let file = file(*coord);
            if map.field.tile(*coord).is_none() && file.exists() {
                fs::remove_file(file)?;
            }
        }
        map.dirty_tiles.clear();
        Ok(())
    }

    /// Adds a prefab with a free name, writes it and returns its index.
    pub fn add_prefab(&mut self, entities: Vec<EntityDef>) -> Result<usize> {
        self.settle_save();
        let name = (1..)
            .map(|n| format!("prefab_{n}"))
            .find(|name| self.prefabs.iter().all(|prefab| &prefab.name != name))
            .expect("a free prefab name always exists");
        let path = AssetRef::new(format!("prefabs/{name}.prefab.ron"));
        let def = PrefabDef {
            entities,
            ..Default::default()
        };
        write(&self.root.join(path.as_str()), &def.to_ron()?)?;
        self.world.prefabs.push(NamedRef {
            name: name.clone(),
            path: path.clone(),
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        let def = MapDef {
            entities: def.entities,
            ..Default::default()
        };
        self.prefabs.push(MapDoc::new(name, path, def, false));
        self.touch();
        Ok(self.prefabs.len() - 1)
    }

    /// The whole entities of the prefab in `file`, as the editor holds it.
    fn base_entities(&self, file: &AssetRef) -> Result<Vec<EntityDef>> {
        match self.prefabs.iter().find(|doc| doc.path == *file) {
            Some(doc) => Ok(doc.def.entities.clone()),
            None => resolve_base(&self.root, file, 0),
        }
    }

    /// A new prefab that is `base` with changes of its own.
    pub fn add_variant(&mut self, base: usize) -> Result<usize> {
        let entities = self.prefabs[base].def.entities.clone();
        let path = self.prefabs[base].path.clone();
        let stem = format!("{}_variant", self.prefabs[base].name);
        let index = self.add_prefab(entities.clone())?;
        let name = (1..)
            .map(|n| {
                if n == 1 {
                    stem.clone()
                } else {
                    format!("{stem}_{n}")
                }
            })
            .find(|name| self.prefabs.iter().all(|prefab| &prefab.name != name))
            .expect("a free prefab name always exists");
        let doc = &mut self.prefabs[index];
        doc.variant = Some(Variant {
            base: path,
            seen: entities,
            lost: None,
        });
        doc.dirty = true;
        self.rename_prefab(index, &name)?;
        self.write_prefab(index)?;
        Ok(index)
    }

    /// Whether the prefab in `from` holds `to` or is made from it, through
    /// instances and bases at any depth.
    pub fn prefab_reaches(&self, from: &AssetRef, to: &AssetRef) -> bool {
        let mut seen = HashSet::new();
        let mut pending = vec![from.clone()];
        while let Some(path) = pending.pop() {
            if path == *to {
                return true;
            }
            if !seen.insert(path.clone()) {
                continue;
            }
            let Some(doc) = self.prefabs.iter().find(|doc| doc.path == path) else {
                continue;
            };
            pending.extend(doc.variant.as_ref().map(|variant| variant.base.clone()));
            for entity in &doc.def.entities {
                for component in &entity.components {
                    if let ComponentDef::PrefabInstance(instance) = component {
                        pending.push(instance.prefab.clone());
                    }
                }
            }
        }
        false
    }

    /// Variants follow what changed in their bases, what they change themselves stays.
    pub fn sync_variants(&mut self) {
        for _ in 0..MOST_BASES {
            let mut changed = false;
            for index in 0..self.prefabs.len() {
                let Some(variant) = &self.prefabs[index].variant else {
                    continue;
                };
                if variant.lost.is_some() {
                    continue;
                }
                let base = (self.prefabs.iter()).find(|doc| doc.path == variant.base);
                let Some(now) = base.map(|doc| doc.def.entities.clone()) else {
                    continue;
                };
                if now == variant.seen {
                    continue;
                }
                let doc = &mut self.prefabs[index];
                let def = doc.prefab_def();
                let whole = PrefabDef {
                    entities: now.clone(),
                    ..Default::default()
                };
                doc.def.entities = mge_runtime::variant_entities(&[&def, &whole]).into_owned();
                if let Some(variant) = &mut doc.variant {
                    variant.seen = now;
                }
                doc.touch();
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }

    /// Writes a prefab if it has unsaved changes.
    pub fn write_prefab(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let prefab = &mut self.prefabs[index];
        if prefab.dirty {
            let def = prefab.prefab_def();
            write(&self.root.join(prefab.path.as_str()), &def.to_ron()?)?;
            prefab.dirty = false;
        }
        Ok(())
    }

    /// Adds a material with a free name, writes it and returns its index.
    pub fn add_material(&mut self, def: MaterialDef) -> Result<usize> {
        let name = (1..)
            .map(|n| format!("material_{n}"))
            .find(|name| self.materials.iter().all(|material| &material.name != name))
            .expect("a free material name always exists");
        self.add_material_named(name, def)
    }

    /// The name has to be free.
    pub fn add_material_named(&mut self, name: String, def: MaterialDef) -> Result<usize> {
        self.settle_save();
        let path = AssetRef::new(format!("materials/{name}.mat.ron"));
        write(&self.root.join(path.as_str()), &def.to_ron()?)?;
        self.world.materials.push(NamedRef {
            name: name.clone(),
            path: path.clone(),
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.materials.push(MaterialDoc {
            name,
            path,
            def,
            edited: None,
        });
        self.touch();
        Ok(self.materials.len() - 1)
    }

    /// Place of the table called `name`.
    pub fn table(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|table| table.name == name)
    }

    /// Adds a table with one text column, writes it and returns its index.
    pub fn add_table(&mut self, name: &str) -> Result<usize> {
        let def = TableDef {
            columns: vec![ColumnDef {
                name: "name".to_owned(),
                kind: ColumnKind::String,
                doc: String::new(),
            }],
            ..Default::default()
        };
        self.add_table_with(name, def)
    }

    /// A name no table has yet, `base` or `base` with a number.
    pub fn free_table_name(&self, base: &str) -> String {
        std::iter::once(base.to_owned())
            .chain((2..).map(|n| format!("{base}_{n}")))
            .find(|name| self.table(name).is_none())
            .expect("a free table name always exists")
    }

    pub fn add_table_with(&mut self, name: &str, def: TableDef) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        if self.table(name).is_some() {
            return Err(format!("a table called {name} already exists").into());
        }
        let path = AssetRef::new(format!("tables/{name}{TABLE_EXTENSION}"));
        let doc = TableDoc::new(name.to_owned(), path.clone(), def);
        write(&self.root.join(path.as_str()), &doc.def.to_ron()?)?;
        self.world.documents.push(NamedRef {
            name: name.to_owned(),
            path,
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.tables.push(doc);
        self.touch();
        Ok(self.tables.len() - 1)
    }

    /// Deletes a table. Columns of other tables that point at it stay and
    /// show up as problems.
    pub fn remove_table(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let table = self.tables.remove(index);
        self.world
            .documents
            .retain(|entry| entry.path != table.path);
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.touch();
        self.remove_file(&table.path)
    }

    /// Renames a table and its file, the columns pointing at it follow.
    pub fn rename_table(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        let old_name = self.tables[index].name.clone();
        if old_name == name {
            return Ok(());
        }
        if self.table(name).is_some() {
            return Err(format!("a table called {name} already exists").into());
        }
        let old = self.tables[index].path.clone();
        let new = AssetRef::new(format!("tables/{name}{TABLE_EXTENSION}"));
        self.move_file(&old, &new)?;
        for entry in &mut self.world.documents {
            if entry.path == old {
                entry.name = name.to_owned();
                entry.path = new.clone();
            }
        }
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.tables[index].name = name.to_owned();
        self.tables[index].path = new;
        for doc in &mut self.tables {
            let mut changed = false;
            for column in &mut doc.def.columns {
                changed |= column.kind.retarget(&old_name, name);
            }
            if changed {
                doc.touch();
            }
        }
        self.touch();
        Ok(())
    }

    /// Place of the sound cue called `name`.
    pub fn cue(&self, name: &str) -> Option<usize> {
        self.cues.iter().position(|doc| doc.name == name)
    }

    /// Adds a bus to the world that plays into the effects, and says where it is.
    pub fn add_bus(&mut self) -> usize {
        let buses = &mut self.world.audio.buses;
        let taken = |name: &str| buses.iter().any(|bus| bus.name == name);
        let mut name = "bus".to_owned();
        let mut number = 2;
        while taken(&name) {
            name = format!("bus {number}");
            number += 1;
        }
        buses.push(mge_format::AudioBusDef {
            name,
            ..Default::default()
        });
        self.world_dirty = true;
        self.world.audio.buses.len() - 1
    }

    /// Renames a bus of the world. The cues on it and the buses that play into it follow.
    pub fn rename_bus(&mut self, at: usize, name: &str) -> Result<()> {
        let name = name.trim();
        let old = self.world.audio.buses[at].name.clone();
        if name == old {
            return Ok(());
        }
        let mut tried = self.world.audio.clone();
        tried.buses[at].name = name.to_owned();
        let from = mge_format::AudioBus::Named(old);
        let to = mge_format::AudioBus::Named(name.to_owned());
        for bus in &mut tried.buses {
            if bus.parent == from {
                bus.parent = to.clone();
            }
        }
        if let Some(problem) = tried.problem() {
            return Err(problem.into());
        }
        self.world.audio = tried;
        self.world_dirty = true;
        self.move_cues(&from, &to);
        Ok(())
    }

    /// Takes a bus out of the world. What played into it plays into the bus above it.
    pub fn remove_bus(&mut self, at: usize) {
        let gone = self.world.audio.buses.remove(at);
        let from = mge_format::AudioBus::Named(gone.name);
        for bus in &mut self.world.audio.buses {
            if bus.parent == from {
                bus.parent = gone.parent.clone();
            }
        }
        self.world_dirty = true;
        self.move_cues(&from, &gone.parent);
    }

    fn move_cues(&mut self, from: &mge_format::AudioBus, to: &mge_format::AudioBus) {
        for doc in &mut self.cues {
            if doc.def.bus == *from {
                doc.checkpoint(false);
                doc.def.bus = to.clone();
                doc.dirty = true;
            }
        }
    }

    /// The cue stored in this file.
    pub fn cue_at(&self, path: &AssetRef) -> Option<usize> {
        self.cues.iter().position(|doc| doc.path == *path)
    }

    /// A name no cue has yet, `base` or `base` with a number.
    pub fn free_cue_name(&self, base: &str) -> String {
        std::iter::once(base.to_owned())
            .chain((2..).map(|n| format!("{base}_{n}")))
            .find(|name| self.cue(name).is_none())
            .expect("a free cue name always exists")
    }

    /// Adds a sound cue that plays one of `files`, writes it and returns
    /// its index.
    pub fn add_cue(&mut self, name: &str, files: Vec<AssetRef>) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        if self.cue(name).is_some() {
            return Err(format!("a sound cue called {name} already exists").into());
        }
        let def = CueDef {
            files,
            ..Default::default()
        };
        let path = AssetRef::new(format!("audio/{name}{CUE_EXTENSION}"));
        let doc = CueDoc::new(name.to_owned(), path.clone(), def);
        write(&self.root.join(path.as_str()), &doc.def.to_ron()?)?;
        self.world.documents.push(NamedRef {
            name: name.to_owned(),
            path,
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.cues.push(doc);
        self.touch();
        Ok(self.cues.len() - 1)
    }

    /// Deletes a sound cue. What plays it keeps pointing at it.
    pub fn remove_cue(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let doc = self.cues.remove(index);
        self.world.documents.retain(|entry| entry.path != doc.path);
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.touch();
        self.remove_file(&doc.path)
    }

    /// Renames a sound cue and its file, the sources that play it follow.
    /// A game that plays it by name has to follow by hand.
    pub fn rename_cue(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.cues[index].name == name {
            return Ok(());
        }
        if self.cue(name).is_some() {
            return Err(format!("a sound cue called {name} already exists").into());
        }
        let old = self.cues[index].path.clone();
        let new = AssetRef::new(format!("audio/{name}{CUE_EXTENSION}"));
        self.move_file(&old, &new)?;
        for entry in &mut self.world.documents {
            if entry.path == old {
                entry.name = name.to_owned();
                entry.path = new.clone();
            }
        }
        self.cues[index].name = name.to_owned();
        self.cues[index].path = new.clone();
        self.touch();
        self.redirect(&old, &new)
    }

    /// Place of the particle effect called `name`.
    pub fn effect(&self, name: &str) -> Option<usize> {
        self.effects.iter().position(|doc| doc.name == name)
    }

    /// The effect stored in this file.
    pub fn effect_at(&self, path: &AssetRef) -> Option<usize> {
        self.effects.iter().position(|doc| doc.path == *path)
    }

    /// A name no effect has yet, `base` or `base` with a number.
    pub fn free_effect_name(&self, base: &str) -> String {
        std::iter::once(base.to_owned())
            .chain((2..).map(|n| format!("{base}_{n}")))
            .find(|name| self.effect(name).is_none())
            .expect("a free effect name always exists")
    }

    /// Adds a particle effect, writes it and returns its index.
    pub fn add_effect(&mut self, name: &str, def: EffectDef) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        if self.effect(name).is_some() {
            return Err(format!("an effect called {name} already exists").into());
        }
        let path = AssetRef::new(format!("vfx/{name}{EFFECT_EXTENSION}"));
        let doc = EffectDoc::new(name.to_owned(), path.clone(), def);
        write(&self.root.join(path.as_str()), &doc.def.to_ron()?)?;
        self.world.documents.push(NamedRef {
            name: name.to_owned(),
            path,
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.effects.push(doc);
        self.touch();
        Ok(self.effects.len() - 1)
    }

    /// Deletes a particle effect. What plays it keeps pointing at it.
    pub fn remove_effect(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let doc = self.effects.remove(index);
        self.world.documents.retain(|entry| entry.path != doc.path);
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.touch();
        self.remove_file(&doc.path)
    }

    /// Renames a particle effect and its file, the emitters that play it
    /// follow. A game that plays it by name has to follow by hand.
    pub fn rename_effect(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.effects[index].name == name {
            return Ok(());
        }
        if self.effect(name).is_some() {
            return Err(format!("an effect called {name} already exists").into());
        }
        let old = self.effects[index].path.clone();
        let new = AssetRef::new(format!("vfx/{name}{EFFECT_EXTENSION}"));
        self.move_file(&old, &new)?;
        for entry in &mut self.world.documents {
            if entry.path == old {
                entry.name = name.to_owned();
                entry.path = new.clone();
            }
        }
        self.effects[index].name = name.to_owned();
        self.effects[index].path = new.clone();
        self.touch();
        self.redirect(&old, &new)
    }

    /// Place of the sprite sheet called `name`.
    pub fn sheet(&self, name: &str) -> Option<usize> {
        self.sheets.iter().position(|doc| doc.name == name)
    }

    /// The sheet stored in this file.
    pub fn sheet_at(&self, path: &AssetRef) -> Option<usize> {
        self.sheets.iter().position(|doc| doc.path == *path)
    }

    /// A name no sheet has yet, `base` or `base` with a number.
    pub fn free_sheet_name(&self, base: &str) -> String {
        std::iter::once(base.to_owned())
            .chain((2..).map(|n| format!("{base}_{n}")))
            .find(|name| self.sheet(name).is_none())
            .expect("a free sheet name always exists")
    }

    /// Adds a sprite sheet, writes it and returns its index.
    pub fn add_sheet(&mut self, name: &str, def: SpriteSheetDef) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        if self.sheet(name).is_some() {
            return Err(format!("a sheet called {name} already exists").into());
        }
        let path = AssetRef::new(format!("sprites/{name}{SHEET_EXTENSION}"));
        let doc = SheetDoc::new(name.to_owned(), path.clone(), def);
        write(&self.root.join(path.as_str()), &doc.def.to_ron()?)?;
        self.world.documents.push(NamedRef {
            name: name.to_owned(),
            path,
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.sheets.push(doc);
        self.touch();
        Ok(self.sheets.len() - 1)
    }

    /// Deletes a sprite sheet. Sprites that show it keep pointing at it.
    pub fn remove_sheet(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let doc = self.sheets.remove(index);
        self.world.documents.retain(|entry| entry.path != doc.path);
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.touch();
        self.remove_file(&doc.path)
    }

    /// Renames a sprite sheet and its file, the sprites that show it follow.
    pub fn rename_sheet(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.sheets[index].name == name {
            return Ok(());
        }
        if self.sheet(name).is_some() {
            return Err(format!("a sheet called {name} already exists").into());
        }
        let old = self.sheets[index].path.clone();
        let new = AssetRef::new(format!("sprites/{name}{SHEET_EXTENSION}"));
        self.move_file(&old, &new)?;
        for entry in &mut self.world.documents {
            if entry.path == old {
                entry.name = name.to_owned();
                entry.path = new.clone();
            }
        }
        self.sheets[index].name = name.to_owned();
        self.sheets[index].path = new.clone();
        self.touch();
        self.redirect(&old, &new)
    }

    /// Place of the table of texts called `name`.
    pub fn text(&self, name: &str) -> Option<usize> {
        self.texts.iter().position(|doc| doc.name == name)
    }

    /// A name no table of texts has yet, `base` or `base` with a number.
    pub fn free_text_name(&self, base: &str) -> String {
        (std::iter::once(base.to_owned()).chain((2..).map(|n| format!("{base}_{n}"))))
            .find(|name| self.text(name).is_none())
            .expect("a free name always exists")
    }

    /// Adds a table of texts, writes it and returns its index.
    pub fn add_text(&mut self, name: &str, def: TextDef) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        if self.text(name).is_some() {
            return Err(format!("texts called {name} already exist").into());
        }
        let path = AssetRef::new(format!("text/{name}{TEXT_EXTENSION}"));
        let doc = TextDoc::new(name.to_owned(), path.clone(), def);
        write(&self.root.join(path.as_str()), &doc.def.to_ron()?)?;
        self.world.documents.push(NamedRef {
            name: name.to_owned(),
            path,
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.texts.push(doc);
        self.touch();
        Ok(self.texts.len() - 1)
    }

    /// Deletes a table of texts. What shows its keys shows them in brackets.
    pub fn remove_text(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let doc = self.texts.remove(index);
        self.world.documents.retain(|entry| entry.path != doc.path);
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.touch();
        self.remove_file(&doc.path)
    }

    /// Renames a table of texts and its file. Keys do not name their table,
    /// so nothing else has to follow.
    pub fn rename_text(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.texts[index].name == name {
            return Ok(());
        }
        if self.text(name).is_some() {
            return Err(format!("texts called {name} already exist").into());
        }
        let old = self.texts[index].path.clone();
        let new = AssetRef::new(format!("text/{name}{TEXT_EXTENSION}"));
        self.move_file(&old, &new)?;
        for entry in &mut self.world.documents {
            if entry.path == old {
                entry.name = name.to_owned();
                entry.path = new.clone();
            }
        }
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.texts[index].name = name.to_owned();
        self.texts[index].path = new;
        self.touch();
        Ok(())
    }

    /// Place of the interface called `name`.
    pub fn interface(&self, name: &str) -> Option<usize> {
        self.interfaces.iter().position(|doc| doc.name == name)
    }

    /// A name no interface has yet, `base` or `base` with a number.
    pub fn free_interface_name(&self, base: &str) -> String {
        std::iter::once(base.to_owned())
            .chain((2..).map(|n| format!("{base}_{n}")))
            .find(|name| self.interface(name).is_none())
            .expect("a free interface name always exists")
    }

    /// Adds an interface with one panel that fills the screen, writes it
    /// and returns its index.
    pub fn add_interface(&mut self, name: &str) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        if self.interface(name).is_some() {
            return Err(format!("an interface called {name} already exists").into());
        }
        let def = UiDef {
            nodes: vec![UiNodeDef {
                id: 1,
                name: "root".to_owned(),
                layout: UiLayoutDef {
                    width: UiSize::Percent(100.0),
                    height: UiSize::Percent(100.0),
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        let path = AssetRef::new(format!("ui/{name}{UI_EXTENSION}"));
        let doc = UiDoc::new(name.to_owned(), path.clone(), def);
        write(&self.root.join(path.as_str()), &doc.def.to_ron()?)?;
        self.world.documents.push(NamedRef {
            name: name.to_owned(),
            path,
        });
        // the manifest has to know the file right away
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.interfaces.push(doc);
        self.touch();
        Ok(self.interfaces.len() - 1)
    }

    /// Deletes an interface. Others that show it keep pointing at it and
    /// show up as problems.
    pub fn remove_interface(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let doc = self.interfaces.remove(index);
        self.world.documents.retain(|entry| entry.path != doc.path);
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.touch();
        self.remove_file(&doc.path)
    }

    /// Renames an interface and its file, those that show it follow.
    pub fn rename_interface(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.interfaces[index].name == name {
            return Ok(());
        }
        if self.interface(name).is_some() {
            return Err(format!("an interface called {name} already exists").into());
        }
        let old = self.interfaces[index].path.clone();
        let new = AssetRef::new(format!("ui/{name}{UI_EXTENSION}"));
        self.move_file(&old, &new)?;
        for entry in &mut self.world.documents {
            if entry.path == old {
                entry.name = name.to_owned();
                entry.path = new.clone();
            }
        }
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.interfaces[index].name = name.to_owned();
        self.interfaces[index].path = new.clone();
        for doc in &mut self.interfaces {
            let mut changed = false;
            doc.def.visit_refs(&mut |reference| {
                if *reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            });
            if changed {
                doc.touch();
            }
        }
        self.touch();
        Ok(())
    }

    /// What is wrong with the table, checked against the others.
    pub fn table_problems(&self, index: usize) -> Vec<TableProblem> {
        let others = |name: &str| {
            self.tables
                .iter()
                .find(|doc| doc.name == name)
                .map(|doc| &doc.def)
        };
        self.tables[index].def.problems(&others)
    }

    /// Adds a material together with a new shader made from the template.
    pub fn add_shader_material(&mut self) -> Result<usize> {
        self.settle_save();
        let shader = (1..)
            .map(|n| format!("assets/shaders/shader_{n}.wesl"))
            .find(|path| !self.root.join(path).exists())
            .expect("a free shader name always exists");
        write(&self.root.join(&shader), TEMPLATE_SHADER)?;
        self.note_file(&shader);
        self.add_material(MaterialDef::Custom(CustomMaterialDef {
            shader: AssetRef::new(shader),
            base: Default::default(),
            params: vec![ShaderParam {
                name: "tint".to_owned(),
                value: [1.0; 4].into(),
            }],
            textures: Vec::new(),
        }))
    }

    /// Writes a new sky shader made from the template.
    pub fn add_sky_shader(&mut self) -> Result<AssetRef> {
        self.settle_save();
        let shader = (1..)
            .map(|n| format!("assets/shaders/sky_{n}.wesl"))
            .find(|path| !self.root.join(path).exists())
            .expect("a free shader name always exists");
        write(&self.root.join(&shader), SKY_TEMPLATE_SHADER)?;
        self.note_file(&shader);
        Ok(AssetRef::new(shader))
    }

    /// Deletes a material and clears every reference to it.
    pub fn remove_material(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let material = self.materials.remove(index);
        self.world
            .materials
            .retain(|entry| entry.path != material.path);
        for doc in self.maps.iter_mut().chain(&mut self.prefabs) {
            for entity in &mut doc.def.entities {
                for component in &mut entity.components {
                    let slot = match component {
                        ComponentDef::Mesh(mesh) => &mut mesh.material,
                        ComponentDef::Sprite(sprite) => &mut sprite.material,
                        _ => continue,
                    };
                    if slot.as_ref() == Some(&material.path) {
                        *slot = None;
                        doc.dirty = true;
                    }
                }
            }
            doc.touch();
        }
        self.touch();
        self.remove_file(&material.path)
    }

    /// Deletes a prefab that is not placed anywhere.
    pub fn remove_prefab(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let path = self.prefabs[index].path.clone();
        let user = self.maps.iter().chain(&self.prefabs).find(|doc| {
            doc.def.entities.iter().flat_map(|entity| &entity.components).any(|component| {
                matches!(component, ComponentDef::PrefabInstance(instance) if instance.prefab == path)
            })
        });
        if let Some(user) = user {
            return Err(format!("it is still placed in {}", user.name).into());
        }
        self.prefabs.remove(index);
        self.touch();
        self.world.prefabs.retain(|entry| entry.path != path);
        self.remove_file(&path)
    }

    /// Deletes an imported file that nothing refers to.
    pub fn remove_asset(&mut self, file: &str) -> Result<()> {
        self.settle_save();
        let quoted = format!("\"{file}\"");
        // deleting many files asks this once per file, the texts are kept between
        let mut texts = std::mem::take(&mut self.quoted);
        texts.retain(|revision, _| {
            let mut docs = self.maps.iter().chain(&self.prefabs);
            docs.any(|doc| doc.revision == *revision)
        });
        let mut user = None;
        for doc in self.maps.iter().chain(&self.prefabs) {
            let known = match texts.entry(doc.revision) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(free) => match doc.def.to_ron() {
                    Ok(text) => free.insert(strings_of(&text)),
                    Err(error) => {
                        self.quoted = texts;
                        return Err(error.into());
                    }
                },
            };
            if known.contains(file) {
                user = Some(doc.name.clone());
                break;
            }
        }
        self.quoted = texts;
        if let Some(user) = user {
            return Err(format!("it is still used by {user}").into());
        }
        for material in &self.materials {
            if material.def.to_ron()?.contains(&quoted) {
                return Err(format!("it is still used by {}", material.name).into());
            }
        }
        for doc in &self.animators {
            if doc
                .def
                .refs()
                .iter()
                .any(|reference| reference.as_str() == file)
            {
                return Err(format!("it is still used by {}", doc.path.as_str()).into());
            }
        }
        for other in self.assets.iter().filter(|other| is_animator(other)) {
            let open = self.animators.iter().any(|doc| doc.is(other));
            let text = fs::read_to_string(self.root.join(other)).unwrap_or_default();
            if !open && text.contains(&quoted) {
                return Err(format!("it is still used by {other}").into());
            }
        }
        self.discard(&self.root.join(file))?;
        // what is open of it must not come back with the next save
        for doc in &mut self.clips {
            if doc.path.as_str() == file {
                doc.dirty = false;
                doc.disk = Disk::Gone;
            }
        }
        for doc in &mut self.animators {
            if doc.path.as_str() == file {
                doc.dirty = false;
                doc.gone = true;
            }
        }
        for doc in &mut self.behaviors {
            if doc.path.as_str() == file {
                doc.dirty = false;
                doc.gone = true;
            }
        }
        if self.world.imports.remove(&AssetRef::new(file)).is_some() {
            self.world_dirty = true;
        }
        self.forget_file(file);
        Ok(())
    }

    /// Renames a material and its file, everything using it follows.
    pub fn rename_material(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.materials.iter().any(|material| material.name == name) {
            return Err(format!("a material named {name} already exists").into());
        }
        let old = self.materials[index].path.clone();
        let new = AssetRef::new(format!("materials/{name}.mat.ron"));
        self.move_file(&old, &new)?;
        let material = &mut self.materials[index];
        material.name = name.to_owned();
        material.path = new.clone();
        self.touch();
        if let Some(entry) = self.world.materials.iter_mut().find(|e| e.path == old) {
            *entry = NamedRef {
                name: name.to_owned(),
                path: new.clone(),
            };
        }
        self.write_material(index)?;
        self.redirect(&old, &new)
    }

    /// Renames a prefab and its file, its instances follow.
    pub fn rename_prefab(&mut self, index: usize, name: &str) -> Result<()> {
        self.settle_save();
        check_name(name, "")?;
        if self.prefabs.iter().any(|prefab| prefab.name == name) {
            return Err(format!("a prefab named {name} already exists").into());
        }
        let old = self.prefabs[index].path.clone();
        let new = AssetRef::new(format!("prefabs/{name}.prefab.ron"));
        self.move_file(&old, &new)?;
        let prefab = &mut self.prefabs[index];
        prefab.name = name.to_owned();
        prefab.path = new.clone();
        self.touch();
        if let Some(entry) = self.world.prefabs.iter_mut().find(|e| e.path == old) {
            *entry = NamedRef {
                name: name.to_owned(),
                path: new.clone(),
            };
        }
        self.write_prefab(index)?;
        self.redirect(&old, &new)
    }

    /// Renames an imported file, folder and extension stay. Returns the new path.
    /// Notes where a file of the project came from, a reimport reads it again.
    pub fn note_import(&mut self, file: &str, source: &Path) {
        let source = fs::canonicalize(source).unwrap_or_else(|_| source.to_owned());
        let import = self.world.imports.entry(AssetRef::new(file)).or_default();
        import.source = Some(source.to_string_lossy().into_owned());
        self.world_dirty = true;
    }

    /// Changes how the picture at `file` is filtered.
    pub fn set_filter(&mut self, file: &str, filter: mge_format::TextureFilter) {
        let path = AssetRef::new(file);
        let import = self.world.imports.entry(path.clone()).or_default();
        if import.filter == filter {
            return;
        }
        import.filter = filter;
        if import.is_plain() {
            self.world.imports.remove(&path);
        }
        self.world_dirty = true;
    }

    pub fn rename_asset(&mut self, file: &str, name: &str) -> Result<String> {
        self.settle_save();
        check_name(name, ". ")?;
        let (folder, base) = file.rsplit_once('/').unwrap_or(("", file));
        let extension = split_file_name(base).1;
        let mut target = format!("{folder}/{name}");
        if !extension.is_empty() {
            target = format!("{target}.{extension}");
        }
        // a text gltf names its buffers and pictures by file name
        for gltf in self.assets.iter().filter(|other| other.ends_with(".gltf")) {
            let Ok(text) = fs::read_to_string(self.root.join(gltf)) else {
                continue;
            };
            let home = gltf.rsplit_once('/').map_or("", |(home, _)| home);
            if gltf_uris(&text)
                .iter()
                .any(|uri| beside(home, uri).as_deref() == Some(file))
            {
                return Err(format!("{gltf} loads it by this name").into());
            }
        }
        let old = AssetRef::new(file);
        let new = AssetRef::new(target.clone());
        self.move_file(&old, &new)?;
        // what is open of the file goes with it
        for doc in &mut self.clips {
            if doc.path == old {
                doc.path = new.clone();
            }
        }
        for doc in &mut self.animators {
            if doc.path == old {
                doc.path = new.clone();
            }
        }
        for doc in &mut self.behaviors {
            if doc.path == old {
                doc.path = new.clone();
            }
        }
        self.forget_file(file);
        self.note_file(&target);
        self.redirect(&old, &new)?;
        Ok(target)
    }

    /// Moves a file of the project, never over an existing one.
    fn move_file(&self, old: &AssetRef, new: &AssetRef) -> Result<()> {
        let target = self.root.join(new.as_str());
        if target.exists() {
            return Err(format!("{} already exists", new.as_str()).into());
        }
        let source = self.root.join(old.as_str());
        if source.exists() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(source, target)?;
        }
        Ok(())
    }

    /// Points every reference to `old` at `new` and writes what changed,
    /// the files on disk must not name a file that is gone.
    fn redirect(&mut self, old: &AssetRef, new: &AssetRef) -> Result<()> {
        // how the file was imported goes with it
        if let Some(import) = self.world.imports.remove(old) {
            self.world.imports.insert(new.clone(), import);
            self.world_dirty = true;
        }
        for doc in self.maps.iter_mut().chain(&mut self.prefabs) {
            let mut changed = false;
            let mut swap = |reference: &mut AssetRef| {
                if reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            };
            doc.def.visit_refs(&mut swap);
            if let Some(variant) = &mut doc.variant {
                swap(&mut variant.base);
                // what the variant saw follows too, else the rename counts as its change
                let mut seen_swap = |reference: &mut AssetRef| {
                    if reference == old {
                        *reference = new.clone();
                    }
                };
                variant
                    .seen
                    .iter_mut()
                    .for_each(|e| e.visit_refs(&mut seen_swap));
                if let Some(lost) = &mut variant.lost {
                    let mut def = PrefabDef {
                        overrides: std::mem::take(lost),
                        ..Default::default()
                    };
                    def.visit_refs(&mut swap);
                    *lost = def.overrides;
                }
            }
            doc.dirty |= changed;
            doc.history.redirect(old, new);
            if changed {
                doc.touch();
            }
        }
        for doc in &mut self.colliders {
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    doc.dirty = true;
                }
            });
        }
        for doc in &mut self.lods {
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    doc.dirty = true;
                }
            });
        }
        for doc in &mut self.cues {
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    doc.dirty = true;
                }
            });
        }
        for doc in &mut self.effects {
            let mut changed = false;
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            });
            if changed {
                doc.touch();
            }
        }
        for doc in &mut self.sheets {
            let mut changed = false;
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            });
            if changed {
                doc.touch();
            }
        }
        for index in 0..self.materials.len() {
            let mut changed = false;
            self.materials[index].def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            });
            if changed {
                self.write_material(index)?;
            }
        }
        self.redirect_animation(old, new)?;
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.world_dirty = false;
        self.save()
    }

    /// Clips name their model and animators their clips, also the ones that are not open.
    fn redirect_animation(&mut self, old: &AssetRef, new: &AssetRef) -> Result<()> {
        // the rig of a model lies next to it and goes where it goes
        let (old_rig, new_rig) = (RigDef::path_for(old), RigDef::path_for(new));
        if self.root.join(old_rig.as_str()).is_file() {
            self.move_file(&old_rig, &new_rig)?;
            let path = self.root.join(new_rig.as_str());
            let (from, to) = (
                format!("\"{}\"", old.as_str()),
                format!("\"{}\"", new.as_str()),
            );
            if let Ok(text) = fs::read_to_string(&path)
                && text.contains(&from)
            {
                write(&path, text.replace(&from, &to))?;
            }
        }
        for doc in &mut self.rigs {
            if doc.path == old_rig {
                doc.path = new_rig.clone();
                doc.def.model = new.clone();
                doc.dirty = true;
            }
        }
        for doc in &mut self.clips {
            if doc.def.model.as_ref() == Some(old) {
                doc.def.model = Some(new.clone());
                doc.touch();
            }
        }
        for doc in &mut self.animators {
            let mut changed = false;
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            });
            if changed {
                doc.dirty = true;
                doc.revision += 1;
            }
        }
        let (from, to) = (
            format!("\"{}\"", old.as_str()),
            format!("\"{}\"", new.as_str()),
        );
        for file in &self.assets {
            let open = self.clips.iter().any(|doc| doc.path.as_str() == file)
                || self.animators.iter().any(|doc| doc.is(file));
            if open || !(is_clip(file) || is_animator(file)) {
                continue;
            }
            let path = self.root.join(file);
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            if text.contains(&from) {
                write(&path, text.replace(&from, &to))?;
            }
        }
        Ok(())
    }

    /// Deletes the file of a removed document and updates the manifest.
    /// The document is gone from memory already: if this fails, the world
    /// is written with the next save.
    fn remove_file(&mut self, path: &AssetRef) -> Result<()> {
        self.world_dirty = true;
        let file = self.root.join(path.as_str());
        if file.exists() {
            self.discard(&file)?;
        }
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.world_dirty = false;
        Ok(())
    }

    pub fn set_material(&mut self, index: usize, def: MaterialDef) {
        let material = &mut self.materials[index];
        material.def = def;
        material.edited = Some(Instant::now());
    }

    /// Writes the material and returns the reference to reload.
    pub fn write_material(&mut self, index: usize) -> Result<AssetRef> {
        self.settle_save();
        let material = &mut self.materials[index];
        material.edited = None;
        write(
            &self.root.join(material.path.as_str()),
            &material.def.to_ron()?,
        )?;
        Ok(material.path.clone())
    }

    /// How often maps, prefabs and materials name each file. Documents that
    /// did not change since `kept` are not read again.
    pub fn usage_with(&self, kept: &mut Usage) -> HashMap<String, u32> {
        let mut docs = HashMap::new();
        let mut uses = HashMap::new();
        for doc in self.maps.iter().chain(&self.prefabs) {
            let counted = kept.docs.remove(&doc.revision).unwrap_or_else(|| {
                let mut counted = HashMap::new();
                for reference in doc.def.refs() {
                    *counted.entry(reference.0).or_insert(0) += 1;
                }
                counted
            });
            for (path, count) in &counted {
                *uses.entry(path.clone()).or_insert(0) += count;
            }
            docs.insert(doc.revision, counted);
        }
        kept.docs = docs;
        for doc in &self.materials {
            for reference in doc.def.refs() {
                *uses.entry(reference.0).or_insert(0) += 1;
            }
        }
        for doc in &self.cues {
            for reference in doc.def.refs() {
                *uses.entry(reference.0).or_insert(0) += 1;
            }
        }
        for doc in &self.effects {
            for reference in doc.def.refs() {
                *uses.entry(reference.0).or_insert(0) += 1;
            }
        }
        for doc in &self.sheets {
            for reference in doc.def.refs() {
                *uses.entry(reference.0).or_insert(0) += 1;
            }
        }
        uses
    }

    /// Says that the lists the panels show changed.
    pub fn touch(&mut self) {
        self.revision = next_revision();
    }

    /// Reads the list of files below `assets` again and waits for it.
    pub fn scan_assets(&mut self) {
        // a walk that is still running is older than this one
        self.scan = None;
        self.rescan = false;
        let scan = scan::walk(&self.root, &self.known_docs());
        self.apply_scan(scan);
    }

    /// Reads the list of files again without holding up the window.
    pub fn request_scan(&mut self) {
        // tests have no frames that would pick up the result
        if cfg!(test) {
            return self.scan_assets();
        }
        if self.scan.is_some() {
            self.rescan = true;
            return;
        }
        self.start_scan();
    }

    fn start_scan(&mut self) {
        let (root, known) = (self.root.clone(), self.known_docs());
        self.rescan = false;
        self.scan = Some(Job::start("Reading assets", move |_| {
            Ok(scan::walk(&root, &known))
        }));
    }

    /// Takes over what a requested scan found, called once a frame.
    pub fn poll_scan(&mut self) {
        let Some(result) = self.scan.as_ref().and_then(Job::poll) else {
            return;
        };
        self.scan = None;
        // files that were written during the walk may be missing from it
        if self.rescan {
            return self.start_scan();
        }
        if let Ok(scan) = result {
            self.apply_scan(scan);
        }
    }

    /// Documents a scan does not have to read again.
    fn known_docs(&self) -> HashSet<String> {
        let colliders = self.colliders.iter().map(|doc| doc.path.as_str());
        let lods = self.lods.iter().map(|doc| doc.path.as_str());
        colliders.chain(lods).map(str::to_owned).collect()
    }

    fn apply_scan(&mut self, scan: Scan) {
        self.assets = scan.files;
        self.meta = scan.meta;
        self.kinds = AssetKinds::of(&self.assets);
        self.touch();
        self.check_clips();
        for (file, def) in scan.colliders {
            if !self.colliders.iter().any(|doc| doc.path.as_str() == file) {
                self.colliders
                    .push(ColliderDoc::new(AssetRef::new(file), def, false));
            }
        }
        for (file, def, meshes) in scan.lods {
            if !self.lods.iter().any(|doc| doc.path.as_str() == file) {
                self.lods
                    .push(LodDoc::new(AssetRef::new(file), def, meshes, false));
            }
        }
    }

    /// Lists a file that was just written, without reading the folders again.
    fn note_file(&mut self, file: &str) {
        match scan::meta_of(&self.root.join(file)) {
            Some(meta) => self.meta.insert(file.to_owned(), meta),
            None => self.meta.remove(file),
        };
        if let Err(at) = self
            .assets
            .binary_search_by(|other| other.as_str().cmp(file))
        {
            self.assets.insert(at, file.to_owned());
            self.kinds = AssetKinds::of(&self.assets);
        }
        self.touch();
        // a walk that is under way may have passed the folder already
        self.rescan |= self.scan.is_some();
    }

    /// Drops a file from the list that is gone from the disk.
    fn forget_file(&mut self, file: &str) {
        self.meta.remove(file);
        self.assets.retain(|other| other != file);
        self.kinds = AssetKinds::of(&self.assets);
        self.touch();
        self.rescan |= self.scan.is_some();
    }

    pub fn is_dirty(&self) -> bool {
        let unsaved = |doc: &MapDoc| doc.dirty || !doc.dirty_tiles.is_empty();
        self.world_dirty
            || self.maps.iter().chain(&self.prefabs).any(unsaved)
            || self.colliders.iter().any(|doc| doc.dirty)
            || self.lods.iter().any(|doc| doc.dirty)
            || self.clips.iter().any(|doc| doc.dirty)
            || self.tables.iter().any(|doc| doc.dirty)
            || self.interfaces.iter().any(|doc| doc.dirty)
            || self.cues.iter().any(|doc| doc.dirty)
            || self.effects.iter().any(|doc| doc.dirty)
            || self.sheets.iter().any(|doc| doc.dirty)
            || self.texts.iter().any(|doc| doc.dirty)
            || self.animators.iter().any(|doc| doc.dirty)
            || self.behaviors.iter().any(|doc| doc.dirty)
            || self.rigs.iter().any(|doc| doc.dirty)
            || self
                .materials
                .iter()
                .any(|material| material.edited.is_some())
    }

    /// Writes everything that changed.
    pub fn save(&mut self) -> Result<()> {
        self.finish_save()?;
        self.start_save();
        self.finish_save()
    }

    /// Whether a thread is writing the project right now.
    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Hands everything unsaved to a thread, the documents count as saved from here on.
    /// What it could not write is unsaved again once it is through.
    pub fn start_save(&mut self) {
        if self.saving.is_some() {
            self.save_again = true;
            return;
        }
        self.save_again = false;
        // a material waits a moment after an edit, a save does not wait for it
        for index in 0..self.materials.len() {
            if self.materials[index].edited.is_some()
                && let Err(error) = self.write_material(index)
            {
                self.save_failed = Some(error.to_string());
            }
        }
        let (units, keys) = self.save_units();
        if units.is_empty() {
            return;
        }
        let root = self.root.clone();
        let job = Job::start("Saving", move |context| {
            Ok(save::write_units(&root, units, context))
        });
        self.saving = Some((job, keys));
    }

    /// The result of a save that just ended, called once a frame.
    pub fn poll_save(&mut self) -> Option<Result<()>> {
        let (job, _) = self.saving.as_ref()?;
        let result = job.poll()?;
        let (_, keys) = self.saving.take()?;
        let result = self.end_save(result, keys);
        if result.is_ok() && self.save_again {
            self.start_save();
            // the save that was asked for is the one that reports
            if self.saving.is_some() {
                return None;
            }
        }
        Some(result)
    }

    /// Waits for a save that is under way, and for the one that was asked for meanwhile.
    pub fn finish_save(&mut self) -> Result<()> {
        while let Some((job, keys)) = self.saving.take() {
            let result = job.wait();
            self.end_save(result, keys)?;
            if self.save_again {
                self.start_save();
            }
        }
        Ok(())
    }

    /// Waits for a running save before the files are changed in another way.
    fn settle_save(&mut self) {
        if let Err(error) = self.finish_save() {
            self.save_failed = Some(error.to_string());
        }
    }

    /// The documents the editor holds that something else may write: kind, path and
    /// whether it is unsaved. Clips and materials watch their files themselves.
    fn held_documents(&self) -> Vec<(save::Kind, String, bool)> {
        use save::Kind;
        let mut list = vec![(Kind::World, self.world_file.clone(), self.world_dirty)];
        for map in &self.maps {
            let dirty = map.dirty || !map.dirty_tiles.is_empty();
            list.push((Kind::Map, map.path.0.clone(), dirty));
        }
        for prefab in &self.prefabs {
            list.push((Kind::Prefab, prefab.path.0.clone(), prefab.dirty));
        }
        macro_rules! docs {
            ($docs:expr, $kind:expr) => {
                for doc in $docs {
                    list.push(($kind, doc.path.0.clone(), doc.dirty));
                }
            };
        }
        docs!(&self.colliders, Kind::Collider);
        docs!(&self.tables, Kind::Table);
        docs!(&self.interfaces, Kind::Ui);
        docs!(&self.cues, Kind::Cue);
        docs!(&self.effects, Kind::Effect);
        docs!(&self.sheets, Kind::Sheet);
        docs!(&self.texts, Kind::Text);
        docs!(
            self.animators.iter().filter(|doc| !doc.gone),
            Kind::Animator
        );
        docs!(
            self.behaviors.iter().filter(|doc| !doc.gone),
            Kind::Behavior
        );
        docs!(&self.rigs, Kind::Rig);
        list
    }

    /// The text the editor would write for a document.
    fn held_text(&self, kind: save::Kind, path: &str) -> Option<String> {
        use save::Kind;
        fn find<'a, D>(docs: &'a [D], path: &str, at: impl Fn(&D) -> &AssetRef) -> Option<&'a D> {
            docs.iter().find(|doc| at(doc).as_str() == path)
        }
        match kind {
            Kind::World => self.world.to_ron().ok(),
            Kind::Map => find(&self.maps, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Prefab => {
                let prefab = find(&self.prefabs, path, |d| &d.path)?;
                let def = prefab.prefab_def();
                def.to_ron().ok()
            }
            Kind::Collider => find(&self.colliders, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Table => find(&self.tables, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Ui => find(&self.interfaces, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Cue => find(&self.cues, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Effect => find(&self.effects, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Sheet => find(&self.sheets, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Text => find(&self.texts, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Animator => find(&self.animators, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Behavior => find(&self.behaviors, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Rig => find(&self.rigs, path, |d| &d.path)?.def.to_ron().ok(),
            Kind::Lod | Kind::Clip => None,
        }
    }

    /// Looks for documents something else wrote. One without unsaved changes is read
    /// again, one with them is listed in `outside` and left out of saves.
    /// Gives back the paths that were read again.
    pub fn check_disk(&mut self) -> Vec<String> {
        // the files a save is writing change under it
        if self.saving.is_some() {
            return Vec::new();
        }
        let mut reloaded = Vec::new();
        for (kind, path, dirty) in self.held_documents() {
            let file = self.root.join(&path);
            let Some(now) = stamp_of(&file) else {
                continue;
            };
            let Some(before) = self.seen.insert(path.clone(), now) else {
                continue;
            };
            if before == now || written_here(&file, now) {
                continue;
            }
            // touched, but it holds what the editor holds
            let same = fs::read(&file).ok().is_some_and(|bytes| {
                self.held_text(kind, &path)
                    .is_some_and(|text| text.as_bytes() == bytes)
            });
            if same {
                continue;
            }
            if dirty {
                if !self.outside.iter().any(|(_, held)| *held == path) {
                    self.outside.push((kind, path));
                }
                continue;
            }
            match self.take_in(kind, &path, &self.root.clone(), false) {
                Ok(()) => reloaded.push(path),
                Err(error) => bevy::log::warn!("could not read {path} again: {error}"),
            }
        }
        reloaded
    }

    /// Ends the question of a document in `outside`: `take` reads the file, otherwise
    /// the next save writes what the editor holds over it.
    pub fn settle_outside(&mut self, path: &str, take: bool) -> Result<()> {
        let Some(index) = self.outside.iter().position(|(_, held)| held == path) else {
            return Err(format!("{path} did not change outside the editor").into());
        };
        let (kind, path) = self.outside[index].clone();
        if take {
            self.take_in(kind, &path, &self.root.clone(), false)?;
        }
        self.outside.remove(index);
        Ok(())
    }

    /// Changes whenever an unsaved document does, the recovery folder follows it.
    pub fn change_mark(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (self.world_dirty, self.revision).hash(&mut hash);
        for map in self.maps.iter().chain(&self.prefabs) {
            let tiles = map.dirty_tiles.len();
            (map.dirty, map.revision, tiles, map.history.undo_stamp()).hash(&mut hash);
        }
        for doc in &self.colliders {
            (doc.dirty, doc.edits, doc.stamp).hash(&mut hash);
        }
        for doc in &self.lods {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.clips {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.tables {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.interfaces {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.cues {
            (doc.dirty, doc.edits).hash(&mut hash);
        }
        for doc in &self.effects {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.sheets {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.texts {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in self.animators.iter() {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in self.behaviors.iter() {
            (doc.dirty, doc.revision).hash(&mut hash);
        }
        for doc in &self.rigs {
            (doc.dirty, doc.history.current(), doc.history.len()).hash(&mut hash);
        }
        hash.finish()
    }

    /// Copies what is unsaved and marks it as saved.
    fn save_units(&mut self) -> (Vec<Unit>, Vec<Key>) {
        self.units(true)
    }

    /// Copies what is unsaved without marking it as saved, for the recovery folder.
    /// A map comes with its document and all of its unsaved tiles.
    pub fn snapshot(&mut self) -> Vec<Unit> {
        self.units(false).0
    }

    /// Copies what is unsaved, `take` marks it as saved.
    fn units(&mut self, take: bool) -> (Vec<Unit>, Vec<Key>) {
        let flag = |dirty: &mut bool| match take {
            true => std::mem::take(dirty),
            false => *dirty,
        };
        // a document something else changed waits for the choice which of the two stays
        let outside = &self.outside;
        let held = |path: &str| take && outside.iter().any(|(_, held)| held == path);
        let (mut units, mut keys) = (Vec::new(), Vec::new());
        if !held(&self.world_file) && flag(&mut self.world_dirty) {
            units.push(Unit::World(self.world_file.clone(), self.world.clone()));
            keys.push(Key::World);
        }
        for map in &mut self.maps {
            if !map.dirty && map.dirty_tiles.is_empty() || held(map.path.as_str()) {
                continue;
            }
            let coords: Vec<IVec2> = match take {
                true => map.dirty_tiles.drain().collect(),
                false => map.dirty_tiles.iter().copied().collect(),
            };
            let tiles = coords.iter().map(|coord| {
                let file = TerrainDef::tile_path(&map.name, *coord);
                (file, map.field.tile(*coord).cloned())
            });
            let dirty = flag(&mut map.dirty);
            units.push(Unit::Map {
                path: map.path.clone(),
                def: (dirty || !take).then(|| map.def.clone()),
                tiles: tiles.collect(),
            });
            keys.push(Key::Map(map.path.clone(), dirty, coords));
        }
        for prefab in &mut self.prefabs {
            if !held(prefab.path.as_str()) && flag(&mut prefab.dirty) {
                let def = prefab.prefab_def();
                units.push(Unit::Prefab(prefab.path.clone(), def));
                keys.push(Key::Prefab(prefab.path.clone()));
            }
        }
        for doc in &mut self.colliders {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Collider(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Collider(doc.path.clone()));
            }
        }
        for doc in &mut self.lods {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Lod(
                    doc.path.clone(),
                    doc.def.clone(),
                    doc.meshes.clone(),
                ));
                keys.push(Key::Lod(doc.path.clone()));
            }
        }
        for doc in &mut self.clips {
            // one that something else wrote waits for the choice which of the two stays
            if doc.dirty && (!take || !matches!(doc.disk, Disk::Changed | Disk::Broken)) {
                doc.dirty = !take;
                units.push(Unit::Clip(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Clip(doc.path.clone()));
            }
        }
        for doc in &mut self.tables {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Table(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Table(doc.path.clone()));
            }
        }
        for doc in &mut self.interfaces {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Ui(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Ui(doc.path.clone()));
            }
        }
        for doc in &mut self.cues {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Cue(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Cue(doc.path.clone()));
            }
        }
        for doc in &mut self.effects {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Effect(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Effect(doc.path.clone()));
            }
        }
        for doc in &mut self.sheets {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Sheet(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Sheet(doc.path.clone()));
            }
        }
        for doc in &mut self.texts {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Text(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Text(doc.path.clone()));
            }
        }
        for doc in &mut self.animators {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Animator(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Animator(doc.path.clone()));
            }
        }
        for doc in &mut self.behaviors {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Behavior(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Behavior(doc.path.clone()));
            }
        }
        for doc in &mut self.rigs {
            if !held(doc.path.as_str()) && flag(&mut doc.dirty) {
                units.push(Unit::Rig(doc.path.clone(), doc.def.clone()));
                keys.push(Key::Rig(doc.path.clone()));
            }
        }
        (units, keys)
    }

    /// Takes a document back from the recovery folder `from`. It counts as unsaved,
    /// nothing in the project is written until it is saved.
    pub fn restore(&mut self, kind: save::Kind, path: &str, from: &Path) -> Result<()> {
        self.take_in(kind, path, from, true)
    }

    /// Reads a document from `from` into the project, `unsaved` keeps it marked as changed.
    fn take_in(&mut self, kind: save::Kind, path: &str, from: &Path, unsaved: bool) -> Result<()> {
        use save::Kind;
        self.settle_save();
        let copy = from != self.root;
        let asset = AssetRef(path.to_owned());
        let bytes = fs::read(from.join(path))?;
        fn find<'a, D>(
            docs: &'a mut [D],
            path: &AssetRef,
            of: impl Fn(&D) -> &AssetRef,
        ) -> Result<&'a mut D> {
            docs.iter_mut()
                .find(|doc| of(doc) == path)
                .ok_or_else(|| format!("{} is no longer in the project", path.as_str()).into())
        }
        macro_rules! listed {
            ($docs:ident, $def:ty) => {{
                let def = <$def>::decode(&bytes)?;
                let doc = find(&mut self.$docs, &asset, |doc| &doc.path)?;
                doc.checkpoint(false);
                doc.def = def;
                doc.touch();
                doc.dirty = unsaved;
            }};
        }
        match kind {
            Kind::World => {
                self.world = WorldDef::decode(&bytes)?;
                self.world_dirty = unsaved;
                self.touch();
            }
            Kind::Map => {
                let def = MapDef::decode(&bytes)?;
                let root = self.root.clone();
                let map = find(&mut self.maps, &asset, |doc| &doc.path)?;
                let before: HashSet<IVec2> = map
                    .def
                    .terrain
                    .iter()
                    .flat_map(|terrain| terrain.tiles.iter().map(|tile| tile.coord))
                    .collect();
                let mut field = TerrainField::default();
                let mut dirty_tiles = HashSet::new();
                if let Some(terrain) = &def.terrain {
                    field = TerrainField::new(terrain);
                    for tile in &terrain.tiles {
                        // a tile that did not change since the last save is only in the project
                        let saved = from.join(tile.path.as_str());
                        let file = match copy && saved.exists() {
                            true => {
                                dirty_tiles.insert(tile.coord);
                                saved
                            }
                            false => root.join(tile.path.as_str()),
                        };
                        let data = TerrainTile::decode(&fs::read(&file)?)?;
                        if data.fits(terrain.cells.max(1)) {
                            field.load(tile.coord, data);
                        }
                    }
                }
                // tiles that are gone since the last save are taken away by the next one
                if copy {
                    dirty_tiles.extend(
                        before
                            .into_iter()
                            .filter(|coord| field.tile(*coord).is_none()),
                    );
                }
                // the steps back were made on what the file held before
                if !copy {
                    map.history = History::default();
                }
                map.def = def;
                map.field = field;
                map.dirty_tiles = dirty_tiles;
                map.dirty = unsaved;
                map.settle_terrain(&[]);
                map.touch();
            }
            Kind::Prefab => {
                let def = PrefabDef::decode(&bytes)?;
                let (entities, variant) = open_variant(def, &mut |base| self.base_entities(base));
                let prefab = find(&mut self.prefabs, &asset, |doc| &doc.path)?;
                if !copy {
                    prefab.history = History::default();
                }
                prefab.def.entities = entities;
                prefab.variant = variant;
                prefab.dirty = unsaved;
                prefab.touch();
            }
            Kind::Collider => {
                let def = ColliderAssetDef::decode(&bytes)?;
                self.colliders.retain(|doc| doc.path != asset);
                self.colliders.push(ColliderDoc::new(asset, def, unsaved));
            }
            Kind::Lod => {
                let def = LodAssetDef::decode(&bytes)?;
                let meshes = LodAssetDef::meshes_path(&asset);
                let meshes = LodMeshesDef::decode(&fs::read(from.join(meshes.as_str()))?)?;
                self.lods.retain(|doc| doc.path != asset);
                self.lods.push(LodDoc::new(asset, def, meshes, unsaved));
            }
            Kind::Clip => {
                let def = AnimClipDef::decode(&bytes)?;
                match self.clip(&asset) {
                    Ok(index) => {
                        let doc = &mut self.clips[index];
                        doc.checkpoint(false);
                        doc.def = def;
                        doc.revision += 1;
                        doc.dirty = unsaved;
                    }
                    Err(_) => self.clips.push(ClipDoc::new(asset, def, unsaved)),
                }
            }
            Kind::Animator => {
                let def = AnimatorDef::decode(&bytes)?;
                let index = match self.animator(&asset) {
                    Ok(index) => index,
                    Err(_) => AnimatorDoc::place(
                        &mut self.animators,
                        AnimatorDoc::new(asset, def.clone()),
                    ),
                };
                let doc = &mut self.animators[index];
                doc.checkpoint(false);
                doc.def = def;
                doc.revision += 1;
                doc.dirty = unsaved;
            }
            Kind::Behavior => {
                let def = BehaviorDef::decode(&bytes)?;
                let index = match self.behavior(&asset) {
                    Ok(index) => index,
                    Err(_) => BehaviorDoc::place(
                        &mut self.behaviors,
                        BehaviorDoc::new(asset, def.clone()),
                    ),
                };
                let doc = &mut self.behaviors[index];
                doc.checkpoint(false);
                doc.def = def;
                doc.revision += 1;
                doc.dirty = unsaved;
            }
            Kind::Table => listed!(tables, TableDef),
            Kind::Ui => listed!(interfaces, UiDef),
            Kind::Cue => listed!(cues, CueDef),
            Kind::Effect => listed!(effects, EffectDef),
            Kind::Sheet => listed!(sheets, SpriteSheetDef),
            Kind::Text => listed!(texts, TextDef),
            Kind::Rig => {
                let def = RigDef::decode(&bytes)?;
                let index = self.rig(&def.model, def.scene);
                let doc = &mut self.rigs[index];
                let label = if copy { "Recovered" } else { "Changed outside" };
                doc.history.record(def.clone(), label, false);
                doc.def = def;
                doc.dirty = unsaved;
            }
        }
        Ok(())
    }

    /// Takes over what a save wrote and marks what it left out as unsaved again.
    fn end_save(
        &mut self,
        result: std::result::Result<Saved, String>,
        keys: Vec<Key>,
    ) -> Result<()> {
        // a save that crashed may have written nothing at all
        let saved = result.unwrap_or_else(|error| Saved {
            error: Some(error),
            ..Default::default()
        });
        for (path, stamp) in saved.stamps {
            if let Some(doc) = self.clips.iter_mut().find(|doc| doc.path == path) {
                doc.stamp = stamp;
                doc.disk = Disk::Same;
            }
        }
        for (path, skeleton) in saved.skeletons {
            if let Some(doc) = self.rigs.iter_mut().find(|doc| doc.path == path) {
                doc.def.skeleton = skeleton;
            }
        }
        fn mark<'a, D: 'a>(
            docs: impl IntoIterator<Item = &'a mut D>,
            path: &AssetRef,
            of: impl Fn(&mut D) -> (&AssetRef, &mut bool),
        ) {
            for doc in docs {
                let (at, dirty) = of(doc);
                if at == path {
                    *dirty = true;
                }
            }
        }
        for key in keys.into_iter().skip(saved.done) {
            match key {
                Key::World => self.world_dirty = true,
                Key::Map(path, dirty, coords) => {
                    if let Some(map) = self.maps.iter_mut().find(|map| map.path == path) {
                        map.dirty |= dirty;
                        map.dirty_tiles.extend(coords);
                    }
                }
                Key::Prefab(path) => mark(&mut self.prefabs, &path, |d| (&d.path, &mut d.dirty)),
                Key::Collider(path) => {
                    mark(&mut self.colliders, &path, |d| (&d.path, &mut d.dirty))
                }
                Key::Lod(path) => mark(&mut self.lods, &path, |d| (&d.path, &mut d.dirty)),
                Key::Clip(path) => mark(&mut self.clips, &path, |d| (&d.path, &mut d.dirty)),
                Key::Table(path) => mark(&mut self.tables, &path, |d| (&d.path, &mut d.dirty)),
                Key::Ui(path) => mark(&mut self.interfaces, &path, |d| (&d.path, &mut d.dirty)),
                Key::Cue(path) => mark(&mut self.cues, &path, |d| (&d.path, &mut d.dirty)),
                Key::Effect(path) => mark(&mut self.effects, &path, |d| (&d.path, &mut d.dirty)),
                Key::Sheet(path) => mark(&mut self.sheets, &path, |d| (&d.path, &mut d.dirty)),
                Key::Text(path) => mark(&mut self.texts, &path, |d| (&d.path, &mut d.dirty)),
                Key::Animator(path) => {
                    mark(&mut self.animators, &path, |d| (&d.path, &mut d.dirty))
                }
                Key::Behavior(path) => {
                    mark(&mut self.behaviors, &path, |d| (&d.path, &mut d.dirty))
                }
                Key::Rig(path) => mark(&mut self.rigs, &path, |d| (&d.path, &mut d.dirty)),
            }
        }
        match saved.error {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }

    /// Index of the rig of `model`, read from its file or new. A new one is written once it changes.
    pub fn rig(&mut self, model: &AssetRef, scene: u32) -> usize {
        self.settle_save();
        let path = RigDef::path_for(model);
        if let Some(index) = self.rigs.iter().position(|doc| doc.path == path) {
            return index;
        }
        let def = fs::read(self.root.join(path.as_str()))
            .ok()
            .and_then(|bytes| RigDef::decode(&bytes).ok())
            .unwrap_or_else(|| RigDef::new(model.clone(), scene));
        self.rigs.push(RigDoc::new(path, def));
        self.rigs.len() - 1
    }

    /// Index of the clip at `path`, read from its file the first time.
    pub fn clip(&mut self, path: &AssetRef) -> Result<usize> {
        self.settle_save();
        let file = self.root.join(path.as_str());
        if let Some(index) = self.clips.iter().position(|doc| doc.path == *path) {
            // one whose file went away is read again, there may be a new file by its name
            let doc = &mut self.clips[index];
            if doc.disk == Disk::Gone && !doc.dirty {
                *doc = ClipDoc::new(path.clone(), AnimClipDef::decode(&fs::read(&file)?)?, false);
                doc.stamp = stamp_of(&file);
            }
            return Ok(index);
        }
        let def = AnimClipDef::decode(&fs::read(&file)?)?;
        let mut doc = ClipDoc::new(path.clone(), def, false);
        doc.stamp = stamp_of(&file);
        self.clips.push(doc);
        Ok(self.clips.len() - 1)
    }

    /// Looks what became of the files of the clips that are open.
    pub fn check_clips(&mut self) {
        // the files a save is writing change under it
        if self.saving.is_some() {
            return;
        }
        for doc in &mut self.clips {
            // a clip that was never on disk has nothing to compare with
            let Some(stamp) = doc.stamp else { continue };
            doc.disk = match stamp_of(&self.root.join(doc.path.as_str())) {
                None => Disk::Gone,
                Some(now) if now != stamp => Disk::Changed,
                // what could not be read stays so until the file is written again
                Some(_) if doc.disk == Disk::Broken => Disk::Broken,
                Some(_) => Disk::Same,
            };
        }
    }

    /// Takes over the file of a clip that something else wrote. The state before stays
    /// in its undo steps.
    pub fn reload_clip(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let file = self.root.join(self.clips[index].path.as_str());
        let read = fs::read(&file).map_err(Into::into).and_then(|bytes| {
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(AnimClipDef::decode(&bytes)?)
        });
        let doc = &mut self.clips[index];
        let def = match read {
            Ok(def) => def,
            Err(error) => {
                // not read again until the file changes once more
                doc.stamp = stamp_of(&file).or(doc.stamp);
                doc.disk = Disk::Broken;
                return Err(error);
            }
        };
        doc.checkpoint(false);
        doc.def = def;
        doc.settle();
        doc.revision += 1;
        doc.dirty = false;
        doc.stamp = stamp_of(&file);
        doc.disk = Disk::Same;
        Ok(())
    }

    /// Writes a clip over whatever its file holds now, or anew when it is gone.
    pub fn rewrite_clip(&mut self, index: usize) -> Result<()> {
        self.settle_save();
        let doc = &mut self.clips[index];
        let file = self.root.join(doc.path.as_str());
        write(&file, doc.def.to_ron()?)?;
        doc.dirty = false;
        doc.stamp = stamp_of(&file);
        doc.disk = Disk::Same;
        let path = doc.path.0.clone();
        self.note_file(&path);
        Ok(())
    }

    /// Index of the animator stored at `path`, read from disk when it is not open yet.
    pub fn animator(&mut self, path: &AssetRef) -> Result<usize> {
        self.settle_save();
        if let Some(index) = self.animators.iter().position(|doc| doc.is(path.as_str())) {
            return Ok(index);
        }
        let bytes = fs::read(self.root.join(path.as_str()))?;
        let def = AnimatorDef::decode(&bytes)?;
        let doc = AnimatorDoc::new(path.clone(), def);
        Ok(AnimatorDoc::place(&mut self.animators, doc))
    }

    /// Index of the behavior tree stored at `path`, read from disk when it is not open yet.
    pub fn behavior(&mut self, path: &AssetRef) -> Result<usize> {
        self.settle_save();
        if let Some(index) = self.behaviors.iter().position(|doc| doc.is(path.as_str())) {
            return Ok(index);
        }
        let bytes = fs::read(self.root.join(path.as_str()))?;
        let def = BehaviorDef::decode(&bytes)?;
        def.check()?;
        let doc = BehaviorDoc::new(path.clone(), def);
        Ok(BehaviorDoc::place(&mut self.behaviors, doc))
    }

    /// Makes a behavior tree that only has its root, in a file no other one has.
    pub fn new_behavior(&mut self, name: &str) -> Result<usize> {
        self.settle_save();
        check_name(name, "")?;
        let taken = |path: &str| {
            self.root.join(path).exists() || self.behaviors.iter().any(|doc| doc.is(path))
        };
        let mut path = format!("assets/ai/{name}{BEHAVIOR_EXTENSION}");
        let mut count = 1;
        while taken(&path) {
            count += 1;
            path = format!("assets/ai/{name}_{count}{BEHAVIOR_EXTENSION}");
        }
        let mut def = BehaviorDef::default();
        def.add(BehaviorNodeDef::new(BehaviorKind::Selector {
            reactive: true,
        }));
        write(&self.root.join(&path), def.to_ron()?)?;
        let doc = BehaviorDoc::new(AssetRef::new(path.as_str()), def);
        let index = BehaviorDoc::place(&mut self.behaviors, doc);
        self.note_file(&path);
        Ok(index)
    }

    /// Makes an animator for a model, with one state for each clip that was imported with it.
    pub fn new_animator(&mut self, model: Option<&AssetRef>) -> Result<usize> {
        self.settle_save();
        let stem = model.map_or("new", |model| {
            let file = model.as_str().rsplit('/').next().unwrap_or_default();
            file.split('.').next().unwrap_or_default()
        });
        let taken = |path: &str| {
            self.root.join(path).exists() || self.animators.iter().any(|doc| doc.is(path))
        };
        let mut path = format!("assets/anims/{stem}{ANIMATOR_EXTENSION}");
        let mut count = 1;
        while taken(&path) {
            count += 1;
            path = format!("assets/anims/{stem}_{count}{ANIMATOR_EXTENSION}");
        }
        let folder = format!("assets/anims/{stem}/");
        let clips = self
            .assets
            .iter()
            .filter(|file| model.is_some() && file.starts_with(&folder) && is_clip(file))
            .map(|file| {
                let name = file[folder.len()..].trim_end_matches(CLIP_EXTENSION);
                NamedRef {
                    name: name.to_owned(),
                    path: AssetRef::new(file.as_str()),
                }
            })
            .collect();
        let def = AnimatorDef::of_clips(clips);
        write(&self.root.join(&path), def.to_ron()?)?;
        let doc = AnimatorDoc::new(AssetRef::new(path.as_str()), def);
        let index = AnimatorDoc::place(&mut self.animators, doc);
        self.note_file(&path);
        Ok(index)
    }

    /// Index of a new clip for `model`, written to a file no other one has.
    pub fn new_clip(&mut self, model: Option<&AssetRef>) -> Result<usize> {
        self.settle_save();
        self.add_clip(model, "new_clip", AnimClipDef::new(1.0))
    }

    /// Index of `def` as a clip of `model`, written to a file named `name` no other one has.
    pub fn add_clip(
        &mut self,
        model: Option<&AssetRef>,
        name: &str,
        mut def: AnimClipDef,
    ) -> Result<usize> {
        let folder = match model {
            Some(model) => {
                let file = model.as_str().rsplit('/').next().unwrap_or_default();
                let stem = file.split('.').next().unwrap_or_default();
                format!("assets/anims/{stem}")
            }
            None => "assets/anims".to_owned(),
        };
        def.model = model.cloned();
        self.store_clip(&folder, name, def)
    }

    /// Index of a copy of the clip at `path`, written next to it.
    pub fn copy_clip(&mut self, path: &AssetRef) -> Result<usize> {
        self.settle_save();
        let index = self.clip(path)?;
        let def = self.clips[index].def.clone();
        let (folder, file) = path
            .as_str()
            .rsplit_once('/')
            .unwrap_or(("", path.as_str()));
        let name = file.strip_suffix(CLIP_EXTENSION).unwrap_or(file);
        self.store_clip(folder, name, def)
    }

    /// Index of `def`, written into `folder` to a file named `name` no other one has.
    fn store_clip(&mut self, folder: &str, name: &str, def: AnimClipDef) -> Result<usize> {
        self.settle_save();
        let taken = |path: &str| {
            self.root.join(path).exists() || self.clips.iter().any(|doc| doc.path.as_str() == path)
        };
        let mut path = format!("{folder}/{name}{CLIP_EXTENSION}");
        let mut count = 1;
        while taken(&path) {
            count += 1;
            path = format!("{folder}/{name}_{count}{CLIP_EXTENSION}");
        }
        let file = self.root.join(&path);
        write(&file, def.to_ron()?)?;
        let mut doc = ClipDoc::new(AssetRef::new(path.as_str()), def, false);
        doc.stamp = stamp_of(&file);
        self.clips.push(doc);
        self.note_file(&path);
        Ok(self.clips.len() - 1)
    }

    /// Index of the detail level file at `path`, a new one is made for `model`.
    pub fn lod(&mut self, path: &AssetRef, model: &AssetRef, scene: u32) -> usize {
        self.settle_save();
        if let Some(index) = self.lods.iter().position(|doc| doc.path == *path) {
            return index;
        }
        let def = LodAssetDef::new(model.clone(), scene);
        let mut doc = LodDoc::new(path.clone(), def, LodMeshesDef::default(), true);
        doc.seed = true;
        // the preview loads the file as soon as a node points at it
        let file = self.root.join(path.as_str());
        if !file.exists() {
            let written = doc.def.to_ron().map(|text| write(&file, text));
            doc.dirty = !matches!(written, Ok(Ok(())));
        }
        self.lods.push(doc);
        self.lods.len() - 1
    }

    /// Index of the collider file at `path`, a new one is made for `model`.
    pub fn collider(&mut self, path: &AssetRef, model: &AssetRef, scene: u32) -> usize {
        self.settle_save();
        if let Some(index) = self.colliders.iter().position(|doc| doc.path == *path) {
            return index;
        }
        let def = ColliderAssetDef::new(model.clone(), scene);
        self.colliders
            .push(ColliderDoc::new(path.clone(), def, true));
        self.colliders.len() - 1
    }
}

/// Names end up in file names, so they stay plain. `extra` lists more
/// characters that are fine.
fn check_name(name: &str, extra: &str) -> Result<()> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || extra.contains(c);
    if name.is_empty() || name.starts_with(['.', ' ']) || !name.chars().all(plain) {
        return Err("names may only contain letters, digits, _ and -".into());
    }
    Ok(())
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// External files a text gltf refers to.
/// A uri with every `%XX` turned back into its byte, as exporters write
/// spaces and letters beyond ascii.
fn percent_decoded(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| uri.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| uri.to_owned())
}

/// `folder/uri` with `.` and `..` gone, none when it leaves the project.
pub(crate) fn beside(folder: &str, uri: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in folder.split('/').chain(uri.split(['/', '\\'])) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

pub(crate) fn gltf_uris(text: &str) -> Vec<String> {
    let mut uris = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("\"uri\"") {
        rest = &rest[at + 5..];
        let Some(value) = rest
            .trim_start()
            .strip_prefix(':')
            .and_then(|rest| rest.trim_start().strip_prefix('"'))
        else {
            continue;
        };
        if let Some(end) = value.find('"') {
            let uri = &value[..end];
            if !uri.starts_with("data:") {
                uris.push(percent_decoded(uri));
            }
        }
    }
    uris
}

fn find_world_file(dir: &Path) -> Result<Option<String>> {
    let mut found: Vec<String> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(WORLD_EXTENSION))
        .collect();
    found.sort();
    Ok(found.into_iter().next())
}

pub(crate) fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    Ok(write_file(path, text.as_ref())?)
}

/// Ending of the sibling a file is written to before it takes the place of the file.
pub(crate) const TEMP_EXTENSION: &str = ".mge-tmp";

/// Writes a sibling first and moves it over the file, so a crash or a full disk never
/// leaves a half written file behind. The data is on the disk when this returns.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let folder = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(folder)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = folder.join(format!(".{name}{TEMP_EXTENSION}"));
    let written = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    fs::rename(&temp, path)?;
    if let Some(stamp) = stamp_of(path) {
        let mut written = WRITTEN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        written
            .get_or_insert_with(HashMap::new)
            .insert(path.to_path_buf(), stamp);
    }
    #[cfg(unix)]
    if let Ok(folder) = fs::File::open(folder) {
        let _ = folder.sync_all();
    }
    Ok(())
}

/// The files this editor wrote last, to tell its own writes from those of others.
static WRITTEN: std::sync::Mutex<Option<HashMap<PathBuf, FileStamp>>> = std::sync::Mutex::new(None);

/// Whether the file looks the way this editor wrote it last.
fn written_here(path: &Path, stamp: FileStamp) -> bool {
    let written = WRITTEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    written
        .as_ref()
        .and_then(|written| written.get(path))
        .is_some_and(|ours| *ours == stamp)
}

/// Reads a map with its terrain, `tick` hears of each tile and how many there are.
fn read_map(root: &Path, entry: &NamedRef, tick: &mut dyn FnMut(usize, usize)) -> Result<MapDoc> {
    let def = MapDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
    let mut doc = MapDoc::new(entry.name.clone(), entry.path.clone(), def, false);
    if let Some(terrain) = &doc.def.terrain {
        doc.field = TerrainField::new(terrain);
        for (at, tile) in terrain.tiles.iter().enumerate() {
            tick(at, terrain.tiles.len());
            let data = TerrainTile::decode(&fs::read(root.join(tile.path.as_str()))?)?;
            if data.fits(terrain.cells.max(1)) {
                doc.field.load(tile.coord, data);
            }
        }
        doc.settle_terrain(&[]);
    }
    Ok(doc)
}

fn read_prefab(root: &Path, entry: &NamedRef) -> Result<MapDoc> {
    let def = PrefabDef::decode(&fs::read(root.join(entry.path.as_str()))?)?;
    let (entities, variant) = open_variant(def, &mut |base| resolve_base(root, base, 0));
    let def = MapDef {
        entities,
        ..Default::default()
    };
    let mut doc = MapDoc::new(entry.name.clone(), entry.path.clone(), def, false);
    doc.variant = variant;
    Ok(doc)
}

/// Bases of variants this deep go round.
const MOST_BASES: usize = 8;

/// The whole entities of the prefab in `file`, its bases taken in.
fn resolve_base(root: &Path, file: &AssetRef, depth: usize) -> Result<Vec<EntityDef>> {
    if depth >= MOST_BASES {
        return Err(format!("the bases of {} go round", file.as_str()).into());
    }
    let def = PrefabDef::decode(&fs::read(root.join(file.as_str()))?)?;
    let Some(base) = &def.base else {
        return Ok(def.entities);
    };
    let base = PrefabDef {
        entities: resolve_base(root, base, depth + 1)?,
        ..Default::default()
    };
    Ok(mge_runtime::variant_entities(&[&def, &base]).into_owned())
}

/// The whole entities of a prefab and what makes it a variant, `base`
/// gives the whole entities of a base.
fn open_variant(
    def: PrefabDef,
    base: &mut dyn FnMut(&AssetRef) -> Result<Vec<EntityDef>>,
) -> (Vec<EntityDef>, Option<Variant>) {
    let Some(path) = def.base.clone() else {
        return (def.entities, None);
    };
    match base(&path) {
        Ok(seen) => {
            let whole = PrefabDef {
                entities: seen.clone(),
                ..Default::default()
            };
            let entities = mge_runtime::variant_entities(&[&def, &whole]).into_owned();
            let variant = Variant {
                base: path,
                seen,
                lost: None,
            };
            (entities, Some(variant))
        }
        Err(error) => {
            bevy::log::warn!(
                "the base {} of a prefab could not be read: {error}",
                path.as_str()
            );
            let variant = Variant {
                base: path,
                seen: Vec::new(),
                lost: Some(def.overrides),
            };
            (def.entities, Some(variant))
        }
    }
}

fn read_material(root: &Path, entry: &NamedRef) -> Result<MaterialDoc> {
    Ok(MaterialDoc {
        name: entry.name.clone(),
        path: entry.path.clone(),
        def: MaterialDef::decode(&fs::read(root.join(entry.path.as_str()))?)?,
        edited: None,
    })
}

/// Takes away the siblings that writes left behind when the editor ended in the middle.
pub(crate) fn clear_temps(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !name.starts_with('.') && name != "target" {
                clear_temps(&entry.path());
            }
        } else if name.starts_with('.') && name.ends_with(TEMP_EXTENSION) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn default_sun() -> EntityDef {
    let mut sun = EntityDef::new(mge_format::EntityId(1), "sun");
    sun.transform = TransformDef {
        rotation: bevy::math::Quat::from_euler(bevy::math::EulerRot::YXZ, -0.6, -0.9, 0.0),
        ..TransformDef::IDENTITY
    };
    sun.components.push(ComponentDef::Light(LightDef {
        kind: LightKind::Directional {
            illuminance: 10_000.0,
        },
        color: Rgba::WHITE,
        shadows: true,
    }));
    sun
}

impl Drop for Project {
    fn drop(&mut self) {
        // a save that is under way is never cut off
        if let Some((job, _)) = self.saving.take() {
            let _ = job.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{PrefabInstanceDef, PropertyValue};

    #[test]
    fn a_variant_follows_its_base_and_keeps_its_own_changes() {
        let dir = std::env::temp_dir().join(format!("mge_project_variant_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        let mut root = EntityDef::new(EntityId(1), "body");
        root.properties.insert("hp".into(), PropertyValue::Int(10));
        let wheel = {
            let mut wheel = EntityDef::new(EntityId(2), "wheel");
            wheel.parent = Some(EntityId(1));
            wheel
        };
        let base = project.add_prefab(vec![root, wheel]).unwrap();
        project.save().unwrap();
        let variant = project.add_variant(base).unwrap();
        assert!(project.prefabs[variant].variant.is_some());

        // the variant makes the body stronger and loses the wheel
        let doc = &mut project.prefabs[variant];
        doc.def.entities[0]
            .properties
            .insert("hp".into(), PropertyValue::Int(30));
        doc.def.entities.retain(|entity| entity.id != EntityId(2));
        doc.dirty = true;
        project.write_prefab(variant).unwrap();
        let file = project.prefabs[variant].prefab_def();
        assert!(file.entities.is_empty());
        assert_eq!(file.overrides.len(), 2);

        // the base gets a name and a new entity, the variant takes both
        let doc = &mut project.prefabs[base];
        doc.def.entities[0].name = "chassis".into();
        doc.def.entities.push(EntityDef::new(EntityId(3), "lamp"));
        doc.dirty = true;
        project.write_prefab(base).unwrap();
        project.sync_variants();
        let check = |project: &Project| {
            let entities = &project.prefabs[variant].def.entities;
            let names: Vec<_> = entities.iter().map(|entity| entity.name.as_str()).collect();
            assert_eq!(names, ["chassis", "lamp"]);
            assert_eq!(
                entities[0].properties.get("hp"),
                Some(&PropertyValue::Int(30))
            );
        };
        check(&project);
        project.save().unwrap();
        let reopened = Project::open(&dir).unwrap();
        check(&reopened);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prefab_reaches_what_it_holds_and_is_made_from() {
        let dir = std::env::temp_dir().join(format!("mge_project_reach_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        let inner = project
            .add_prefab(vec![EntityDef::new(EntityId(1), "inner")])
            .unwrap();
        let mut holder = EntityDef::new(EntityId(1), "holder");
        holder
            .components
            .push(ComponentDef::PrefabInstance(PrefabInstanceDef {
                prefab: project.prefabs[inner].path.clone(),
                overrides: Vec::new(),
            }));
        let outer = project.add_prefab(vec![holder]).unwrap();
        let variant = project.add_variant(outer).unwrap();
        let path = |index: usize| project.prefabs[index].path.clone();
        assert!(project.prefab_reaches(&path(outer), &path(inner)));
        assert!(project.prefab_reaches(&path(variant), &path(inner)));
        assert!(!project.prefab_reaches(&path(inner), &path(outer)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn creates_saves_and_reopens() {
        let dir = std::env::temp_dir().join(format!("mge_project_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let mut project = Project::open(&dir).unwrap();
        assert_eq!(project.maps.len(), 1);
        assert!(!project.is_dirty());

        let index = project.add_map(MapKind::D2);
        assert_eq!(project.maps[index].name, "map_2");
        project.save().unwrap();

        let reopened = Project::open(&dir).unwrap();
        assert_eq!(reopened.maps.len(), 2);
        assert_eq!(reopened.maps[1].def.kind, MapKind::D2);
        assert_eq!(reopened.world.default_map.as_deref(), Some("map_1"));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_interface_is_listed_in_the_world() {
        let dir = std::env::temp_dir().join(format!("mge_interface_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        let index = project.add_interface("hud").unwrap();
        assert!(project.add_interface("hud").is_err());
        assert_eq!(project.world.documents.len(), 1);
        assert_eq!(project.world.documents[0].name, "hud");
        assert!(dir.join("ui/hud.ui.ron").is_file());
        assert_eq!(project.interfaces[index].def.nodes.len(), 1);

        let reopened = Project::open(&dir).unwrap();
        assert_eq!(reopened.world.documents, project.world.documents);
        assert_eq!(reopened.interfaces[0].def, project.interfaces[index].def);

        project.rename_interface(index, "menu").unwrap();
        assert_eq!(project.world.documents[0].name, "menu");
        assert!(dir.join("ui/menu.ui.ron").is_file());
        assert!(!dir.join("ui/hud.ui.ron").exists());
        project.remove_interface(index).unwrap();
        assert!(project.world.documents.is_empty());
        assert!(!dir.join("ui/menu.ui.ron").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_effect_is_listed_in_the_world() {
        use mge_format::{EffectDef, EmitterDef};

        let dir = std::env::temp_dir().join(format!("mge_effect_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        let def = EffectDef {
            emitters: vec![EmitterDef::default()],
        };
        let index = project.add_effect("sparks", def.clone()).unwrap();
        assert!(project.add_effect("sparks", def).is_err());
        assert_eq!(project.world.documents.len(), 1);
        assert_eq!(project.world.documents[0].name, "sparks");
        assert!(dir.join("vfx/sparks.vfx.ron").is_file());

        let reopened = Project::open(&dir).unwrap();
        assert_eq!(reopened.world.documents, project.world.documents);
        assert_eq!(reopened.effects[0].def, project.effects[index].def);

        project.rename_effect(index, "embers").unwrap();
        assert_eq!(project.world.documents[0].name, "embers");
        assert!(dir.join("vfx/embers.vfx.ron").is_file());
        assert!(!dir.join("vfx/sparks.vfx.ron").exists());
        project.remove_effect(index).unwrap();
        assert!(project.world.documents.is_empty());
        assert!(!dir.join("vfx/embers.vfx.ron").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_cue_is_listed_in_the_world() {
        let dir = std::env::temp_dir().join(format!("mge_cue_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        let files = vec![AssetRef::new("assets/click.ogg")];
        let index = project.add_cue("click", files.clone()).unwrap();
        assert!(project.add_cue("click", Vec::new()).is_err());
        assert_eq!(project.world.documents[0].name, "click");
        assert!(dir.join("audio/click.cue.ron").is_file());

        let reopened = Project::open(&dir).unwrap();
        assert_eq!(reopened.world.documents, project.world.documents);
        assert_eq!(reopened.cues[0].def.files, files);

        // an edit can be taken back
        let doc = &mut project.cues[index];
        doc.checkpoint(false);
        doc.def.volume = 0.5;
        doc.undo();
        assert_eq!(doc.def.volume, 1.0);

        project.rename_cue(index, "tap").unwrap();
        assert_eq!(project.world.documents[0].name, "tap");
        assert!(dir.join("audio/tap.cue.ron").is_file());
        assert!(!dir.join("audio/click.cue.ron").exists());
        project.remove_cue(index).unwrap();
        assert!(project.world.documents.is_empty());
        assert!(!dir.join("audio/tap.cue.ron").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn adding_a_table_lists_it_in_the_world() {
        let dir = std::env::temp_dir().join(format!("mge_table_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut project = Project::open(&dir).unwrap();
        let index = project.add_table("generators").unwrap();
        assert!(project.add_table("generators").is_err());
        assert_eq!(project.world.documents.len(), 1);
        assert_eq!(project.world.documents[0].name, "generators");
        assert!(dir.join("tables/generators.table.ron").is_file());

        // listed on disk as well, a game that runs sees it at once
        let reopened = Project::open(&dir).unwrap();
        assert_eq!(reopened.world.documents, project.world.documents);
        assert_eq!(reopened.tables[0].def, project.tables[index].def);

        project.rename_table(index, "buildings").unwrap();
        assert_eq!(project.world.documents[0].name, "buildings");
        assert!(dir.join("tables/buildings.table.ron").is_file());
        assert!(!dir.join("tables/generators.table.ron").exists());
        project.remove_table(index).unwrap();
        assert!(project.world.documents.is_empty());
        assert!(!dir.join("tables/buildings.table.ron").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn changes_from_outside_are_read_or_held() {
        let dir = temp("outside");
        let mut project = Project::open(&dir).unwrap();
        project.save().unwrap();
        let path = project.maps[0].path.as_str().to_owned();
        let file = project.root.join(&path);
        // the own save is not taken for a change from outside
        project.maps[0].def.entities.clear();
        project.maps[0].dirty = true;
        project.save().unwrap();
        assert!(project.check_disk().is_empty());
        assert!(project.outside.is_empty());

        // something else writes the map while nothing is unsaved: it is read again
        let mut other = project.maps[0].def.clone();
        other.entities = vec![EntityDef::new(EntityId(902), "Read")];
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&file, other.to_ron().unwrap()).unwrap();
        assert_eq!(project.check_disk(), vec![path.clone()]);
        assert_eq!(project.maps[0].def.entities, other.entities);
        assert!(!project.is_dirty());

        // and again while the editor holds changes: the save leaves it out
        project.maps[0].def.entities = vec![EntityDef::new(EntityId(900), "Mine")];
        project.maps[0].dirty = true;
        other.entities = vec![EntityDef::new(EntityId(901), "Theirs")];
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&file, other.to_ron().unwrap()).unwrap();
        assert!(project.check_disk().is_empty());
        assert_eq!(project.outside.len(), 1);
        project.save().unwrap();
        assert!(fs::read_to_string(&file).unwrap().contains("Theirs"));
        assert!(project.is_dirty());

        // keeping the own one writes it on the next save
        project.settle_outside(&path, false).unwrap();
        project.save().unwrap();
        assert!(fs::read_to_string(&file).unwrap().contains("Mine"));
        assert!(project.check_disk().is_empty());
        assert!(project.outside.is_empty());
    }

    #[test]
    fn the_texts_of_a_document_are_what_its_file_quotes() {
        let found = strings_of(r#"(name: "a \"b\" c", file: "assets/x.png", n: 1, e: "")"#);
        let wanted = ["a \\\"b\\\" c", "assets/x.png", ""];
        assert_eq!(found, wanted.into_iter().map(str::to_owned).collect());
    }

    #[test]
    fn a_save_on_a_thread_writes_what_was_asked_for_last() {
        let dir = temp("save_thread");
        let mut project = Project::open(&dir).unwrap();
        project.add_map(MapKind::D2);
        project.start_save();
        // handed over, so nothing is unsaved while the thread writes
        assert!(!project.is_dirty());

        // an edit during the save is written by the save that follows
        let before = project.maps[0].def.entities.len();
        project.maps[0]
            .def
            .entities
            .push(EntityDef::new(EntityId(7), "late"));
        project.maps[0].dirty = true;
        project.start_save();
        project.finish_save().unwrap();
        assert!(!project.saving() && !project.is_dirty());

        let reopened = Project::open(&dir).unwrap();
        assert_eq!(reopened.maps.len(), 2);
        assert_eq!(reopened.maps[0].def.entities.len(), before + 1);
        drop(project);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_save_leaves_the_documents_unsaved() {
        let dir = temp("save_failed");
        let mut project = Project::open(&dir).unwrap();
        project.add_map(MapKind::D3);
        project.save().unwrap();

        // a folder in place of the first map, it can not be written over
        let file = dir.join(project.maps[0].path.as_str());
        fs::remove_file(&file).unwrap();
        fs::create_dir_all(file.join("in the way")).unwrap();
        project.maps[0].dirty = true;
        project.maps[1].dirty = true;
        assert!(project.save().is_err());
        // the map behind the one that failed was not written either
        assert!(project.maps[0].dirty && project.maps[1].dirty);

        fs::remove_dir_all(&file).unwrap();
        project.save().unwrap();
        assert!(!project.is_dirty() && file.is_file());
        drop(project);
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn a_bus_takes_its_cues_along() {
        use mge_format::AudioBus;
        let (mut editor, root) = crate::anim::tests::editor("buses");
        let project = &mut editor.project;
        let voices = project.add_bus();
        project.rename_bus(voices, "voices").unwrap();
        let shouts = project.add_bus();
        project.rename_bus(shouts, "shouts").unwrap();
        project.world.audio.buses[shouts].parent = AudioBus::Named("voices".into());
        let cue = project.add_cue("shout", Vec::new()).unwrap();
        project.cues[cue].def.bus = AudioBus::Named("shouts".into());

        // a name that is taken, or one of the built in buses, is refused
        assert!(project.rename_bus(shouts, "voices").is_err());
        assert!(project.rename_bus(shouts, "Music").is_err());
        assert!(project.rename_bus(shouts, " ").is_err());
        assert_eq!(project.world.audio.buses[shouts].name, "shouts");

        project.rename_bus(voices, "speech").unwrap();
        assert_eq!(
            project.world.audio.buses[shouts].parent,
            AudioBus::Named("speech".into())
        );
        project.rename_bus(shouts, "yells").unwrap();
        assert_eq!(project.cues[cue].def.bus, AudioBus::Named("yells".into()));

        // what played into a bus that goes plays into what it played into
        project.remove_bus(voices);
        assert_eq!(project.world.audio.buses.len(), 1);
        assert_eq!(project.world.audio.buses[0].parent, AudioBus::Effects);
        project.remove_bus(0);
        assert_eq!(project.cues[cue].def.bus, AudioBus::Effects);
        assert!(project.world.audio.problem().is_none());
        assert!(project.world_dirty);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn gltf_uris_are_decoded_and_resolved() {
        assert_eq!(
            percent_decoded("my%20t%C3%A4xture%28a%29.png"),
            "my täxture(a).png"
        );
        // a lone or broken escape stays as it is
        assert_eq!(percent_decoded("100%"), "100%");
        assert_eq!(percent_decoded("a%zz"), "a%zz");
        assert_eq!(
            beside("models/car", "../textures/a.png").as_deref(),
            Some("models/textures/a.png")
        );
        assert_eq!(
            beside("models", "./a\\b.png").as_deref(),
            Some("models/a/b.png")
        );
        assert_eq!(beside("models", "../../a.png"), None);
    }
}
