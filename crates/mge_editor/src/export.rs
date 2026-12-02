//! Bakes a project into the folder a game ships: binary documents plus only
//! the raw files they reference.

use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

use bevy::prelude::*;
use mge_format::{AssetRef, Document, PrefabDef, References};

use crate::{
    project::{Project, Result, gltf_uris, same_file},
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

struct Exporter<'a> {
    root: &'a Path,
    target: &'a Path,
    raw: BTreeSet<String>,
    report: ExportReport,
}

impl Exporter<'_> {
    /// Writes the binary variant of a document and notes its raw references.
    fn document<D: Document + References>(&mut self, path: &AssetRef, mut def: D) -> Result<()> {
        def.visit_refs(&mut |reference| {
            if reference.is_document() {
                *reference = reference.to_binary();
            } else {
                self.raw.insert(reference.0.clone());
            }
        });
        let file = self.target.join(path.to_binary().as_str());
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(file, def.to_bytes()?)?;
        self.report.documents += 1;
        Ok(())
    }

    fn copy(&mut self, relative: &str) -> Result<()> {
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
        fs::copy(source, file)?;
        self.report.files += 1;
        Ok(())
    }
}

/// Exports the project as it is in memory, saved or not.
pub fn export(project: &Project, target: &Path) -> Result<ExportReport> {
    fs::create_dir_all(target)?;
    if same_file(&project.root, target) {
        return Err("the export folder must not be the project folder".into());
    }
    let mut exporter = Exporter {
        root: &project.root,
        target,
        raw: BTreeSet::new(),
        report: ExportReport::default(),
    };
    exporter.document(&AssetRef::new(&project.world_file), project.world.clone())?;
    for map in &project.maps {
        exporter.document(&map.path, map.def.clone())?;
        for tile in map.def.terrain.iter().flat_map(|terrain| &terrain.tiles) {
            if let Some(data) = map.field.tile(tile.coord) {
                exporter.document(&tile.path, data.clone())?;
            }
        }
    }
    for prefab in &project.prefabs {
        let def = PrefabDef {
            entities: prefab.def.entities.clone(),
        };
        exporter.document(&prefab.path, def)?;
    }
    for material in &project.materials {
        exporter.document(&material.path, material.def.clone())?;
    }
    let mut used = BTreeSet::new();
    for doc in project.maps.iter().chain(&project.prefabs) {
        used.extend(doc.def.refs());
    }
    for collider in &project.colliders {
        if used.contains(&collider.path) {
            exporter.document(&collider.path, collider.def.clone())?;
        }
    }

    // text gltf files bring their buffers and textures along
    let mut files = exporter.raw.clone();
    for file in &exporter.raw {
        if !file.ends_with(".gltf") {
            continue;
        }
        let Ok(text) = fs::read_to_string(project.root.join(file)) else {
            continue;
        };
        let dir = Path::new(file).parent().unwrap_or(Path::new(""));
        for uri in gltf_uris(&text) {
            files.insert(dir.join(uri).to_string_lossy().replace('\\', "/"));
        }
    }
    for file in &files {
        exporter.copy(file)?;
    }
    Ok(exporter.report)
}

/// Result of the folder dialog that is currently open.
#[derive(Resource, Default)]
struct ExportDialog(Option<Mutex<Receiver<Option<PathBuf>>>>);

pub fn plugin(app: &mut App) {
    app.init_resource::<ExportDialog>()
        .add_systems(Update, export_dialog);
}

fn export_dialog(mut editor: ResMut<Editor>, mut dialog: ResMut<ExportDialog>) {
    if editor.export_requested {
        editor.export_requested = false;
        if dialog.0.is_none() {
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
            editor.status = match export(&editor.project, &folder) {
                Ok(report) => format!("{} to {}", report.summary(), folder.display()),
                Err(error) => format!("export failed: {error}"),
            };
        }
        Ok(None) | Err(TryRecvError::Disconnected) => dialog.0 = None,
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{ComponentDef, MapDef, MaterialDef, SpriteDef, WorldDef};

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
            1 + world.maps.len() + world.materials.len()
        );
        let map = &world.maps[0].path;
        assert!(map.as_str().ends_with(".map.bin"));
        let map = MapDef::from_bytes(&fs::read(target.join(map.as_str())).unwrap()).unwrap();
        assert_eq!(map, editor.map().def);
        assert!(target.join(material.to_binary().as_str()).exists());
        let _ = fs::remove_dir_all(&base);
    }
}
