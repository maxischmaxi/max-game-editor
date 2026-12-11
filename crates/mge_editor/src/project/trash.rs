//! Deleted files go into a trash folder of the project, so a delete is a step of undo.

use super::*;

/// The trash, below the root of a project.
pub const TRASH: &str = ".mge/trash";
/// Unsaved documents a delete took away, inside the folder of its step.
const HELD: &str = ".held";

/// What a delete took away, enough to bring it back.
#[derive(Debug, Clone)]
pub struct Taken {
    /// The folder of the step in the trash, the files keep their paths below it.
    pub slot: PathBuf,
    /// The manifest before the delete.
    world: WorldDef,
    /// Documents that had unsaved changes, their text is in the slot.
    held: Vec<(save::Kind, String)>,
    /// Materials whose last changes were not written yet.
    materials: Vec<(AssetRef, MaterialDef)>,
    /// Entities that lost a reference to what was deleted, by the path of their document.
    entities: Vec<(AssetRef, EntityDef)>,
}

/// What a delete in progress remembers.
pub struct Before {
    taken: Taken,
    /// Entities that can refer to a material, by the path of their document.
    entities: Vec<(AssetRef, EntityDef)>,
}

impl Project {
    /// A new folder in the trash for one step.
    pub fn trash_slot(&self) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("{}-{next}", std::process::id());
        self.root.join(TRASH).join(name)
    }

    /// Takes a file away: into the trash while a delete runs, for good otherwise.
    pub(super) fn discard(&self, file: &Path) -> std::io::Result<()> {
        let Some(slot) = &self.trash else {
            return fs::remove_file(file);
        };
        let relative = file.strip_prefix(&self.root).unwrap_or(file);
        let to = slot.join(relative);
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::rename(file, to)
    }

    /// Files are moved into `slot` until `end_trash`.
    pub fn begin_trash(&mut self, slot: PathBuf) -> Before {
        self.settle_save();
        let trash = self.root.join(TRASH);
        // git and the like leave the trash alone
        if !trash.join(".gitignore").exists() {
            let _ = fs::create_dir_all(&trash);
            let _ = fs::write(trash.join(".gitignore"), "*\n");
        }
        let held = (self.held_documents().into_iter())
            .filter(|(_, _, dirty)| *dirty)
            .map(|(kind, path, _)| (kind, path))
            .collect();
        let materials = (self.materials.iter())
            .filter(|material| material.edited.is_some())
            .map(|material| (material.path.clone(), material.def.clone()))
            .collect();
        let mut entities = Vec::new();
        for doc in self.maps.iter().chain(&self.prefabs) {
            for entity in &doc.def.entities {
                let painted = (entity.components.iter()).any(|component| {
                    matches!(component, ComponentDef::Mesh(_) | ComponentDef::Sprite(_))
                });
                if painted {
                    entities.push((doc.path.clone(), entity.clone()));
                }
            }
        }
        // the unsaved text is needed before the document goes
        let taken = Taken {
            slot: slot.clone(),
            world: self.world.clone(),
            held,
            materials,
            entities: Vec::new(),
        };
        let before = Before { taken, entities };
        for (kind, path) in &before.taken.held {
            if let Some(text) = self.held_text(*kind, path) {
                let file = slot.join(HELD).join(path);
                let _ = file.parent().map(fs::create_dir_all);
                let _ = fs::write(file, text);
            }
        }
        self.trash = Some(slot);
        before
    }

    /// Ends a delete, what it took away is in the answer, `None` when nothing went.
    pub fn end_trash(&mut self, before: Before) -> Option<Taken> {
        self.trash = None;
        let mut taken = before.taken;
        let mut files = Vec::new();
        collect_files(&taken.slot, &taken.slot, &mut files);
        if files.iter().all(|file| file.starts_with(HELD)) && taken.world == self.world {
            let _ = fs::remove_dir_all(&taken.slot);
            return None;
        }
        let left: HashSet<String> = (self.held_documents().into_iter())
            .map(|(_, path, _)| path)
            .collect();
        // documents that stayed keep their unsaved changes themselves
        taken.held.retain(|(_, path)| {
            let gone = !left.contains(path);
            if !gone {
                let _ = fs::remove_file(taken.slot.join(HELD).join(path));
            }
            gone
        });
        let kept: HashSet<&AssetRef> = self.materials.iter().map(|m| &m.path).collect();
        taken.materials.retain(|(path, _)| !kept.contains(path));
        for (path, entity) in before.entities {
            let now = (self.maps.iter().chain(&self.prefabs))
                .find(|doc| doc.path == path)
                .and_then(|doc| doc.def.entities.iter().find(|e| e.id == entity.id));
            if now.is_some_and(|now| *now != entity) {
                taken.entities.push((path, entity));
            }
        }
        Some(taken)
    }

    /// Brings back what a delete took away. Answers the files that came back.
    pub fn bring_back(&mut self, taken: &Taken) -> Result<Vec<String>> {
        self.settle_save();
        let mut files = Vec::new();
        collect_files(&taken.slot, &taken.slot, &mut files);
        let mut back = Vec::new();
        for relative in files {
            if relative.starts_with(HELD) {
                continue;
            }
            let to = self.root.join(&relative);
            if to.exists() {
                bevy::log::warn!("{} is there again, it stays", relative.display());
                continue;
            }
            if let Some(folder) = to.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::rename(taken.slot.join(&relative), &to)?;
            back.push(relative.to_string_lossy().replace('\\', "/"));
        }

        // the manifest gets back what it lost, what changed since stays
        let before = &taken.world;
        let world = &mut self.world;
        fn merge(now: &mut Vec<NamedRef>, before: &[NamedRef]) {
            for (index, entry) in before.iter().enumerate() {
                if !now.iter().any(|other| other.path == entry.path) {
                    now.insert(index.min(now.len()), entry.clone());
                }
            }
        }
        merge(&mut world.maps, &before.maps);
        merge(&mut world.prefabs, &before.prefabs);
        merge(&mut world.materials, &before.materials);
        merge(&mut world.documents, &before.documents);
        for (file, import) in &before.imports {
            world
                .imports
                .entry(file.clone())
                .or_insert_with(|| import.clone());
        }
        if before.default_map.is_some() && world.default_map != before.default_map {
            let there =
                (world.maps.iter()).any(|map| Some(&map.name) == before.default_map.as_ref());
            if there {
                world.default_map = before.default_map.clone();
            }
        }
        self.world_dirty = true;
        self.adopt()?;

        for (kind, path) in &taken.held {
            self.take_in(*kind, path, &taken.slot.join(HELD), true)?;
        }
        for (path, def) in &taken.materials {
            if let Some(index) = self.materials.iter().position(|m| m.path == *path) {
                self.set_material(index, def.clone());
            }
        }
        for (path, entity) in &taken.entities {
            let doc = (self.maps.iter_mut().chain(&mut self.prefabs)).find(|doc| doc.path == *path);
            let Some(doc) = doc else { continue };
            if let Some(now) = doc.def.entities.iter_mut().find(|e| e.id == entity.id) {
                *now = entity.clone();
                doc.dirty = true;
                doc.revision += 1;
            }
        }
        for doc in &mut self.animators {
            doc.gone &= !back.iter().any(|file| file == doc.path.as_str());
        }
        for doc in &mut self.behaviors {
            doc.gone &= !back.iter().any(|file| file == doc.path.as_str());
        }
        let _ = fs::remove_dir_all(&taken.slot);
        self.touch();
        self.scan_assets();
        Ok(back)
    }

    /// Reads the documents the manifest names that the editor does not hold.
    fn adopt(&mut self) -> Result<()> {
        let root = self.root.clone();
        for (index, entry) in self.world.maps.clone().iter().enumerate() {
            if !self.maps.iter().any(|map| map.path == entry.path) {
                let doc = read_map(&root, entry, &mut |_, _| {})?;
                self.maps.insert(index.min(self.maps.len()), doc);
            }
        }
        for entry in self.world.prefabs.clone() {
            if !self.prefabs.iter().any(|doc| doc.path == entry.path) {
                self.prefabs.push(read_prefab(&root, &entry)?);
            }
        }
        for entry in self.world.materials.clone() {
            if !self.materials.iter().any(|doc| doc.path == entry.path) {
                self.materials.push(read_material(&root, &entry)?);
            }
        }
        for entry in self.world.documents.clone() {
            let path = entry.path.as_str();
            let read = |file: &str| fs::read(root.join(file));
            macro_rules! adopt {
                ($docs:ident, $doc:ident, $def:ident, $is:ident) => {
                    if $is(path) && !self.$docs.iter().any(|doc| doc.path == entry.path) {
                        let def = $def::decode(&read(path)?)?;
                        (self.$docs).push($doc::new(entry.name.clone(), entry.path.clone(), def));
                    }
                };
            }
            adopt!(tables, TableDoc, TableDef, is_table);
            adopt!(interfaces, UiDoc, UiDef, is_ui);
            adopt!(cues, CueDoc, CueDef, is_cue);
            adopt!(effects, EffectDoc, EffectDef, is_effect);
            adopt!(sheets, SheetDoc, SpriteSheetDef, is_sheet);
            adopt!(texts, TextDoc, TextDef, is_text);
        }
        Ok(())
    }
}

