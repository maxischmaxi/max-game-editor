//! Bakes a project into the folder a game ships: binary documents plus only
//! the raw files they reference.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

use bevy::prelude::*;
use mge_format::{
    AnimClipDef, AnimatorDef, AssetRef, BehaviorDef, ColliderAssetDef, ComponentDef, Document,
    ImportDef, LodAssetDef, LodMeshesDef, MapDef, MaterialDef, PrefabDef, References, RigDef,
    TerrainTile, WorldDef,
};
use mge_runtime::texture::{
    TEXTURE_EXTENSION, TextureCoding, level_sizes, texture_levels, write_texture,
};
use rayon::prelude::*;

use crate::{
    glb_textures::{self, Use},
    gltf_anim,
    jobs::{Job, Progress},
    project::{self, Project, Result, gltf_uris, same_file},
    state::Editor,
};

#[derive(Debug, Default, PartialEq)]
pub struct ExportReport {
    pub documents: usize,
    pub files: usize,
    /// Referenced files that do not exist in the project.
    pub missing: Vec<String>,
}

impl ExportReport {
    pub fn summary(&self) -> String {
        let mut text = format!(
            "exported {} documents, {} files",
            self.documents, self.files
        );
        if !self.missing.is_empty() {
            text += &format!(", missing: {}", self.missing.join(", "));
        }
        text
    }
}

/// The texture slots of a material, with whether they hold color.
/// What a texture of a material holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Color,
    Data,
    /// The normal map of the surface, two channels are enough for it.
    Normal,
}

impl Kind {
    fn srgb(self) -> bool {
        self == Self::Color
    }

    /// Part of the file name, the same file can be color in one material and data in another.
    fn space(self, compress: bool) -> &'static str {
        match self {
            Self::Color => "srgb",
            Self::Normal if compress => "normal",
            Self::Data | Self::Normal => "linear",
        }
    }
}

/// Name of the baked file of a texture.
fn baked_name(texture: &str, kind: Kind, compress: bool) -> String {
    Path::new(texture)
        .with_extension(format!("{}.{TEXTURE_EXTENSION}", kind.space(compress)))
        .to_string_lossy()
        .replace('\\', "/")
}

/// Rgba pixels of a level cut into whole blocks, edges repeat.
fn padded(level: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
    let (wide, high) = (width.next_multiple_of(4), height.next_multiple_of(4));
    if (wide, high) == (width, height) {
        return (level.to_vec(), wide, high);
    }
    let mut pixels = Vec::with_capacity(wide * high * 4);
    for y in 0..high {
        let row = y.min(height - 1) * width;
        for x in 0..wide {
            let at = (row + x.min(width - 1)) * 4;
            pixels.extend_from_slice(&level[at..at + 4]);
        }
    }
    (pixels, wide, high)
}

/// All levels of a texture as blocks.
fn blocks(chain: &[u8], width: u32, height: u32, kind: Kind) -> (TextureCoding, Vec<u8>) {
    let coding = match kind {
        Kind::Normal => TextureCoding::Bc5,
        Kind::Color | Kind::Data => TextureCoding::Bc7,
    };
    let opaque = chain.chunks_exact(4).all(|pixel| pixel[3] == 255);
    let settings = if opaque {
        intel_tex_2::bc7::opaque_basic_settings()
    } else {
        intel_tex_2::bc7::alpha_basic_settings()
    };
    let mut packed = Vec::new();
    let mut start = 0;
    for (width, height) in level_sizes(width, height) {
        let (width, height) = (width as usize, height as usize);
        let len = width * height * 4;
        let (pixels, wide, high) = padded(&chain[start..start + len], width, height);
        start += len;
        match coding {
            TextureCoding::Bc5 => {
                let pairs: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[0], p[1]]).collect();
                packed.extend(intel_tex_2::bc5::compress_blocks(&intel_tex_2::RgSurface {
                    data: &pairs,
                    width: wide as u32,
                    height: high as u32,
                    stride: wide as u32 * 2,
                }));
            }
            _ => packed.extend(intel_tex_2::bc7::compress_blocks(
                &settings,
                &intel_tex_2::RgbaSurface {
                    data: &pixels,
                    width: wide as u32,
                    height: high as u32,
                    stride: wide as u32 * 4,
                },
            )),
        }
    }
    (coding, packed)
}

/// File contents of the baked texture of a source, `None` when it stays as it is.
fn bake_file(source: &Path, kind: Kind, compress: bool) -> Option<Vec<u8>> {
    bake_image(image::open(source).ok()?, kind, compress)
}

/// The same of a picture that is read already.
fn bake_image(source: image::DynamicImage, kind: Kind, compress: bool) -> Option<Vec<u8>> {
    if !matches!(
        source,
        image::DynamicImage::ImageRgb8(_) | image::DynamicImage::ImageRgba8(_)
    ) {
        return None;
    }
    let pixels = source.into_rgba8();
    let (width, height) = pixels.dimensions();
    let chain = texture_levels(pixels.into_raw(), width, height, kind.srgb())?;
    if compress && TextureCoding::Bc7.fits(width, height) {
        let (coding, packed) = blocks(&chain, width, height, kind);
        return write_texture(coding, &packed, width, height, kind.srgb());
    }
    write_texture(TextureCoding::Rgba8, &chain, width, height, kind.srgb())
}

fn texture_slots(def: &mut MaterialDef) -> [(&mut Option<AssetRef>, Kind); 7] {
    let def = def.base_mut();
    [
        (&mut def.base_color_texture, Kind::Color),
        (&mut def.emissive_texture, Kind::Color),
        (&mut def.metallic_roughness_texture, Kind::Data),
        (&mut def.normal_map_texture, Kind::Normal),
        (&mut def.occlusion_texture, Kind::Data),
        (&mut def.detail.color_texture, Kind::Color),
        (&mut def.detail.normal_texture, Kind::Data),
    ]
}

struct Exporter<'a> {
    root: &'a Path,
    target: &'a Path,
    progress: &'a Progress,
    raw: BTreeSet<String>,
    /// Textures written with their mip chain, they have no source to copy.
    baked: BTreeSet<String>,
    /// Textures go into blocks the gpu reads.
    compress: bool,
    /// Textures that keep their pixels, the terrain reads them.
    plain: BTreeSet<String>,
    report: ExportReport,
}

