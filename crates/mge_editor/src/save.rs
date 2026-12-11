//! Writes copies of the unsaved documents, apart from the project so a thread can do it.

use std::{fs, path::Path};

use bevy::math::IVec2;
use mge_format::{
    AnimClipDef, AnimatorDef, AssetRef, BehaviorDef, ColliderAssetDef, CueDef, Document, EffectDef,
    LodAssetDef, LodMeshesDef, MapDef, PrefabDef, RigBone, RigDef, SpriteSheetDef, TableDef,
    TerrainTile, TextDef, UiDef, WorldDef,
};

use crate::{
    gltf_anim,
    jobs::Context,
    project::{FileStamp, Result, stamp_of, write},
};

/// One document to write, copied so edits go on meanwhile.
#[allow(clippy::large_enum_variant)]
pub enum Unit {
    /// The manifest and its file, from the root.
    World(String, WorldDef),
    Map {
        path: AssetRef,
        /// `None` when only tiles changed.
        def: Option<MapDef>,
        /// The changed tiles by file, `None` for one that is gone.
        tiles: Vec<(AssetRef, Option<TerrainTile>)>,
    },
    Prefab(AssetRef, PrefabDef),
    Collider(AssetRef, ColliderAssetDef),
    Lod(AssetRef, LodAssetDef, LodMeshesDef),
    Clip(AssetRef, AnimClipDef),
    Animator(AssetRef, AnimatorDef),
    Behavior(AssetRef, BehaviorDef),
    Table(AssetRef, TableDef),
    Ui(AssetRef, UiDef),
    Cue(AssetRef, CueDef),
    Effect(AssetRef, EffectDef),
    Sheet(AssetRef, SpriteSheetDef),
    Text(AssetRef, TextDef),
    Rig(AssetRef, RigDef),
}

/// What kind of document a unit is, for the recovery folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    World,
    Map,
    Prefab,
    Collider,
    Lod,
    Clip,
    Animator,
    Behavior,
    Table,
    Ui,
    Cue,
    Effect,
    Sheet,
    Text,
    Rig,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::World => "world",
            Kind::Map => "map",
            Kind::Prefab => "prefab",
            Kind::Collider => "collider",
            Kind::Lod => "lod",
            Kind::Clip => "clip",
            Kind::Animator => "animator",
            Kind::Behavior => "behavior",
            Kind::Table => "table",
            Kind::Ui => "interface",
            Kind::Cue => "cue",
            Kind::Effect => "effect",
            Kind::Sheet => "sheet",
            Kind::Text => "text",
            Kind::Rig => "rig",
        }
    }
}

impl Unit {
    /// The kind and the file of the document, from the root.
    pub fn about(&self) -> (Kind, String) {
        let (kind, path) = match self {
            Unit::World(file, _) => return (Kind::World, file.clone()),
            Unit::Map { path, .. } => (Kind::Map, path),
            Unit::Prefab(path, _) => (Kind::Prefab, path),
            Unit::Collider(path, _) => (Kind::Collider, path),
            Unit::Lod(path, ..) => (Kind::Lod, path),
            Unit::Clip(path, _) => (Kind::Clip, path),
            Unit::Animator(path, _) => (Kind::Animator, path),
            Unit::Behavior(path, _) => (Kind::Behavior, path),
            Unit::Table(path, _) => (Kind::Table, path),
            Unit::Ui(path, _) => (Kind::Ui, path),
            Unit::Cue(path, _) => (Kind::Cue, path),
            Unit::Effect(path, _) => (Kind::Effect, path),
            Unit::Sheet(path, _) => (Kind::Sheet, path),
            Unit::Text(path, _) => (Kind::Text, path),
            Unit::Rig(path, _) => (Kind::Rig, path),
        };
        (kind, path.as_str().to_owned())
    }
}

/// Names a unit, to mark its document unsaved again when the write failed.
pub enum Key {
    World,
    /// Whether the document itself was unsaved, and the tiles that were.
    Map(AssetRef, bool, Vec<IVec2>),
    Prefab(AssetRef),
    Collider(AssetRef),
    Lod(AssetRef),
    Clip(AssetRef),
    Animator(AssetRef),
    Behavior(AssetRef),
    Table(AssetRef),
    Ui(AssetRef),
    Cue(AssetRef),
    Effect(AssetRef),
    Sheet(AssetRef),
    Text(AssetRef),
    Rig(AssetRef),
}

/// What a save did.
#[derive(Default)]
pub struct Saved {
    /// How many units were written, counted from the first.
    pub done: usize,
    /// Why the unit after those was not written.
    pub error: Option<String>,
    /// The files of the clips as they are now.
    pub stamps: Vec<(AssetRef, Option<FileStamp>)>,
    /// The bones that were written along with the rigs.
    pub skeletons: Vec<(AssetRef, Vec<RigBone>)>,
}

/// Writes the units in order and stops at the first that fails.
pub fn write_units(root: &Path, units: Vec<Unit>, context: &Context) -> Saved {
    let mut saved = Saved::default();
    context.progress().add(units.len());
    for unit in units {
        if let Err(error) = write_unit(root, unit, &mut saved) {
            saved.error = Some(error.to_string());
            break;
        }
        saved.done += 1;
        context.progress().step();
    }
    saved
}

pub fn write_unit(root: &Path, unit: Unit, saved: &mut Saved) -> Result<()> {
    let at = |path: &AssetRef| root.join(path.as_str());
    match unit {
        Unit::World(file, def) => write(&root.join(file), def.to_ron()?),
        Unit::Map { path, def, tiles } => {
            // tiles first, the document must never list a file that is not there
            for (file, tile) in &tiles {
                if let Some(tile) = tile {
                    write(&at(file), tile.to_bytes()?)?;
                }
            }
            if let Some(def) = def {
                write(&at(&path), def.to_ron()?)?;
            }
            for (file, tile) in &tiles {
                let file = at(file);
                if tile.is_none() && file.exists() {
                    fs::remove_file(file)?;
                }
            }
            Ok(())
        }
        Unit::Prefab(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Collider(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Lod(path, def, meshes) => {
            write(&at(&LodAssetDef::meshes_path(&path)), meshes.to_bytes()?)?;
            write(&at(&path), def.to_ron()?)
        }
        Unit::Clip(path, def) => {
            let file = at(&path);
            write(&file, def.to_ron()?)?;
            saved.stamps.push((path, stamp_of(&file)));
            Ok(())
        }
        Unit::Animator(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Behavior(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Table(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Ui(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Cue(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Effect(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Sheet(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Text(path, def) => write(&at(&path), def.to_ron()?),
        Unit::Rig(path, mut def) => {
            // the bones go along, a game does not read the model of a clip for them
            if let Ok(bones) = gltf_anim::rig_bones(&at(&def.model), def.scene) {
                def.skeleton = bones.clone();
                saved.skeletons.push((path.clone(), bones));
            }
            write(&at(&path), def.to_ron()?)
        }
    }
}