/// The files below `folder`, relative to `base`.
pub(crate) fn collect_files(base: &Path, folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(base, &path, files);
        } else if let Ok(relative) = path.strip_prefix(base) {
            files.push(relative.to_owned());
        }
    }
}

/// Clears what editors that ended left in the trash, their steps of undo are gone.
pub(crate) fn clear_trash(root: &Path) {
    let Ok(entries) = fs::read_dir(root.join(TRASH)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let pid = name
            .split('-')
            .next()
            .and_then(|pid| pid.parse::<u32>().ok());
        let Some(pid) = pid else { continue };
        if pid != std::process::id() && !crate::mcp::discovery::alive(pid) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> (Project, PathBuf) {
        let root = std::env::temp_dir().join(format!("mge_trash_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        (Project::open(&root).unwrap(), root)
    }

    #[test]
    fn a_deleted_table_with_unsaved_changes_comes_back() {
        let (mut project, root) = project("table");
        let index = project.add_table("loot").unwrap();
        let path = project.tables[index].path.clone();
        project.save().unwrap();
        project.tables[index].def.row_type = "changed".into();
        project.tables[index].touch();
        let edited = project.tables[index].def.clone();

        let before = project.begin_trash(project.trash_slot());
        project.remove_table(index).unwrap();
        let taken = project.end_trash(before).unwrap();
        assert!(!root.join(path.as_str()).exists());
        assert!(project.tables.iter().all(|doc| doc.path != path));

        let back = project.bring_back(&taken).unwrap();
        assert_eq!(back, vec![path.0.clone()]);
        let doc = project.tables.iter().find(|doc| doc.path == path).unwrap();
        assert_eq!(doc.def, edited);
        assert!(doc.dirty);
        assert!(
            project
                .world
                .documents
                .iter()
                .any(|entry| entry.path == path)
        );
        assert!(!taken.slot.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_deleted_map_comes_back_in_its_place() {
        let (mut project, root) = project("map");
        project.add_map(mge_format::MapKind::default());
        project.save().unwrap();
        let names = |project: &Project| -> Vec<String> {
            project.maps.iter().map(|map| map.name.clone()).collect()
        };
        let all = names(&project);
        let before = project.begin_trash(project.trash_slot());
        project.remove_map(0).unwrap();
        let taken = project.end_trash(before).unwrap();
        assert_eq!(project.maps.len(), all.len() - 1);
        project.bring_back(&taken).unwrap();
        assert_eq!(names(&project), all);
        assert_eq!(
            project
                .world
                .maps
                .iter()
                .map(|map| &map.name)
                .collect::<Vec<_>>(),
            all.iter().collect::<Vec<_>>()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn without_a_delete_running_files_are_gone_for_good() {
        let (project, root) = project("gone");
        let file = root.join("assets/x.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "x").unwrap();
        project.discard(&file).unwrap();
        assert!(!file.exists());
        assert!(!root.join(TRASH).exists());
        let _ = fs::remove_dir_all(&root);
    }
}