impl Exporter<'_> {
    /// Writes the binary variant of a document and notes its raw references.
    fn document<D: Document + References>(&mut self, path: &AssetRef, def: D) -> Result<()> {
        self.document_then(path, def, |_| {})
    }

    /// Like [`Self::document`], `then` changes it after its references were noted.
    fn document_then<D: Document + References>(
        &mut self,
        path: &AssetRef,
        mut def: D,
        then: impl FnOnce(&mut D),
    ) -> Result<()> {
        def.visit_refs(&mut |reference| {
            if reference.is_document() {
                *reference = reference.to_binary();
            } else if !reference.0.is_empty() && !self.baked.contains(&reference.0) {
                self.raw.insert(reference.0.clone());
            }
        });
        then(&mut def);
        let file = self.target.join(path.to_binary().as_str());
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(file, def.to_bytes()?)?;
        self.report.documents += 1;
        self.progress.step();
        Ok(())
    }

    /// A document as it is open, else as it is on disk. Notes it as missing when it is neither.
    fn stored<D: Document + Clone>(&mut self, open: Option<&D>, path: &AssetRef) -> Option<D> {
        let def = match open {
            Some(def) => Some(def.clone()),
            None => fs::read(self.root.join(path.as_str()))
                .ok()
                .and_then(|bytes| D::decode(&bytes).ok()),
        };
        if def.is_none() {
            self.report.missing.push(path.0.clone());
        }
        def
    }

    /// Writes the textures of all materials with their mip chain, on all cores.
    ///
    /// Sources that are not plain 8 bit color images are left out.
    ///
    /// `terrain` are the materials of terrain layers, the terrain mixes their pixels itself.
    fn bake_all(
        &mut self,
        materials: &mut [(AssetRef, MaterialDef)],
        terrain: &BTreeSet<&str>,
    ) -> Result<()> {
        for (path, def) in materials.iter_mut() {
            if !terrain.contains(path.as_str()) {
                continue;
            }
            for (slot, _) in texture_slots(def) {
                if let Some(texture) = slot {
                    self.plain.insert(texture.as_str().to_owned());
                }
            }
        }
        let mut wanted = BTreeSet::new();
        for (_, def) in materials {
            for (slot, kind) in texture_slots(def) {
                let Some(texture) = slot else {
                    continue;
                };
                let inside = Path::new(texture.as_str())
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)));
                if inside {
                    wanted.insert((texture.as_str().to_owned(), kind));
                }
            }
        }
        let (root, target, plain) = (self.root, self.target, &self.plain);
        let (progress, compress) = (self.progress, self.compress);
        let written: Vec<Result<Option<String>>> = wanted
            .into_par_iter()
            .map(|(texture, kind)| {
                let compress = compress && !plain.contains(&texture);
                let file = bake_file(&root.join(&texture), kind, compress);
                progress.step();
                let Some(file) = file else {
                    return Ok(None);
                };
                let baked = baked_name(&texture, kind, compress);
                let path = target.join(&baked);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(path, file)?;
                Ok(Some(baked))
            })
            .collect();
        for baked in written {
            if let Some(baked) = baked? {
                self.report.files += 1;
                self.baked.insert(baked);
            }
        }
        Ok(())
    }

    /// Import settings a game reads: the sources stay with the project and a
    /// baked texture takes the settings of the picture it came from.
    fn imports(&self, imports: &BTreeMap<AssetRef, ImportDef>) -> BTreeMap<AssetRef, ImportDef> {
        let mut out = BTreeMap::new();
        for (path, import) in imports {
            let import = ImportDef {
                source: None,
                ..import.clone()
            };
            if import.is_plain() {
                continue;
            }
            let stem = Path::new(path.as_str()).with_extension("");
            let stem = stem.to_string_lossy().replace('\\', "/");
            for baked in &self.baked {
                // `textures/rock.png` becomes `textures/rock.srgb.mgetex`
                let rest = baked
                    .strip_prefix(stem.as_str())
                    .and_then(|rest| rest.strip_prefix('.'));
                if rest.is_some_and(|rest| rest.split('.').count() == 2) {
                    out.insert(AssetRef::new(baked), import.clone());
                }
            }
            out.insert(path.clone(), import);
        }
        out
    }

    /// Points the textures of a material at their baked files.
    fn bake_textures(&mut self, def: &mut MaterialDef) {
        for (slot, kind) in texture_slots(def) {
            let Some(texture) = slot else {
                continue;
            };
            let compress = self.compress && !self.plain.contains(texture.as_str());
            let baked = baked_name(texture.as_str(), kind, compress);
            if self.baked.contains(&baked) {
                *texture = AssetRef::new(&baked);
            }
        }
    }

    /// Writes a model with its pictures as textures of blocks beside it.
    /// False when it has none that can be packed, it is copied as it is then.
    fn model(&mut self, source: &Path, file: &Path) -> Result<bool> {
        let (Some(name), Some(folder)) = (
            file.file_name().and_then(|name| name.to_str()),
            file.parent(),
        ) else {
            return Ok(false);
        };
        let bake = |bytes: &[u8], used: Use| {
            let picture = image::load_from_memory(bytes).ok()?;
            // blocks are four pixels wide, a picture that is not stays in the model
            if !TextureCoding::Bc7.fits(picture.width(), picture.height()) {
                return None;
            }
            // the materials of a model read all three channels of a normal map
            let kind = match used {
                Use::Color => Kind::Color,
                Use::Data => Kind::Data,
            };
            let extension = format!("{}.{TEXTURE_EXTENSION}", kind.space(true));
            Some((extension, bake_image(picture, kind, true)?))
        };
        let Some(split) = glb_textures::split(&fs::read(source)?, name, &bake) else {
            return Ok(false);
        };
        fs::write(file, split.glb)?;
        self.report.files += 1;
        for (name, contents) in split.files {
            fs::write(folder.join(name), contents)?;
            self.report.files += 1;
        }
        Ok(true)
    }

    fn copy(&mut self, relative: &str) -> Result<()> {
        self.progress.step();
        let inside = Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let source = self.root.join(relative);
        if !inside || !source.is_file() {
            self.report.missing.push(relative.to_owned());
            return Ok(());
        }
        let file = self.target.join(relative);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        if self.compress && relative.ends_with(".glb") && self.model(&source, &file)? {
            return Ok(());
        }
        fs::copy(source, file)?;
        self.report.files += 1;
        Ok(())
    }
}

/// Folder of the pictures of keys and buttons, as the runtime looks for them.
const GLYPHS: &str = "ui/glyphs";

/// The rig of the model a clip was made for, with its bones and its body parts, guessed from
/// the names of the bones when nobody named them. None when the model is no skeleton with body
/// parts or cannot be read.
fn rig_of(root: &Path, rigs: &[(AssetRef, RigDef)], model: &AssetRef) -> Option<RigDef> {
    let path = RigDef::path_for(model);
    let mut rig = match open(rigs, &path) {
        Some(def) => def.clone(),
        None => fs::read(root.join(path.as_str()))
            .ok()
            .and_then(|bytes| RigDef::decode(&bytes).ok())
            .unwrap_or_else(|| RigDef::new(model.clone(), 0)),
    };
    let file = root.join(model.as_str());
    rig.skeleton = gltf_anim::rig_bones(&file, rig.scene).ok()?;
    if rig.humanoid.is_empty() {
        let names: Vec<String> = rig.skeleton.iter().map(|bone| bone.name.clone()).collect();
        rig.humanoid = mge_anim::guess_humanoid(&names);
    }
    (!rig.humanoid.is_empty()).then_some(rig)
}

