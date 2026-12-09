//! Writes copies of the unsaved documents, apart from the project so a thread can do it.

use std::{fs, path::Path};

use bevy::math::IVec2;
use mge_format::{
    AnimClipDef, AnimatorDef, AssetRef, BehaviorDef, ColliderAssetDef, Document, LodAssetDef, LodMeshesDef,
    CueDef, EffectDef, SpriteSheetDef, MapDef, PrefabDef, RigBone, RigDef, TableDef, TerrainTile, TextDef, UiDef,
    WorldDef,
};

use crate::{
    gltf_anim,
    jobs::Context,
    project::{FileStamp, Result, stamp_of, write},
};

/// One document to write, copied so edits go on meanwhile.
#[allow(clippy::large_enum_variant)]
pub enum Unit {
    /// The manifest and its file.
    World(std::path::PathBuf, WorldDef),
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

fn write_unit(root: &Path, unit: Unit, saved: &mut Saved) -> Result<()> {
    let at = |path: &AssetRef| root.join(path.as_str());
    match unit {
        Unit::World(file, def) => write(&file, def.to_ron()?),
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
