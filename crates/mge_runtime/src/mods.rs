//! Mods: folders that lie over the data of the game. A file of a mod takes
//! the place of the file of the game with the same path, a file the game does
//! not have is added. Later mods win over earlier ones.
//!
//! A mod is a folder in `mods` next to the data folder of a build (in a macOS
//! bundle next to the bundle) with a `mod.ron`:
//!
//! ```ron
//! (name: "Red crates", version: "1.0.0", description: "All crates are red.", order: 0)
//! ```
//!
//! Its other files have the paths they have in the data of the game, as an
//! export writes them: `mge_editor project export-mod` makes one from a
//! project. While developing `MGE_MODS` names mod folders, separated like
//! `PATH`. A game takes mods in with `LaunchPlugin { mods: true, .. }`, see
//! [`LaunchPlugin`](crate::launch::LaunchPlugin); without it the data stays
//! as it was shipped.
//!
//! What a game does with mods beyond their files reads [`Mods`].

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use bevy::{
    asset::io::{
        AssetReader, AssetReaderError, ErasedAssetReader, PathStream, Reader, VecReader,
        file::FileAssetReader,
    },
    prelude::*,
    tasks::futures_lite::stream,
};
use serde::{Deserialize, Serialize};

/// Folder of the mods, next to the data folder.
pub const MODS_DIR: &str = "mods";
/// What a mod says about itself, right inside its folder.
pub const MOD_FILE: &str = "mod.ron";
/// Variable naming mod folders while developing.
pub const ENV_MODS: &str = "MGE_MODS";

/// What a mod says about itself in its `mod.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    /// Mods with a larger order lie over those with a smaller one, the same
    /// order goes by the name of the folder.
    pub order: i32,
}

impl Default for ModInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            version: "0.1.0".to_owned(),
            description: String::new(),
            order: 0,
        }
    }
}

/// A mod the game found.
#[derive(Debug, Clone, PartialEq)]
pub struct Mod {
    pub info: ModInfo,
    pub folder: PathBuf,
}

/// The mods that lie over the data, the last one on top. Also those that
/// could not be read, with why.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Mods {
    pub active: Vec<Mod>,
    pub broken: Vec<(PathBuf, String)>,
}

impl Mods {
    /// The mods in `folder`, each folder in it with a `mod.ron`.
    pub fn find_in(folder: &Path) -> Self {
        let mut folders: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.join(MOD_FILE).is_file())
            .collect();
        folders.sort();
        Self::of(folders)
    }

    /// The mods in these folders, sorted by their order.
    pub fn of(folders: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut mods = Self::default();
        for folder in folders {
            match Self::read(&folder) {
                Ok(info) => mods.active.push(Mod { info, folder }),
                Err(error) => mods.broken.push((folder, error)),
            }
        }
        // stable: the same order keeps the order of the folders
        mods.active.sort_by_key(|found| found.info.order);
        mods
    }

    fn read(folder: &Path) -> Result<ModInfo, String> {
        let file = folder.join(MOD_FILE);
        let text = std::fs::read_to_string(&file).map_err(|error| error.to_string())?;
        let mut info: ModInfo = ron::from_str(&text).map_err(|error| error.to_string())?;
        if info.name.trim().is_empty() {
            info.name = (folder.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        Ok(info)
    }

    /// The mods of a start: those `MGE_MODS` names, else the `mods` folder
    /// beside `data`.
    pub fn detect(var: impl Fn(&str) -> Option<String>, data: Option<&Path>) -> Self {
        if let Some(list) = var(ENV_MODS) {
            return Self::of(std::env::split_paths(&list).filter(|path| path.is_dir()));
        }
        match data.and_then(Path::parent) {
            Some(beside) => Self::find_in(&mods_folder(beside)),
            None => Self::default(),
        }
    }

    /// Every file of the mods, relative and with `/`, for the list of an export.
    pub fn files(&self) -> BTreeSet<String> {
        let mut files = BTreeSet::new();
        for found in &self.active {
            collect(&found.folder, &found.folder, &mut files);
        }
        files.remove(MOD_FILE);
        files
    }
}

/// The folder of the mods for data in `folder`: in a macOS bundle the one
/// next to the bundle, players do not look into it.
pub fn mods_folder(folder: &Path) -> PathBuf {
    if folder.ends_with("Contents/Resources")
        && let Some(beside_bundle) = folder
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
    {
        return beside_bundle.join(MODS_DIR);
    }
    folder.join(MODS_DIR)
}

fn collect(root: &Path, folder: &Path, files: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, files);
        } else if let Ok(relative) = path.strip_prefix(root) {
            let parts: Vec<String> = (relative.components())
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            files.insert(parts.join("/"));
        }
    }
}

/// Reads a file from the top most mod that has it, else from the data.
pub struct LayeredReader {
    /// The data first, then the mods from bottom to top.
    layers: Vec<(PathBuf, FileAssetReader)>,
}

