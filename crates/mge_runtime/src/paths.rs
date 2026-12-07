use std::path::{Path, PathBuf};

use bevy::asset::AssetPath;
use mge_format::AssetRef;

/// Top-level folders of a world that hold documents.
pub const DOCUMENT_DIRS: [&str; 7] = [
    "maps",
    "prefabs",
    "materials",
    "tables",
    "ui",
    "audio",
    "text",
];

/// Root folder of the world a document belongs to.
///
/// Documents inside `maps/`, `prefabs/` or `materials/` resolve to the parent
/// of that folder, everything else to its own folder.
pub fn world_root(document: &AssetPath<'_>) -> AssetPath<'static> {
    let path = document.path();
    let mut root: Option<&Path> = None;
    for dir in path.ancestors().skip(1) {
        let is_document_dir = dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| DOCUMENT_DIRS.contains(&name));
        if is_document_dir {
            root = dir.parent();
            break;
        }
    }
    let root: PathBuf = root
        .or_else(|| path.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default();
    AssetPath::from_path_buf(root).with_source(document.source().clone_owned())
}

/// Resolves a world-relative reference against the world root.
pub fn resolve(root: &AssetPath<'static>, reference: &AssetRef) -> AssetPath<'static> {
    AssetPath::from_path_buf(root.path().join(reference.as_str()))
        .with_source(root.source().clone_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_of_world_file() {
        let root = world_root(&AssetPath::from("demo/game.world.ron"));
        assert_eq!(root.path(), Path::new("demo"));
    }

    #[test]
    fn root_of_nested_document() {
        let root = world_root(&AssetPath::from("demo/maps/caves/level1.map.ron"));
        assert_eq!(root.path(), Path::new("demo"));
    }

    #[test]
    fn keeps_source() {
        let root = world_root(&AssetPath::from("project://prefabs/car.prefab.ron"));
        let resolved = resolve(&root, &AssetRef::new("assets/car.glb"));
        assert_eq!(resolved.to_string(), "project://assets/car.glb");
    }
}
