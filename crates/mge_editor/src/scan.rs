//! Reads what lies below `assets`, apart from the project so a thread can do it.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    time::SystemTime,
};

use mge_format::{AssetRef, ColliderAssetDef, Document, LodAssetDef, LodMeshesDef};

use crate::project::{COLLIDER_EXTENSION, LOD_EXTENSION, LOD_MESH_EXTENSION, RIG_EXTENSION};

/// Size and time of the last change of a file.
pub type FileMeta = (u64, Option<SystemTime>);

/// What a walk over the assets found.
#[derive(Default)]
pub struct Scan {
    /// The files to pick from, sorted and relative to the root.
    pub files: Vec<String>,
    pub meta: HashMap<String, FileMeta>,
    /// Collider documents that were not known yet.
    pub colliders: Vec<(String, ColliderAssetDef)>,
    /// Detail levels that were not known yet, with their geometry.
    pub lods: Vec<(String, LodAssetDef, LodMeshesDef)>,
}

/// Size and time of one file, `None` when it is gone.
pub fn meta_of(file: &Path) -> Option<FileMeta> {
    let meta = fs::metadata(file).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// Lists the files of the project at `root`. Documents in `known` are not read again.
pub fn walk(root: &Path, known: &HashSet<String>) -> Scan {
    let mut found = Vec::new();
    let mut scan = Scan::default();
    let mut pending = vec![root.join("assets")];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            let path = entry.path();
            // follows links like `Path::is_dir` does
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                pending.push(path);
            } else if let Ok(relative) = path.strip_prefix(root) {
                let file = relative.to_string_lossy().replace('\\', "/");
                scan.meta
                    .insert(file.clone(), (meta.len(), meta.modified().ok()));
                found.push(file);
            }
        }
    }
    found.sort();
    for file in found {
        // collider files are documents, they open in their own workspace
        if file.ends_with(COLLIDER_EXTENSION) {
            if !known.contains(&file)
                && let Some(def) = read(root, &file, ColliderAssetDef::decode)
            {
                scan.colliders.push((file, def));
            }
        // so are the detail levels, their geometry is not an asset to pick at all
        } else if file.ends_with(LOD_EXTENSION) {
            if !known.contains(&file)
                && let Some(def) = read(root, &file, LodAssetDef::decode)
            {
                let meshes = LodAssetDef::meshes_path(&AssetRef::new(file.as_str()));
                let meshes = read(root, meshes.as_str(), LodMeshesDef::decode).unwrap_or_default();
                scan.lods.push((file, def, meshes));
            }
        } else if !file.ends_with(LOD_MESH_EXTENSION) && !file.ends_with(RIG_EXTENSION) {
            scan.files.push(file);
        }
    }
    scan
}

fn read<T, E>(root: &Path, file: &str, decode: impl Fn(&[u8]) -> Result<T, E>) -> Option<T> {
    let bytes = fs::read(root.join(file)).ok()?;
    decode(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jobs::Job, project::Project};

    #[test]
    fn a_walk_on_a_thread_lists_what_the_project_lists() {
        let root = std::env::temp_dir().join(format!("mge_scan_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("assets/models/deep")).unwrap();
        fs::write(root.join("assets/models/deep/tree.glb"), b"tree").unwrap();
        fs::write(root.join("assets/models/tree.lodmesh.bin"), b"mesh").unwrap();
        fs::write(root.join("assets/models/tree.rig.ron"), b"rig").unwrap();
        fs::write(root.join("assets/bark.png"), b"bark!").unwrap();
        let mut project = Project::open(&root).unwrap();
        project.scan_assets();

        let (folder, known) = (root.clone(), HashSet::new());
        let scan = Job::quiet("scan", move |_| Ok(walk(&folder, &known)))
            .wait()
            .unwrap();
        assert_eq!(scan.files, project.assets);
        assert_eq!(
            scan.files,
            ["assets/bark.png", "assets/models/deep/tree.glb"]
        );
        assert_eq!(scan.meta["assets/bark.png"].0, 5);
        assert_eq!(scan.meta.len(), 4);
        let _ = fs::remove_dir_all(&root);
    }
}
