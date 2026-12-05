//! A world project on disk: the manifest plus its map documents.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use bevy::math::{IVec2, Vec3};
use mge_format::{
    AnimClipDef, AnimatorDef, AssetRef, ColliderAssetDef, ComponentDef, CustomMaterialDef,
    Document, EntityDef, LightDef, LightKind, LodAssetDef, LodMeshesDef, LodPartMesh, LodSource,
    MapDef, MapKind, MaterialDef, NamedRef, PrefabDef, References, Rgba, RigDef, ShaderParam,
    TerrainDef, TerrainTile, TerrainTileRef, TransformDef, WorldDef,
};
use mge_runtime::{SKY_TEMPLATE_SHADER, TEMPLATE_SHADER, terrain::TerrainField};

use crate::history::History;
use crate::undo_tree::UndoTree;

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

pub fn is_clip(file: &str) -> bool {
    file.ends_with(CLIP_EXTENSION)
}

pub fn is_model(file: &str) -> bool {
    has_extension(file, &MODEL_EXTENSIONS)
}

/// Project files a picker offers, by kind.
#[derive(Debug, Default)]
pub struct AssetKinds {
    pub models: Vec<String>,
    pub images: Vec<String>,
    pub shaders: Vec<String>,
}

impl AssetKinds {
    fn of(files: &[String]) -> Self {
        let pick = |extensions: &[&str]| {
            let files = files.iter().filter(|file| has_extension(file, extensions));
            files.cloned().collect()
        };
        Self {
            models: pick(&MODEL_EXTENSIONS),
            images: pick(&IMAGE_EXTENSIONS),
            shaders: pick(&SHADER_EXTENSIONS),
        }
    }
}

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(crate) const WORLD_EXTENSION: &str = ".world.ron";
const COLLIDER_EXTENSION: &str = ".collider.ron";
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

type FileStamp = (std::time::SystemTime, u64);

