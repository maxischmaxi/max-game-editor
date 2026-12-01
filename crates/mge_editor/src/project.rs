//! A world project on disk: the manifest plus its map documents.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use mge_format::{
    AssetRef, ComponentDef, CustomMaterialDef, Document, EntityDef, LightDef, LightKind, MapDef,
    MapKind, MaterialDef, NamedRef, PrefabDef, Rgba, ShaderParam, TransformDef, WorldDef,
};
use mge_runtime::TEMPLATE_SHADER;

use crate::history::History;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const WORLD_EXTENSION: &str = ".world.ron";

/// An open map. Prefabs use it too, with their entities in a map of their own.
pub struct MapDoc {
    pub name: String,
    pub path: AssetRef,
    pub def: MapDef,
    pub history: History,
    pub dirty: bool,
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
    /// Files below `assets`, relative to `root`.
    pub assets: Vec<String>,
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
            maps.push(MapDoc {
                name: map.name.clone(),
                path: map.path.clone(),
                def,
                history: History::default(),
                dirty: false,
            });
        }
        let mut prefabs = Vec::new();
        for prefab in &world.prefabs {
            let def = PrefabDef::decode(&fs::read(root.join(prefab.path.as_str()))?)?;
            prefabs.push(MapDoc {
                name: prefab.name.clone(),
                path: prefab.path.clone(),
                def: MapDef {
                    entities: def.entities,
                    ..Default::default()
                },
                history: History::default(),
                dirty: false,
            });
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
            assets: Vec::new(),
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
            assets: Vec::new(),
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
        self.maps.push(MapDoc {
            name,
            path,
            def,
            history: History::default(),
            dirty: true,
        });
        self.maps.len() - 1
    }

    /// Renames a map together with its file.
    pub fn rename_map(&mut self, index: usize, name: &str) -> Result<()> {
        let valid = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Err("map names may only contain letters, digits, _ and -".into());
        }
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
        write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
        self.world_dirty = false;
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
        self.prefabs.push(MapDoc {
            name,
            path,
            def: MapDef {
                entities: def.entities,
                ..Default::default()
            },
            history: History::default(),
            dirty: false,
        });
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

    /// Deletes a material and clears every reference to it.
    pub fn remove_material(&mut self, index: usize) -> Result<()> {
        let material = self.materials.remove(index);
        self.world.materials.retain(|entry| entry.path != material.path);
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
        fs::remove_file(self.root.join(file))?;
        self.assets.retain(|other| other != file);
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
        write(&self.root.join(material.path.as_str()), &material.def.to_ron()?)?;
        Ok(material.path.clone())
    }

    /// Copies a file into `assets` and returns its reference. A text gltf
    /// gets its own folder together with the files it points to.
    pub fn import(&mut self, source: &Path) -> Result<AssetRef> {
        let file_name = source.file_name().ok_or("not a file")?;
        let is_gltf = source.extension().is_some_and(|ext| ext == "gltf");
        let mut dir = self.root.join("assets");
        if is_gltf {
            dir.push(source.file_stem().unwrap_or(file_name));
        }
        fs::create_dir_all(&dir)?;
        let target = dir.join(file_name);
        if !same_file(source, &target) {
            fs::copy(source, &target)?;
        }
        if is_gltf {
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
        self.scan_assets();
        let relative = target.strip_prefix(&self.root)?;
        Ok(AssetRef::new(relative.to_string_lossy().replace('\\', "/")))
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
        self.assets = found;
    }

    pub fn is_dirty(&self) -> bool {
        self.world_dirty || self.maps.iter().chain(&self.prefabs).any(|doc| doc.dirty)
    }

    /// Writes everything that changed.
    pub fn save(&mut self) -> Result<()> {
        if self.world_dirty {
            write(&self.root.join(&self.world_file), &self.world.to_ron()?)?;
            self.world_dirty = false;
        }
        for map in &mut self.maps {
            if map.dirty {
                write(&self.root.join(map.path.as_str()), &map.def.to_ron()?)?;
                map.dirty = false;
            }
        }
        for index in 0..self.prefabs.len() {
            self.write_prefab(index)?;
        }
        Ok(())
    }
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

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // write to a sibling first so a crash never leaves a half written document
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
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