/// The document of an open file.
fn open<'a, D>(docs: &'a [(AssetRef, D)], path: &AssetRef) -> Option<&'a D> {
    docs.iter().find(|(at, _)| at == path).map(|(_, def)| def)
}

/// What an export reads of a project, copied so a thread can write it while the editor goes on.
pub struct Snapshot {
    root: PathBuf,
    world_file: String,
    world: WorldDef,
    maps: Vec<(AssetRef, MapDef)>,
    tiles: Vec<(AssetRef, TerrainTile)>,
    prefabs: Vec<(AssetRef, PrefabDef)>,
    materials: Vec<(AssetRef, MaterialDef)>,
    /// Only the ones a map or prefab points at.
    colliders: Vec<(AssetRef, ColliderAssetDef)>,
    /// Only the ones a map or prefab points at, with the geometry that was generated.
    lods: Vec<(AssetRef, LodAssetDef, Option<LodMeshesDef>)>,
    /// Animators a map or prefab points at, opened or not.
    used_animators: Vec<AssetRef>,
    animators: Vec<(AssetRef, AnimatorDef)>,
    /// Behavior trees a map or prefab points at, opened or not.
    used_behaviors: Vec<AssetRef>,
    behaviors: Vec<(AssetRef, BehaviorDef)>,
    clips: Vec<(AssetRef, AnimClipDef)>,
    rigs: Vec<(AssetRef, RigDef)>,
    /// Every table, a game asks for them by name.
    tables: Vec<(AssetRef, mge_format::TableDef)>,
    /// Every sound cue, a game plays them by name.
    cues: Vec<(AssetRef, mge_format::CueDef)>,
    /// Every effect, a game spawns them by name.
    effects: Vec<(AssetRef, mge_format::EffectDef)>,
    /// Every sprite sheet, a game spawns flipbooks of them by path.
    sheets: Vec<(AssetRef, mge_format::SpriteSheetDef)>,
    /// Every interface the world lists, read from disk when the export runs.
    interfaces: Vec<AssetRef>,
    /// Every text table, a game gets one file per language of them.
    texts: Vec<mge_format::TextDef>,
}