fn stamp_of(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Name and extension of a file, "idle.anim.ron" -> ("idle", "anim.ron").
pub fn split_file_name(base: &str) -> (&str, &str) {
    for extension in [CLIP_EXTENSION, ANIMATOR_EXTENSION] {
        if let Some(stem) = base.strip_suffix(extension) {
            return (stem, &extension[1..]);
        }
    }
    base.rsplit_once('.').unwrap_or((base, ""))
}

const ANIMATOR_UNDO: usize = 64;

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

/// An animator that was opened.
pub struct AnimatorDoc {
    pub path: AssetRef,
    pub def: AnimatorDef,
    pub dirty: bool,
    /// Counts up with every change, a preview that runs starts over by it.
    pub revision: u32,
    undo: Vec<AnimatorDef>,
    redo: Vec<AnimatorDef>,
    edited: Option<Instant>,
}

impl AnimatorDoc {
    pub fn new(path: AssetRef, def: AnimatorDef) -> Self {
        Self {
            path,
            def,
            dirty: false,
            revision: 0,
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
    /// Set when the rules changed and the shapes have to be generated again.
    pub stale: Option<Instant>,
    /// Parts the last bake gave no shapes for.
    pub warnings: Vec<String>,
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
            stale: None,
            warnings: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            edited: None,
        };
        doc.rewire();
        doc
    }

    /// Draws the outlines again after the baked shapes changed.
    pub fn rewire(&mut self) {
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

const LOD_EXTENSION: &str = ".lod.ron";
const LOD_MESH_EXTENSION: &str = ".lodmesh.bin";
const RIG_EXTENSION: &str = ".rig.ron";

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
        }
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
    /// Animation clips that were opened.
    pub clips: Vec<ClipDoc>,
    /// Animators that were opened.
    pub animators: Vec<AnimatorDoc>,
    /// Rigs of the models that were animated.
    pub rigs: Vec<RigDoc>,
    /// Files below `assets`, relative to `root`.
    pub assets: Vec<String>,
    /// The same files by kind, the pickers read them every frame.
    pub kinds: AssetKinds,
    /// Counts up whenever `assets` changed.
    pub scans: u32,
    pub world_dirty: bool,
}

impl Project {
    /// Opens the project in `path`, a folder or a world file. An empty or
    /// missing folder becomes a new project.
    pub fn open(path: &Path) -> Result<Self> {
        let (root, world_file) = if path.is_file() {
            let root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            (root, Some(file.into_owned()))
        } else {
            fs::create_dir_all(path)?;
            (path.to_path_buf(), find_world_file(path)?)
        };
        let root = root.canonicalize()?;
        match world_file {
            Some(world_file) => Self::load(root, world_file),
            None => Self::create(root),
        }
    }

    /// Whether `path` is a folder with a world manifest.
    pub fn is_project(path: &Path) -> bool {
        path.is_dir() && matches!(find_world_file(path), Ok(Some(_)))
    }

    fn load(root: PathBuf, world_file: String) -> Result<Self> {
        let world = WorldDef::decode(&fs::read(root.join(&world_file))?)?;
        let mut maps = Vec::new();
        for map in &world.maps {
            let def = MapDef::decode(&fs::read(root.join(map.path.as_str()))?)?;
            let mut doc = MapDoc::new(map.name.clone(), map.path.clone(), def, false);
            if let Some(terrain) = &doc.def.terrain {
                doc.field = TerrainField::new(terrain);
                for tile in &terrain.tiles {
                    let data = TerrainTile::decode(&fs::read(root.join(tile.path.as_str()))?)?;
                    if data.fits(terrain.cells) {
                        doc.field.load(tile.coord, data);
                    }
                }
                doc.settle_terrain(&[]);
            }
            maps.push(doc);
        }
        let mut prefabs = Vec::new();
        for prefab in &world.prefabs {
            let def = PrefabDef::decode(&fs::read(root.join(prefab.path.as_str()))?)?;
            let def = MapDef {
                entities: def.entities,
                ..Default::default()
            };
            prefabs.push(MapDoc::new(
                prefab.name.clone(),
                prefab.path.clone(),
                def,
                false,
            ));
        }
        let mut materials = Vec::new();
        for material in &world.materials {
            let def = MaterialDef::decode(&fs::read(root.join(material.path.as_str()))?)?;
            materials.push(MaterialDoc {
                name: material.name.clone(),
                path: material.path.clone(),
                def,
                edited: None,
            });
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
            clips: Vec::new(),
            animators: Vec::new(),
            rigs: Vec::new(),
            assets: Vec::new(),
            kinds: AssetKinds::default(),
            scans: 0,
            world_dirty: false,
        };
        if project.maps.is_empty() {
            project.add_map(MapKind::D3);
        }
        project.scan_assets();
        Ok(project)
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
            clips: Vec::new(),
            animators: Vec::new(),
            rigs: Vec::new(),
            assets: Vec::new(),
            kinds: AssetKinds::default(),
            scans: 0,
            world_dirty: true,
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
        self.maps.len() - 1
    }

    /// Renames a map together with its file.
    pub fn rename_map(&mut self, index: usize, name: &str) -> Result<()> {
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
        if self.maps.len() < 2 {
            return Err("a world needs at least one map".into());
        }
        let map = self.maps.remove(index);
        self.world.maps.remove(index);
        if self.world.default_map.as_deref() == Some(map.name.as_str()) {
            self.world.default_map = self.maps.first().map(|map| map.name.clone());
        }
        let file = self.root.join(map.path.as_str());
        if file.exists() {
            fs::remove_file(file)?;
        }
        for coord in map.field.coords().into_iter().chain(map.dirty_tiles) {
            let tile = self
                .root
                .join(TerrainDef::tile_path(&map.name, coord).as_str());
            if tile.exists() {
                fs::remove_file(tile)?;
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
        let name = (1..)
            .map(|n| format!("prefab_{n}"))
            .find(|name| self.prefabs.iter().all(|prefab| &prefab.name != name))
            .expect("a free prefab name always exists");
        let path = AssetRef::new(format!("prefabs/{name}.prefab.ron"));
        let def = PrefabDef { entities };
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
        Ok(self.prefabs.len() - 1)
    }

    /// Writes a prefab if it has unsaved changes.
    pub fn write_prefab(&mut self, index: usize) -> Result<()> {
        let prefab = &mut self.prefabs[index];
        if prefab.dirty {
            let def = PrefabDef {
                entities: prefab.def.entities.clone(),
            };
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
        Ok(self.materials.len() - 1)
    }

    /// Adds a material together with a new shader made from the template.
    pub fn add_shader_material(&mut self) -> Result<usize> {
        let shader = (1..)
            .map(|n| format!("assets/shaders/shader_{n}.wesl"))
            .find(|path| !self.root.join(path).exists())
            .expect("a free shader name always exists");
        write(&self.root.join(&shader), TEMPLATE_SHADER)?;
        self.scan_assets();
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
        let shader = (1..)
            .map(|n| format!("assets/shaders/sky_{n}.wesl"))
            .find(|path| !self.root.join(path).exists())
            .expect("a free shader name always exists");
        write(&self.root.join(&shader), SKY_TEMPLATE_SHADER)?;
        self.scan_assets();
        Ok(AssetRef::new(shader))
    }

    /// Deletes a material and clears every reference to it.
    pub fn remove_material(&mut self, index: usize) -> Result<()> {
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
        }
        self.remove_file(&material.path)
    }

    /// Deletes a prefab that is not placed anywhere.
    pub fn remove_prefab(&mut self, index: usize) -> Result<()> {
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
        self.world.prefabs.retain(|entry| entry.path != path);
        self.remove_file(&path)
    }

    /// Deletes an imported file that nothing refers to.
    pub fn remove_asset(&mut self, file: &str) -> Result<()> {
        let quoted = format!("\"{file}\"");
        for doc in self.maps.iter().chain(&self.prefabs) {
            if doc.def.to_ron()?.contains(&quoted) {
                return Err(format!("it is still used by {}", doc.name).into());
            }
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
            let open = self.animators.iter().any(|doc| doc.path.as_str() == other);
            let text = fs::read_to_string(self.root.join(other)).unwrap_or_default();
            if !open && text.contains(&quoted) {
                return Err(format!("it is still used by {other}").into());
            }
        }
        fs::remove_file(self.root.join(file))?;
        // what is open of it must not come back with the next save
        for doc in &mut self.clips {
            if doc.path.as_str() == file {
                doc.dirty = false;
                doc.disk = Disk::Gone;
            }
        }
        self.assets.retain(|other| other != file);
        self.kinds = AssetKinds::of(&self.assets);
        self.scans = self.scans.wrapping_add(1);
        Ok(())
    }

    /// Renames a material and its file, everything using it follows.
    pub fn rename_material(&mut self, index: usize, name: &str) -> Result<()> {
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
    pub fn rename_asset(&mut self, file: &str, name: &str) -> Result<String> {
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
                .any(|uri| format!("{home}/{uri}") == file)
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
        self.scan_assets();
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
        for doc in self.maps.iter_mut().chain(&mut self.prefabs) {
            let mut changed = false;
            doc.def.visit_refs(&mut |reference| {
                if reference == old {
                    *reference = new.clone();
                    changed = true;
                }
            });
            doc.dirty |= changed;
            doc.history.redirect(old, new);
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
                || self.animators.iter().any(|doc| doc.path.as_str() == file);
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
    fn remove_file(&mut self, path: &AssetRef) -> Result<()> {
        let file = self.root.join(path.as_str());
        if file.exists() {
            fs::remove_file(file)?;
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
        let material = &mut self.materials[index];
        material.edited = None;
        write(
            &self.root.join(material.path.as_str()),
            &material.def.to_ron()?,
        )?;
        Ok(material.path.clone())
    }

    /// Copies a file to a path inside the project. A text gltf takes the
    /// files it points to along.
    pub fn copy_in(&self, source: &Path, target: &str) -> Result<()> {
        let target = self.root.join(target);
        let dir = target.parent().ok_or("no target folder")?;
        fs::create_dir_all(dir)?;
        if !same_file(source, &target) {
            fs::copy(source, &target)?;
        }
        if source.extension().is_some_and(|ext| ext == "gltf") {
            let from = source.parent().unwrap_or(Path::new("."));
            for uri in gltf_uris(&fs::read_to_string(source)?) {
                let relative = Path::new(&uri);
                // only files next to or below the gltf are taken along
                if relative.is_absolute() || uri.contains("..") {
                    continue;
                }
                let target = dir.join(relative);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                if !same_file(&from.join(relative), &target) {
                    fs::copy(from.join(relative), target)?;
                }
            }
        }
        Ok(())
    }

    /// How often maps, prefabs and materials name each file.
    pub fn usage(&self) -> HashMap<String, u32> {
        let mut uses = HashMap::new();
        let mut count = |refs: Vec<AssetRef>| {
            for reference in refs {
                *uses.entry(reference.0).or_insert(0) += 1;
            }
        };
        for doc in self.maps.iter().chain(&self.prefabs) {
            count(doc.def.refs());
        }
        for doc in &self.materials {
            count(doc.def.refs());
        }
        uses
    }

    /// Reads the list of files below `assets` again.
    pub fn scan_assets(&mut self) {
        let mut found = Vec::new();
        let mut pending = vec![self.root.join("assets")];
        while let Some(dir) = pending.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.filter_map(|entry| entry.ok()) {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else if let Ok(relative) = path.strip_prefix(&self.root) {
                    found.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        // collider files are documents, they open in their own workspace
        let (colliders, files): (Vec<String>, Vec<String>) = found
            .into_iter()
            .partition(|file| file.ends_with(COLLIDER_EXTENSION));
        // so are the detail levels, their geometry is not an asset to pick at all
        let (lods, files): (Vec<String>, Vec<String>) = files
            .into_iter()
            .filter(|file| !file.ends_with(LOD_MESH_EXTENSION) && !file.ends_with(RIG_EXTENSION))
            .partition(|file| file.ends_with(LOD_EXTENSION));
        self.assets = files;
        self.kinds = AssetKinds::of(&self.assets);
        self.scans = self.scans.wrapping_add(1);
        self.check_clips();
        for file in colliders {
            if self.colliders.iter().any(|doc| doc.path.as_str() == file) {
                continue;
            }
            let def = fs::read(self.root.join(&file))
                .ok()
                .and_then(|bytes| ColliderAssetDef::decode(&bytes).ok());
            if let Some(def) = def {
                self.colliders
                    .push(ColliderDoc::new(AssetRef::new(file), def, false));
            }
        }
        for file in lods {
            if self.lods.iter().any(|doc| doc.path.as_str() == file) {
                continue;
            }
            let path = AssetRef::new(file);
            let def = fs::read(self.root.join(path.as_str()))
                .ok()
                .and_then(|bytes| LodAssetDef::decode(&bytes).ok());
            let Some(def) = def else {
                continue;
            };
            let meshes = fs::read(self.root.join(LodAssetDef::meshes_path(&path).as_str()))
                .ok()
                .and_then(|bytes| LodMeshesDef::decode(&bytes).ok())
                .unwrap_or_default();
            self.lods.push(LodDoc::new(path, def, meshes, false));
        }
    }

    pub fn is_dirty(&self) -> bool {
        let unsaved = |doc: &MapDoc| doc.dirty || !doc.dirty_tiles.is_empty();
        self.world_dirty
            || self.maps.iter().chain(&self.prefabs).any(unsaved)
            || self.colliders.iter().any(|doc| doc.dirty)
            || self.lods.iter().any(|doc| doc.dirty)
            || self.clips.iter().any(|doc| doc.dirty)
            || self.animators.iter().any(|doc| doc.dirty)
            || self.rigs.iter().any(|doc| doc.dirty)
    }

    /// Writes everything that changed.
    pub fn save(&mut self) -> Result<()> {
        if self.world_dirty {
            write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
            self.world_dirty = false;
        }
        for index in 0..self.maps.len() {
            self.save_map(index)?;
        }
        for index in 0..self.prefabs.len() {
            self.write_prefab(index)?;
        }
        for doc in &mut self.colliders {
            if doc.dirty {
                write(&self.root.join(doc.path.as_str()), doc.def.to_ron()?)?;
                doc.dirty = false;
            }
        }
        for doc in &mut self.lods {
            if doc.dirty {
                let meshes = LodAssetDef::meshes_path(&doc.path);
                write(&self.root.join(meshes.as_str()), doc.meshes.to_bytes()?)?;
                write(&self.root.join(doc.path.as_str()), doc.def.to_ron()?)?;
                doc.dirty = false;
            }
        }
        for doc in &mut self.clips {
            // one that something else wrote waits for the choice which of the two stays
            if doc.dirty && !matches!(doc.disk, Disk::Changed | Disk::Broken) {
                let file = self.root.join(doc.path.as_str());
                write(&file, doc.def.to_ron()?)?;
                doc.dirty = false;
                doc.stamp = stamp_of(&file);
                doc.disk = Disk::Same;
            }
        }
        for doc in &mut self.animators {
            if doc.dirty {
                write(&self.root.join(doc.path.as_str()), doc.def.to_ron()?)?;
                doc.dirty = false;
            }
        }
        for doc in &mut self.rigs {
            if doc.dirty {
                // the bones go along, a game does not read the model of a clip for them
                let model = self.root.join(doc.def.model.as_str());
                if let Ok(bones) = crate::gltf_anim::rig_bones(&model, doc.def.scene) {
                    doc.def.skeleton = bones;
                }
                write(&self.root.join(doc.path.as_str()), doc.def.to_ron()?)?;
                doc.dirty = false;
            }
        }
        Ok(())
    }

    /// Index of the rig of `model`, read from its file or new. A new one is written once it changes.
    pub fn rig(&mut self, model: &AssetRef, scene: u32) -> usize {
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
        let doc = &mut self.clips[index];
        let file = self.root.join(doc.path.as_str());
        write(&file, doc.def.to_ron()?)?;
        doc.dirty = false;
        doc.stamp = stamp_of(&file);
        doc.disk = Disk::Same;
        self.scan_assets();
        Ok(())
    }

    /// Index of the animator stored at `path`, read from disk when it is not open yet.
    pub fn animator(&mut self, path: &AssetRef) -> Result<usize> {
        if let Some(index) = self.animators.iter().position(|doc| doc.path == *path) {
            return Ok(index);
        }
        let bytes = fs::read(self.root.join(path.as_str()))?;
        let def = AnimatorDef::decode(&bytes)?;
        self.animators.push(AnimatorDoc::new(path.clone(), def));
        Ok(self.animators.len() - 1)
    }

    /// Makes an animator for a model, with one state for each clip that was imported with it.
    pub fn new_animator(&mut self, model: Option<&AssetRef>) -> Result<usize> {
        let stem = model.map_or("new", |model| {
            let file = model.as_str().rsplit('/').next().unwrap_or_default();
            file.split('.').next().unwrap_or_default()
        });
        let taken = |path: &str| {
            self.root.join(path).exists()
                || self.animators.iter().any(|doc| doc.path.as_str() == path)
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
        self.animators
            .push(AnimatorDoc::new(AssetRef::new(path), def));
        self.scan_assets();
        Ok(self.animators.len() - 1)
    }

    /// Index of a new clip for `model`, written to a file no other one has.
    pub fn new_clip(&mut self, model: Option<&AssetRef>) -> Result<usize> {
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
        let mut doc = ClipDoc::new(AssetRef::new(path), def, false);
        doc.stamp = stamp_of(&file);
        self.clips.push(doc);
        self.scan_assets();
        Ok(self.clips.len() - 1)
    }

    /// Index of the detail level file at `path`, a new one is made for `model`.
    pub fn lod(&mut self, path: &AssetRef, model: &AssetRef, scene: u32) -> usize {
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
                uris.push(uri.replace("%20", " "));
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

fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // write to a sibling first so a crash never leaves a half written document
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text.as_ref())?;
    fs::rename(&tmp, path)?;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