impl LayeredReader {
    pub fn new(data: &Path, mods: &Mods) -> Self {
        let folders = std::iter::once(data.to_path_buf())
            .chain(mods.active.iter().map(|found| found.folder.clone()));
        Self {
            layers: folders
                .map(|folder| {
                    let reader = FileAssetReader::new(&folder);
                    (folder, reader)
                })
                .collect(),
        }
    }

    /// The reader of the top most layer that has `path`.
    fn top(&self, path: &Path) -> &FileAssetReader {
        let found = self
            .layers
            .iter()
            .rev()
            .find(|(folder, _)| folder.join(path).exists());
        &found.unwrap_or(&self.layers[0]).1
    }
}

impl AssetReader for LayeredReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        let reader = self.top(path);
        let mut bytes = Vec::new();
        ErasedAssetReader::read(reader, path)
            .await?
            .read_to_end(&mut bytes)
            .await?;
        Ok(VecReader::new(bytes))
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        let reader = self.top(path);
        let mut bytes = Vec::new();
        ErasedAssetReader::read_meta(reader, path)
            .await?
            .read_to_end(&mut bytes)
            .await?;
        Ok(VecReader::new(bytes))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        let mut entries = BTreeSet::new();
        let mut found = false;
        for (folder, _) in &self.layers {
            let Ok(read) = std::fs::read_dir(folder.join(path)) else {
                continue;
            };
            found = true;
            for entry in read.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name.ends_with(".meta") || *name == *MOD_FILE {
                    continue;
                }
                entries.insert(path.join(&*name));
            }
        }
        if !found {
            return Err(AssetReaderError::NotFound(path.to_path_buf()));
        }
        Ok(Box::new(stream::iter(entries)))
    }

    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(self
            .layers
            .iter()
            .any(|(folder, _)| folder.join(path).is_dir()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::block_on;
    use bevy::tasks::futures_lite::StreamExt;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mge-mods-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn write(file: PathBuf, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn read(reader: &LayeredReader, path: &str) -> String {
        block_on(async {
            let mut bytes = Vec::new();
            let mut file = AssetReader::read(reader, Path::new(path)).await.unwrap();
            file.read_to_end(&mut bytes).await.unwrap();
            String::from_utf8(bytes).unwrap()
        })
    }

    #[test]
    fn mods_lie_over_the_data_in_their_order() {
        let root = scratch("layers");
        let data = root.join("data");
        write(data.join("maps/a.map.bin"), "game a");
        write(data.join("maps/b.map.bin"), "game b");
        let mods = root.join(MODS_DIR);
        write(mods.join("high/mod.ron"), "(name: \"High\", order: 5)");
        write(mods.join("high/maps/a.map.bin"), "high a");
        write(mods.join("low/mod.ron"), "(order: 1)");
        write(mods.join("low/maps/a.map.bin"), "low a");
        write(mods.join("low/maps/c.map.bin"), "low c");
        write(mods.join("broken/mod.ron"), "(order: \"x\")");
        write(mods.join("not a mod/maps/a.map.bin"), "never");

        let found = Mods::detect(|_| None, Some(&data));
        let names: Vec<&str> = found.active.iter().map(|m| m.info.name.as_str()).collect();
        assert_eq!(names, ["low", "High"]);
        assert_eq!(found.broken.len(), 1);
        assert!(found.broken[0].0.ends_with("broken"));
        let files: Vec<String> = found.files().into_iter().collect();
        assert_eq!(files, ["maps/a.map.bin", "maps/c.map.bin"]);

        let reader = LayeredReader::new(&data, &found);
        assert_eq!(read(&reader, "maps/a.map.bin"), "high a");
        assert_eq!(read(&reader, "maps/b.map.bin"), "game b");
        assert_eq!(read(&reader, "maps/c.map.bin"), "low c");
        let listed: Vec<PathBuf> = block_on(async {
            AssetReader::read_directory(&reader, Path::new("maps"))
                .await
                .unwrap()
                .collect()
                .await
        });
        assert_eq!(listed.len(), 3);
        assert!(block_on(AssetReader::is_directory(&reader, Path::new("maps"))).unwrap());
        assert!(block_on(AssetReader::read(&reader, Path::new("nothing.bin"))).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_environment_names_mods_and_a_bundle_keeps_them_beside_it() {
        let root = scratch("env");
        write(root.join("one/mod.ron"), "()");
        let list = std::env::join_paths([root.join("one"), root.join("missing")]).unwrap();
        let list = list.to_string_lossy().into_owned();
        let found = Mods::detect(|name| (name == ENV_MODS).then(|| list.clone()), None);
        assert_eq!(found.active.len(), 1);
        assert_eq!(found.active[0].info.version, "0.1.0");
        assert_eq!(
            mods_folder(Path::new("/games/Game.app/Contents/Resources")),
            Path::new("/games/mods")
        );
        assert_eq!(
            mods_folder(Path::new("/games/x")),
            Path::new("/games/x/mods")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