impl Snapshot {
    /// The folder of the project.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn of(project: &Project) -> Self {
        let mut used = BTreeSet::new();
        for doc in project.maps.iter().chain(&project.prefabs) {
            used.extend(doc.def.refs());
        }
        let tiles = project
            .maps
            .iter()
            .flat_map(|map| {
                let listed = map.def.terrain.iter().flat_map(|terrain| &terrain.tiles);
                listed.filter_map(|tile| {
                    Some((tile.path.clone(), map.field.tile(tile.coord)?.clone()))
                })
            })
            .collect();
        let prefabs = project.prefabs.iter().map(|prefab| {
            let def = PrefabDef {
                entities: prefab.def.entities.clone(),
            };
            (prefab.path.clone(), def)
        });
        let lods = project
            .lods
            .iter()
            .filter(|lod| used.contains(&lod.path))
            .map(|lod| {
                let meshes = lod.def.has_generated().then(|| lod.meshes.clone());
                (lod.path.clone(), lod.def.clone(), meshes)
            });
        Self {
            root: project.root.clone(),
            world_file: project.world_file.clone(),
            world: project.world.clone(),
            maps: project
                .maps
                .iter()
                .map(|map| (map.path.clone(), map.def.clone()))
                .collect(),
            tiles,
            prefabs: prefabs.collect(),
            materials: project
                .materials
                .iter()
                .map(|material| (material.path.clone(), material.def.clone()))
                .collect(),
            colliders: project
                .colliders
                .iter()
                .filter(|collider| used.contains(&collider.path))
                .map(|collider| (collider.path.clone(), collider.def.clone()))
                .collect(),
            lods: lods.collect(),
            used_animators: used
                .iter()
                .filter(|path| project::is_animator(path.as_str()))
                .cloned()
                .collect(),
            animators: project
                .animators
                .iter()
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            used_behaviors: used
                .iter()
                .filter(|path| project::is_behavior(path.as_str()))
                .cloned()
                .collect(),
            behaviors: project
                .behaviors
                .iter()
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            clips: project
                .clips
                .iter()
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            rigs: project
                .rigs
                .iter()
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            tables: project
                .tables
                .iter()
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            cues: (project.cues.iter())
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            effects: (project.effects.iter())
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            sheets: (project.sheets.iter())
                .map(|doc| (doc.path.clone(), doc.def.clone()))
                .collect(),
            interfaces: (project.world.documents.iter())
                .filter(|entry| entry.path.document_kind() == Some("ui"))
                .map(|entry| entry.path.clone())
                .collect(),
            texts: project.texts.iter().map(|doc| doc.def.clone()).collect(),
        }
    }

    /// Writes the export into `target`, counting what it did in `progress`.
    pub fn run(mut self, target: &Path, progress: &Progress) -> Result<ExportReport> {
        fs::create_dir_all(target)?;
        if same_file(&self.root, target) {
            return Err("the export folder must not be the project folder".into());
        }
        let textures = self
            .materials
            .iter_mut()
            .flat_map(|(_, def)| texture_slots(def))
            .filter_map(|(slot, kind)| Some((slot.as_ref()?.as_str().to_owned(), kind)))
            .collect::<BTreeSet<_>>()
            .len();
        progress.add(
            1 + self.maps.len()
                + self.tiles.len()
                + self.prefabs.len()
                + self.materials.len()
                + textures
                + self.colliders.len()
                + self.lods.len()
                + self.tables.len()
                + self.cues.len()
                + self.effects.len()
                + self.sheets.len(),
        );
        let mut exporter = Exporter {
            root: &self.root,
            target,
            progress,
            raw: BTreeSet::new(),
            baked: BTreeSet::new(),
            compress: self.world.compress_textures,
            plain: BTreeSet::new(),
            report: ExportReport::default(),
        };
        let terrain: BTreeSet<&str> = self
            .maps
            .iter()
            .filter_map(|(_, def)| def.terrain.as_ref())
            .flat_map(|terrain| &terrain.layers)
            .filter_map(|layer| layer.material.as_ref().map(AssetRef::as_str))
            .collect();
        exporter.bake_all(&mut self.materials, &terrain)?;
        // a game reads one language at a time, the tables stay with the editor
        for language in &self.world.languages {
            let mut lang = mge_format::LangDef::default();
            for def in &self.texts {
                def.collect(language, &mut lang);
            }
            let file = target.join(mge_format::lang_file(language));
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(file, lang.to_bytes()?)?;
            exporter.report.documents += 1;
        }
        (self.world.documents).retain(|entry| entry.path.document_kind() != Some("text"));
        // settings of a file do not bring the file along
        let imports = exporter.imports(&std::mem::take(&mut self.world.imports));
        exporter.document_then(&AssetRef::new(&self.world_file), self.world, |world| {
            world.imports = imports;
        })?;
        // an animated model brings what its skeleton means, for the chains a game reaches with
        let mut rigged = BTreeSet::new();
        let entities = self.maps.iter().flat_map(|(_, def)| &def.entities);
        let prefab_entities = self.prefabs.iter().flat_map(|(_, def)| &def.entities);
        for entity in entities.chain(prefab_entities) {
            let animated = entity
                .components
                .iter()
                .any(|component| matches!(component, ComponentDef::Animator(_)));
            let model = entity
                .components
                .iter()
                .find_map(|component| match component {
                    ComponentDef::Model(model) => Some(&model.source),
                    _ => None,
                });
            if let (true, Some(model)) = (animated, model) {
                rigged.insert(RigDef::path_for(model));
            }
        }
        for (path, def) in self.maps {
            exporter.document(&path, def)?;
        }
        for (path, tile) in self.tiles {
            exporter.document(&path, tile)?;
        }
        for (path, def) in self.prefabs {
            exporter.document(&path, def)?;
        }
        for (path, mut def) in self.materials {
            exporter.bake_textures(&mut def);
            exporter.document(&path, def)?;
        }
        for (path, def) in self.colliders {
            exporter.document(&path, def)?;
        }
        for (path, def) in self.tables {
            exporter.document(&path, def)?;
        }
        for (path, def) in self.cues {
            exporter.document(&path, def)?;
        }
        for (path, def) in self.effects {
            exporter.document(&path, def)?;
        }
        for (path, def) in self.sheets {
            exporter.document(&path, def)?;
        }
        // interfaces bring their theme and the interfaces they show
        let mut interfaces = self.interfaces;
        let mut glyphs = false;
        let mut seen: BTreeSet<AssetRef> = interfaces.iter().cloned().collect();
        while let Some(path) = interfaces.pop() {
            let Some(mut def) = exporter.stored::<mge_format::UiDef>(None, &path) else {
                continue;
            };
            def.visit_refs(&mut |reference| {
                if reference.document_kind() == Some("ui") && seen.insert(reference.clone()) {
                    interfaces.push(reference.clone());
                }
            });
            // the samples are only for the editor
            def.preview = Default::default();
            glyphs |= def.nodes.iter().any(|node| {
                matches!(&node.widget, mge_format::UiWidgetDef::Image { action, .. } if !action.is_empty())
            });
            progress.add(1);
            exporter.document(&path, def)?;
        }
        // which glyph is shown depends on what the player binds
        let folder = self.root.join(GLYPHS);
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if glyphs && name.ends_with(".png") {
                exporter.raw.insert(format!("{GLYPHS}/{name}"));
            }
        }
        for (path, def, meshes) in self.lods {
            exporter.document(&path, def)?;
            if let Some(meshes) = meshes {
                let file = target.join(LodAssetDef::meshes_path(&path).as_str());
                fs::write(file, meshes.to_bytes()?)?;
                exporter.report.files += 1;
            }
        }

        // animators bring their clips along, opened in the editor or not
        let mut clips = BTreeSet::new();
        for path in &self.used_animators {
            let Some(def) = exporter.stored::<AnimatorDef>(open(&self.animators, path), path)
            else {
                continue;
            };
            clips.extend(def.clips.iter().map(|clip| clip.path.clone()));
            progress.add(1);
            exporter.document(path, def)?;
        }
        for path in &self.used_behaviors {
            let Some(def) = exporter.stored::<BehaviorDef>(open(&self.behaviors, path), path)
            else {
                continue;
            };
            exporter.document(path, def)?;
        }
        // a clip says which model it was made for when that model has body parts, so a game can
        // play it on another one
        let mut rigs: BTreeMap<AssetRef, RigDef> = BTreeMap::new();
        for path in &clips {
            let Some(mut def) = exporter.stored::<AnimClipDef>(open(&self.clips, path), path)
            else {
                continue;
            };
            if let Some(model) = def.model.take() {
                let at = RigDef::path_for(&model);
                if !rigs.contains_key(&at)
                    && let Some(rig) = rig_of(&self.root, &self.rigs, &model)
                {
                    rigs.insert(at.clone(), rig);
                }
                if rigs.contains_key(&at) {
                    def.model = Some(model);
                }
            }
            progress.add(1);
            exporter.document(path, def)?;
        }

        for path in &rigged {
            if rigs.contains_key(path) {
                continue;
            }
            let open = open(&self.rigs, path);
            // most models have none
            if open.is_none() && !self.root.join(path.as_str()).is_file() {
                continue;
            }
            if let Some(mut def) = exporter.stored::<RigDef>(open, path) {
                let model = self.root.join(def.model.as_str());
                if let Ok(bones) = gltf_anim::rig_bones(&model, def.scene) {
                    def.skeleton = bones;
                }
                rigs.insert(path.clone(), def);
            }
        }
        progress.add(rigs.len());
        for (path, def) in rigs {
            exporter.document(&path, def)?;
        }

        // text gltf files bring their buffers and textures along
        let mut files = exporter.raw.clone();
        for file in &exporter.raw {
            if !file.ends_with(".gltf") {
                continue;
            }
            let Ok(text) = fs::read_to_string(self.root.join(file)) else {
                continue;
            };
            let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir);
            for uri in gltf_uris(&text) {
                // one that leaves the project is reported missing as it is
                let path = (project::beside(dir, &uri)).unwrap_or_else(|| format!("{dir}/{uri}"));
                files.insert(path);
            }
        }
        progress.add(files.len());
        for file in &files {
            exporter.copy(file)?;
        }
        Ok(exporter.report)
    }
}

/// Exports the project as it is in memory, saved or not.
pub fn export(project: &Project, target: &Path) -> Result<ExportReport> {
    Snapshot::of(project).run(target, &Progress::default())
}

/// An export a thread is writing.
pub struct Running {
    job: Job<ExportReport>,
    folder: PathBuf,
}

impl Running {
    fn start(project: &Project, folder: PathBuf) -> Self {
        let snapshot = Snapshot::of(project);
        let target = folder.clone();
        let job = Job::pooled(
            "Exporting",
            crate::jobs::Priority::Background,
            move |context| {
                snapshot
                    .run(&target, context.progress())
                    .map_err(|error| error.to_string())
            },
        );
        Self { job, folder }
    }

    /// The message of the export once it is through.
    fn finished(&self) -> Option<String> {
        Some(match self.job.poll()? {
            Ok(report) => format!("{} to {}", report.summary(), self.folder.display()),
            Err(error) => format!("export failed: {error}"),
        })
    }
}

/// Result of the folder dialog that is currently open.
#[derive(Resource, Default)]
struct ExportDialog(Option<Mutex<Receiver<Option<PathBuf>>>>);

pub fn plugin(app: &mut App) {
    app.init_resource::<ExportDialog>()
        .add_systems(Update, export_dialog);
}

fn export_dialog(mut editor: ResMut<Editor>, mut dialog: ResMut<ExportDialog>) {
    if let Some(message) = editor.export.as_ref().and_then(Running::finished) {
        editor.export = None;
        editor.status = message;
    }
    if editor.export_requested {
        editor.export_requested = false;
        if editor.export.is_some() {
            editor.status = "an export is already running".to_owned();
        } else if dialog.0.is_none() {
            let (sender, receiver) = channel();
            // the dialog blocks, keep it off the main thread
            std::thread::spawn(move || {
                let folder = rfd::FileDialog::new()
                    .set_title("export world to folder")
                    .pick_folder();
                let _ = sender.send(folder);
            });
            dialog.0 = Some(Mutex::new(receiver));
        }
    }
    let Some(receiver) = &dialog.0 else {
        return;
    };
    let result = match receiver.lock() {
        Ok(receiver) => receiver.try_recv(),
        Err(_) => Err(TryRecvError::Disconnected),
    };
    match result {
        Err(TryRecvError::Empty) => {}
        Ok(Some(folder)) => {
            dialog.0 = None;
            editor.export = Some(Running::start(&editor.project, folder));
        }
        Ok(None) | Err(TryRecvError::Disconnected) => dialog.0 = None,
    }
}

/// What [`write_mod`] kept.
pub struct ModReport {
    /// The files of the mod, relative, with `/`.
    pub kept: Vec<String>,
    /// How many exported files were the same as those of the game.
    pub dropped: usize,
}

/// Exports the project into `folder` as a mod of the game whose data is
/// `base`: what is the same as there is left out, `mod.ron` names the mod.
/// A folder that holds something else than a mod is not touched.
pub fn write_mod(
    snapshot: Snapshot,
    folder: &Path,
    base: Option<&Path>,
    info: &mge_runtime::mods::ModInfo,
    progress: &Progress,
) -> std::result::Result<ModReport, String> {
    use mge_runtime::mods::MOD_FILE;
    let failed = |error: std::io::Error| error.to_string();
    if folder.exists() {
        let empty = fs::read_dir(folder).map_err(failed)?.next().is_none();
        if !empty && !folder.join(MOD_FILE).is_file() {
            return Err(format!(
                "{} holds files and no {MOD_FILE}, it is not replaced",
                folder.display()
            ));
        }
        fs::remove_dir_all(folder).map_err(failed)?;
    }
    snapshot
        .run(folder, progress)
        .map_err(|error| error.to_string())?;
    let mut kept = Vec::new();
    let mut dropped = 0;
    for entry in crate::zip::folder(folder, "").map_err(failed)? {
        let same = base.is_some_and(|base| {
            let theirs = base.join(&entry.name);
            fs::metadata(&theirs).is_ok_and(|meta| {
                meta.len() == fs::metadata(&entry.file).map_or(u64::MAX, |own| own.len())
            }) && fs::read(&theirs).ok() == fs::read(&entry.file).ok()
        });
        if same {
            fs::remove_file(&entry.file).map_err(failed)?;
            dropped += 1;
        } else {
            kept.push(entry.name);
        }
    }
    remove_empty_folders(folder);
    let text = ron::ser::to_string_pretty(info, ron::ser::PrettyConfig::default())
        .map_err(|error| error.to_string())?;
    fs::write(folder.join(MOD_FILE), text).map_err(failed)?;
    kept.sort();
    Ok(ModReport { kept, dropped })
}

/// Removes the folders below `folder` that hold nothing.
fn remove_empty_folders(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            remove_empty_folders(&path);
            // fails on folders that still hold files, as it should
            let _ = fs::remove_dir(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{SpriteDef, StandardMaterialDef};

    use super::*;

    #[test]
    fn exports_binary_documents_and_only_referenced_files() {
        let base = std::env::temp_dir().join(format!("mge_export_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut editor = Editor::new(Project::open(&root).unwrap());
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("assets/used.png"), b"used").unwrap();
        fs::write(root.join("assets/unused.png"), b"unused").unwrap();
        let sprite = |image: &str| {
            ComponentDef::Sprite(SpriteDef {
                image: AssetRef::new(image),
                color: mge_format::Rgba::WHITE,
                size: None,
                flip_x: false,
                flip_y: false,
                material: None,
                ..SpriteDef::new("")
            })
        };
        editor.add_entity("a", None, vec![sprite("assets/used.png")]);
        editor.add_entity("b", None, vec![sprite("assets/gone.png")]);
        let material = editor.project.add_material(MaterialDef::default()).unwrap();
        let material = editor.project.materials[material].path.clone();

        assert!(export(&editor.project, &root).is_err());
        let report = export(&editor.project, &target).unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(report.missing, ["assets/gone.png"]);
        assert!(target.join("assets/used.png").exists());
        assert!(!target.join("assets/unused.png").exists());

        // the manifest points at binary documents that load again
        let world_file = AssetRef::new(&editor.project.world_file).to_binary();
        let world = WorldDef::from_bytes(&fs::read(target.join(world_file.as_str())).unwrap());
        let world = world.unwrap();
        assert_eq!(
            report.documents,
            // the world, the texts of its one language and what it lists
            2 + world.maps.len() + world.materials.len()
        );
        let map = &world.maps[0].path;
        assert!(map.as_str().ends_with(".map.bin"));
        let map = MapDef::from_bytes(&fs::read(target.join(map.as_str())).unwrap()).unwrap();
        assert_eq!(map, editor.map().def);
        assert!(target.join(material.to_binary().as_str()).exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_mod_keeps_only_what_differs_from_the_game() {
        use mge_runtime::mods::{MOD_FILE, ModInfo, Mods};

        let base = std::env::temp_dir().join(format!("mge_export_mod_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, game, mod_folder) = (base.join("project"), base.join("game"), base.join("mod"));
        let mut project = Project::open(&root).unwrap();
        let index = project.add_table("generators").unwrap();
        export(&project, &game).unwrap();
        crate::table_edit::add_row(&mut project.tables[index], None);

        let info = ModInfo {
            name: "More generators".to_owned(),
            order: 3,
            ..ModInfo::default()
        };
        let report = write_mod(
            Snapshot::of(&project),
            &mod_folder,
            Some(&game),
            &info,
            &Progress::default(),
        )
        .unwrap();
        // the world is the same, only the table changed
        assert_eq!(report.kept.len(), 1, "{:?}", report.kept);
        assert!(report.kept[0].ends_with(".table.bin"));
        assert!(report.dropped >= 1);
        let found = Mods::of([mod_folder.clone()]);
        assert_eq!(found.active[0].info, info);

        // a folder that is not a mod is never replaced
        let other = base.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("keep.txt"), b"mine").unwrap();
        let refused = write_mod(
            Snapshot::of(&project),
            &other,
            None,
            &info,
            &Progress::default(),
        );
        assert!(refused.is_err());
        assert!(other.join("keep.txt").is_file() && !other.join(MOD_FILE).exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn tables_are_exported_without_a_map_using_them() {
        use mge_format::TableDef;

        let base = std::env::temp_dir().join(format!("mge_export_table_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        let index = project.add_table("generators").unwrap();
        crate::table_edit::add_row(&mut project.tables[index], None);

        let report = export(&project, &target).unwrap();
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let world_file = AssetRef::new(&project.world_file).to_binary();
        let world = WorldDef::from_bytes(&fs::read(target.join(world_file.as_str())).unwrap());
        let listed = &world.unwrap().documents[0];
        assert_eq!(listed.name, "generators");
        assert!(listed.path.as_str().ends_with(".table.bin"));
        let table = TableDef::from_bytes(&fs::read(target.join(listed.path.as_str())).unwrap());
        assert_eq!(table.unwrap(), project.tables[index].def);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn cues_are_exported_with_their_sound_files() {
        use mge_format::CueDef;

        let base = std::env::temp_dir().join(format!("mge_export_cue_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        fs::create_dir_all(root.join("assets/sounds")).unwrap();
        fs::write(root.join("assets/sounds/click.ogg"), b"not really a sound").unwrap();
        let files = vec![AssetRef::new("assets/sounds/click.ogg")];
        let index = project.add_cue("click", files).unwrap();

        let report = export(&project, &target).unwrap();
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let world_file = AssetRef::new(&project.world_file).to_binary();
        let world = WorldDef::from_bytes(&fs::read(target.join(world_file.as_str())).unwrap());
        let listed = &world.unwrap().documents[0];
        assert_eq!(listed.name, "click");
        assert!(listed.path.as_str().ends_with(".cue.bin"));
        let cue = CueDef::from_bytes(&fs::read(target.join(listed.path.as_str())).unwrap());
        assert_eq!(cue.unwrap(), project.cues[index].def);
        assert!(target.join("assets/sounds/click.ogg").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn effects_are_exported_with_their_textures() {
        use mge_format::{EffectDef, EmitterDef};

        let base = std::env::temp_dir().join(format!("mge_export_vfx_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        fs::create_dir_all(root.join("assets/textures")).unwrap();
        fs::write(
            root.join("assets/textures/spark.png"),
            b"not really a picture",
        )
        .unwrap();
        let emitter = EmitterDef {
            texture: Some(AssetRef::new("assets/textures/spark.png")),
            ..Default::default()
        };
        let def = EffectDef {
            emitters: vec![emitter, EmitterDef::default()],
        };
        let index = project.add_effect("sparks", def).unwrap();

        let report = export(&project, &target).unwrap();
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let world_file = AssetRef::new(&project.world_file).to_binary();
        let world = WorldDef::from_bytes(&fs::read(target.join(world_file.as_str())).unwrap());
        let listed = &world.unwrap().documents[0];
        assert_eq!(listed.name, "sparks");
        assert!(listed.path.as_str().ends_with(".vfx.bin"));
        let effect = EffectDef::from_bytes(&fs::read(target.join(listed.path.as_str())).unwrap());
        assert_eq!(effect.unwrap(), project.effects[index].def);
        assert!(target.join("assets/textures/spark.png").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn texts_are_exported_by_language() {
        use mge_format::{LangDef, TextDef, TextEntry};

        let base = std::env::temp_dir().join(format!("mge_export_text_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        fs::create_dir_all(root.join("assets/fonts")).unwrap();
        fs::write(root.join("assets/fonts/cjk.ttf"), b"not really a font").unwrap();
        project.world.languages = vec!["en".into(), "de".into()];
        project.world.fallback_fonts = vec![AssetRef::new("assets/fonts/cjk.ttf")];
        let entry = |key: &str, texts: &[(&str, &str)]| TextEntry {
            key: key.into(),
            texts: (texts.iter())
                .map(|(code, text)| ((*code).to_owned(), (*text).to_owned()))
                .collect(),
            ..Default::default()
        };
        let menu = TextDef {
            entries: vec![entry("menu.play", &[("en", "Play"), ("de", "Spielen")])],
        };
        let shop = TextDef {
            entries: vec![entry("shop.title", &[("en", "Shop")])],
        };
        project.add_text("menu", menu).unwrap();
        project.add_text("shop", shop).unwrap();

        let report = export(&project, &target).unwrap();
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let read = |code: &str| {
            let file = target.join(mge_format::lang_file(code));
            LangDef::from_bytes(&fs::read(file).unwrap()).unwrap().texts
        };
        let (english, german) = (read("en"), read("de"));
        assert_eq!(english.len(), 2);
        assert_eq!(german["menu.play"], "Spielen");
        // what is not translated falls back when the game runs
        assert!(!german.contains_key("shop.title"));
        let world_file = AssetRef::new(&project.world_file).to_binary();
        let world = WorldDef::from_bytes(&fs::read(target.join(world_file.as_str())).unwrap());
        assert!(world.unwrap().documents.is_empty());
        assert!(target.join("assets/fonts/cjk.ttf").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_navigation_mesh_is_exported() {
        use mge_format::NavMeshDef;

        let base = std::env::temp_dir().join(format!("mge_export_nav_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        let mesh = crate::nav::mesh_path(&project.maps[0]);
        let file = root.join(mesh.as_str());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, NavMeshDef::default().to_bytes().unwrap()).unwrap();
        project.maps[0].def.nav.enabled = true;
        project.maps[0].def.nav.mesh = Some(mesh.clone());

        let report = export(&project, &target).unwrap();
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let world_file = AssetRef::new(&project.world_file).to_binary();
        let world = WorldDef::from_bytes(&fs::read(target.join(world_file.as_str())).unwrap());
        let map = &world.unwrap().maps[0].path;
        let map = MapDef::from_bytes(&fs::read(target.join(map.as_str())).unwrap()).unwrap();
        assert_eq!(map.nav.mesh, Some(mesh.clone()));
        let copied = fs::read(target.join(mesh.as_str())).unwrap();
        assert!(NavMeshDef::from_bytes(&copied).is_ok());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn interfaces_are_exported_with_what_they_show() {
        use mge_format::{NamedRef, UiDef, UiNodeDef, UiWidgetDef};

        let base = std::env::temp_dir().join(format!("mge_export_ui_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        let hud = UiDef {
            nodes: vec![UiNodeDef {
                widget: UiWidgetDef::Instance {
                    ui: "ui/row.ui.ron".into(),
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        fs::create_dir_all(root.join("ui")).unwrap();
        fs::write(root.join("ui/hud.ui.ron"), hud.to_ron().unwrap()).unwrap();
        fs::write(
            root.join("ui/row.ui.ron"),
            UiDef::default().to_ron().unwrap(),
        )
        .unwrap();
        project.world.documents.push(NamedRef {
            name: "hud".into(),
            path: "ui/hud.ui.ron".into(),
        });

        let report = export(&project, &target).unwrap();
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let hud = UiDef::from_bytes(&fs::read(target.join("ui/hud.ui.bin")).unwrap()).unwrap();
        let UiWidgetDef::Instance { ui } = &hud.nodes[0].widget else {
            panic!("the instance is gone");
        };
        assert_eq!(ui.as_str(), "ui/row.ui.bin");
        assert!(target.join("ui/row.ui.bin").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn glyphs_are_exported_when_an_image_shows_a_binding() {
        use mge_format::{NamedRef, UiDef, UiNodeDef, UiWidgetDef};

        let base = std::env::temp_dir().join(format!("mge_export_glyphs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        let mut image = UiNodeDef::default();
        image.widget = UiWidgetDef::Image {
            image: "".into(),
            tint: Default::default(),
            keep_aspect: true,
            action: "jump".into(),
            sheet: None,
            frame: String::new(),
            value: String::new(),
        };
        let mut hud = UiDef::default();
        fs::create_dir_all(root.join("ui/glyphs")).unwrap();
        fs::write(root.join("ui/glyphs/key_space.png"), b"png").unwrap();
        fs::write(root.join("ui/hud.ui.ron"), hud.to_ron().unwrap()).unwrap();
        project.world.documents.push(NamedRef {
            name: "hud".into(),
            path: "ui/hud.ui.ron".into(),
        });
        export(&project, &target).unwrap();
        assert!(!target.join("ui/glyphs/key_space.png").exists());

        hud.nodes.push(image);
        fs::write(root.join("ui/hud.ui.ron"), hud.to_ron().unwrap()).unwrap();
        let _ = fs::remove_dir_all(&target);
        export(&project, &target).unwrap();
        assert!(target.join("ui/glyphs/key_space.png").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_export_drops_preview_values() {
        use mge_format::{NamedRef, PropertyValue, UiDef};

        let base = std::env::temp_dir().join(format!("mge_export_preview_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut project = Project::open(&root).unwrap();
        let mut hud = UiDef::default();
        hud.preview
            .values
            .insert("money".into(), PropertyValue::Float(5.0));
        fs::create_dir_all(root.join("ui")).unwrap();
        fs::write(root.join("ui/hud.ui.ron"), hud.to_ron().unwrap()).unwrap();
        project.world.documents.push(NamedRef {
            name: "hud".into(),
            path: "ui/hud.ui.ron".into(),
        });

        export(&project, &target).unwrap();
        let hud = UiDef::from_bytes(&fs::read(target.join("ui/hud.ui.bin")).unwrap()).unwrap();
        assert!(hud.preview.values.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn an_animator_is_exported_with_its_clips() {
        use mge_format::{AnimatorRefDef, NamedRef};

        let base = std::env::temp_dir().join(format!("mge_export_anim_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut editor = Editor::new(Project::open(&root).unwrap());
        fs::create_dir_all(root.join("assets/anims")).unwrap();

        // one clip is only on disk, the other is open and was changed
        let mut walk = AnimClipDef::new(1.0);
        walk.model = Some(AssetRef::new("assets/hero.glb"));
        fs::write(
            root.join("assets/anims/walk.anim.ron"),
            walk.to_ron().unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("assets/anims/idle.anim.ron"),
            walk.to_ron().unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("assets/anims/unused.anim.ron"),
            walk.to_ron().unwrap(),
        )
        .unwrap();
        let idle = AssetRef::new("assets/anims/idle.anim.ron");
        let index = editor.project.clip(&idle).unwrap();
        editor.project.clips[index].def.duration = 3.0;

        let named = |name: &str| NamedRef {
            name: name.to_owned(),
            path: AssetRef::new(format!("assets/anims/{name}.anim.ron")),
        };
        // a clip of a model with a body keeps saying whose it is, to play on other bodies
        let mut run = AnimClipDef::new(2.0);
        run.model = Some(AssetRef::new("assets/walker.gltf"));
        fs::write(
            root.join("assets/anims/run.anim.ron"),
            run.to_ron().unwrap(),
        )
        .unwrap();
        let walker = r#"{"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}],
            "nodes": [{"name": "Hips", "children": [1]}, {"name": "Spine"}]}"#;
        fs::write(root.join("assets/walker.gltf"), walker).unwrap();
        let def = AnimatorDef::of_clips(vec![
            named("walk"),
            named("idle"),
            named("gone"),
            named("run"),
        ]);
        let animator = AssetRef::new("assets/anims/hero.animator.ron");
        fs::write(root.join(animator.as_str()), def.to_ron().unwrap()).unwrap();
        let component = ComponentDef::Animator(AnimatorRefDef {
            asset: animator.clone(),
        });
        // the model of the hero has a rig, the one of the crate has none
        let model = |file: &str| {
            ComponentDef::Model(mge_format::ModelDef {
                source: AssetRef::new(file),
                scene: 0,
            })
        };
        let mut rig = RigDef::new(AssetRef::new("assets/hero.glb"), 0);
        rig.ik_chains
            .push(mge_format::IkChainDef::new("arm", "hand", 2));
        fs::write(root.join("assets/hero.rig.ron"), rig.to_ron().unwrap()).unwrap();
        fs::write(root.join("assets/hero.glb"), b"glb").unwrap();
        fs::write(root.join("assets/crate.glb"), b"glb").unwrap();
        fs::write(root.join("assets/crate.rig.ron"), rig.to_ron().unwrap()).unwrap();
        editor.add_entity(
            "hero",
            None,
            vec![model("assets/hero.glb"), component.clone()],
        );
        editor.add_entity("crate", None, vec![model("assets/crate.glb")]);
        editor.add_entity("ghost", None, vec![model("assets/ghost.glb"), component]);

        let report = export(&editor.project, &target).unwrap();
        assert_eq!(
            report.missing,
            ["assets/anims/gone.anim.ron", "assets/ghost.glb"]
        );
        let exported = RigDef::from_bytes(&fs::read(target.join("assets/hero.rig.bin")).unwrap());
        assert_eq!(exported.unwrap().ik_chains, rig.ik_chains);
        // a rig is only of use next to an animator
        assert!(!target.join("assets/crate.rig.bin").exists());
        assert!(!target.join("assets/ghost.rig.bin").exists());
        assert!(!target.join("assets/anims/unused.anim.bin").exists());

        let read = |file: &str| fs::read(target.join(file)).unwrap();
        let exported = AnimatorDef::from_bytes(&read("assets/anims/hero.animator.bin")).unwrap();
        assert_eq!(
            exported.clips[0].path.as_str(),
            "assets/anims/walk.anim.bin"
        );
        let walk = AnimClipDef::from_bytes(&read("assets/anims/walk.anim.bin")).unwrap();
        assert_eq!((walk.duration, walk.model), (1.0, None));
        let idle = AnimClipDef::from_bytes(&read("assets/anims/idle.anim.bin")).unwrap();
        assert_eq!(idle.duration, 3.0);
        let run = AnimClipDef::from_bytes(&read("assets/anims/run.anim.bin")).unwrap();
        assert_eq!(run.model, Some(AssetRef::new("assets/walker.gltf")));
        let walker = RigDef::from_bytes(&read("assets/walker.rig.bin")).unwrap();
        assert_eq!(walker.skeleton.len(), 2);
        assert_eq!(walker.human(mge_format::HumanBone::Hips), Some("Hips"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn detail_levels_are_exported_with_their_geometry() {
        use mge_format::{LodDef, LodLevelDef, LodMeshesDef, LodSource, ModelDef};

        let base = std::env::temp_dir().join(format!("mge_export_lod_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut editor = Editor::new(Project::open(&root).unwrap());
        fs::create_dir_all(root.join("models")).unwrap();
        fs::write(root.join("models/tree.glb"), b"tree").unwrap();
        let model = AssetRef::new("models/tree.glb");
        let path = LodAssetDef::path_for(&model);
        let index = editor.project.lod(&path, &model, 0);
        editor.project.lods[index].def.levels = vec![LodLevelDef {
            distance: 10.0,
            source: LodSource::Auto(Default::default()),
        }];
        editor.project.lods[index].meshes = LodMeshesDef {
            levels: vec![Vec::new()],
            ..Default::default()
        };
        // a second file nothing points at stays behind
        let other = AssetRef::new("models/rock.glb");
        editor
            .project
            .lod(&LodAssetDef::path_for(&other), &other, 0);
        editor.add_entity(
            "tree",
            None,
            vec![
                ComponentDef::Model(ModelDef {
                    source: model,
                    scene: 0,
                }),
                ComponentDef::Lod(LodDef {
                    asset: path.clone(),
                }),
            ],
        );

        // scattered objects bring the levels of their model along
        let bush = AssetRef::new("models/bush.glb");
        fs::write(root.join("models/bush.glb"), b"bush").unwrap();
        let bush_lod = LodAssetDef::path_for(&bush);
        editor.project.lod(&bush_lod, &bush, 0);
        editor.create_terrain(mge_format::TerrainDef {
            scatter: vec![mge_format::ScatterKindDef {
                name: "bush".into(),
                source: Some(bush),
                lod: Some(bush_lod),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(editor.terrain().is_some());

        export(&editor.project, &target).unwrap();
        assert!(target.join("models/bush.lod.bin").exists());
        assert!(target.join("models/bush.glb").exists());
        let lod = fs::read(target.join("models/tree.lod.bin")).unwrap();
        assert_eq!(LodAssetDef::from_bytes(&lod).unwrap().levels.len(), 1);
        let meshes = fs::read(target.join("models/tree.lodmesh.bin")).unwrap();
        assert_eq!(LodMeshesDef::from_bytes(&meshes).unwrap().levels.len(), 1);
        assert!(target.join("models/tree.glb").exists());
        assert!(!target.join("models/rock.lod.bin").exists());
        // the map points at the binary file
        let map = editor.project.maps[0].path.to_binary();
        let map = MapDef::from_bytes(&fs::read(target.join(map.as_str())).unwrap()).unwrap();
        let scatter = &map.terrain.as_ref().unwrap().scatter[0];
        assert_eq!(
            scatter.lod,
            Some(AssetRef::new("models/bush.lod.bin")),
            "scatter points at the binary file"
        );
        let tree = map.entities.iter().find(|entity| entity.name == "tree");
        assert!(
            tree.unwrap()
                .components
                .contains(&ComponentDef::Lod(LodDef {
                    asset: path.to_binary(),
                }))
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn material_textures_are_baked_with_their_mip_chain() {
        let base = std::env::temp_dir().join(format!("mge_export_bake_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, target) = (base.join("project"), base.join("out"));
        let mut editor = Editor::new(Project::open(&root).unwrap());
        fs::create_dir_all(root.join("textures")).unwrap();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]))
            .save(root.join("textures/rock.png"))
            .unwrap();
        fs::write(root.join("textures/broken.png"), b"broken").unwrap();
        let texture = Some(AssetRef::new("textures/rock.png"));
        let def = MaterialDef::Standard(StandardMaterialDef {
            base_color_texture: texture.clone(),
            normal_map_texture: texture,
            occlusion_texture: Some(AssetRef::new("textures/broken.png")),
            ..Default::default()
        });
        let material = editor.project.add_material(def).unwrap();
        let material = editor.project.materials[material].path.clone();
        // pixel art keeps its filter in the game, where it came from stays here
        editor.project.world.imports.insert(
            AssetRef::new("textures/rock.png"),
            mge_format::ImportDef {
                source: Some("/art/rock.png".into()),
                filter: mge_format::TextureFilter::Nearest,
            },
        );

        let report = export(&editor.project, &target).unwrap();
        // two bakes and the file that could not be read
        assert_eq!(report.files, 3);
        assert!(!target.join("textures/rock.png").exists());
        assert!(target.join("textures/broken.png").exists());
        use bevy::render::render_resource::TextureFormat;
        use mge_runtime::texture::{read_texture, set_block_support};
        let color = fs::read(target.join("textures/rock.srgb.mgetex")).unwrap();
        let image = read_texture(&color).unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Bc7RgbaUnormSrgb
        );
        let normal = fs::read(target.join("textures/rock.normal.mgetex")).unwrap();
        let image = read_texture(&normal).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        // a gpu without blocks gets the pixels back
        set_block_support(false);
        let image = read_texture(&color).unwrap();
        set_block_support(true);
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        for (got, want) in image.data.unwrap()[..4].iter().zip([200u8, 100, 50, 255]) {
            assert!(got.abs_diff(want) <= 2, "{got} is not {want}");
        }

        let bytes = fs::read(target.join(material.to_binary().as_str())).unwrap();
        let MaterialDef::Standard(def) = MaterialDef::from_bytes(&bytes).unwrap() else {
            panic!("not a standard material");
        };
        assert_eq!(
            def.base_color_texture,
            Some(AssetRef::new("textures/rock.srgb.mgetex"))
        );
        assert_eq!(
            def.normal_map_texture,
            Some(AssetRef::new("textures/rock.normal.mgetex"))
        );
        assert_eq!(
            def.occlusion_texture,
            Some(AssetRef::new("textures/broken.png"))
        );
        let world = std::fs::read_dir(&target)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .find(|entry| entry.file_name().to_string_lossy().contains(".world."))
            .unwrap();
        let world = WorldDef::from_bytes(&fs::read(world.path()).unwrap()).unwrap();
        let rock = &world.imports[&AssetRef::new("textures/rock.srgb.mgetex")];
        assert_eq!(rock.filter, mge_format::TextureFilter::Nearest);
        assert!(
            world
                .imports
                .contains_key(&AssetRef::new("textures/rock.normal.mgetex"))
        );
        assert!(world.imports.values().all(|import| import.source.is_none()));

        // without compression the pixels are stored as they are
        editor.project.world.compress_textures = false;
        let plain = base.join("plain");
        export(&editor.project, &plain).unwrap();
        let color = fs::read(plain.join("textures/rock.srgb.mgetex")).unwrap();
        let image = read_texture(&color).unwrap();
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert!(plain.join("textures/rock.linear.mgetex").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
