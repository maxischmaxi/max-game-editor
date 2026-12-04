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
    AnimClipDef, AnimatorDef, AssetRef, ComponentDef, Document, LodAssetDef, MaterialDef,
    PrefabDef, References, RigDef, StandardMaterialDef,
};
use mge_runtime::texture::{TEXTURE_EXTENSION, bake_texture};

use crate::{
    gltf_anim,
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

struct Exporter<'a> {
    root: &'a Path,
    target: &'a Path,
    raw: BTreeSet<String>,
    /// Textures written with their mip chain, they have no source to copy.
    baked: BTreeSet<String>,
    report: ExportReport,
}

impl Exporter<'_> {
    /// Writes the binary variant of a document and notes its raw references.
    fn document<D: Document + References>(&mut self, path: &AssetRef, mut def: D) -> Result<()> {
        def.visit_refs(&mut |reference| {
            if reference.is_document() {
                *reference = reference.to_binary();
            } else if !self.baked.contains(&reference.0) {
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

    /// A document as it is open, else as it is on disk. Notes it as missing when it is neither.
    fn stored<D: Document + Clone>(
        &mut self,
        open: Option<&D>,
        path: &AssetRef,
    ) -> Option<D> {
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

    /// Points the textures of a material at files that hold their mip chain.
    ///
    /// Sources that are not plain 8 bit color images keep their reference.
    fn bake_textures(&mut self, def: &mut StandardMaterialDef) -> Result<()> {
        let slots = [
            (&mut def.base_color_texture, true),
            (&mut def.emissive_texture, true),
            (&mut def.metallic_roughness_texture, false),
            (&mut def.normal_map_texture, false),
            (&mut def.occlusion_texture, false),
            (&mut def.detail.color_texture, true),
            (&mut def.detail.normal_texture, false),
        ];
        for (slot, srgb) in slots {
            let Some(texture) = slot else {
                continue;
            };
            // the same file can be color in one material and data in another
            let space = if srgb { "srgb" } else { "linear" };
            let baked = Path::new(texture.as_str())
                .with_extension(format!("{space}.{TEXTURE_EXTENSION}"))
                .to_string_lossy()
                .replace('\\', "/");
            if !self.baked.contains(&baked) {
                let inside = Path::new(texture.as_str())
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)));
                let Some(file) = inside
                    .then(|| image::open(self.root.join(texture.as_str())).ok())
                    .flatten()
                    .and_then(|source| match source {
                        image::DynamicImage::ImageRgb8(_) | image::DynamicImage::ImageRgba8(_) => {
                            let pixels = source.into_rgba8();
                            let (width, height) = pixels.dimensions();
                            bake_texture(pixels.into_raw(), width, height, srgb)
                        }
                        _ => None,
                    })
                else {
                    continue;
                };
                let target = self.target.join(&baked);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(target, file)?;
                self.report.files += 1;
                self.baked.insert(baked.clone());
            }
            *texture = AssetRef::new(&baked);
        }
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
/// The rig of the model a clip was made for, with its bones and its body parts, guessed from
/// the names of the bones when nobody named them. None when the model is no skeleton with body
/// parts or cannot be read.
fn rig_of(project: &Project, model: &AssetRef) -> Option<RigDef> {
    let path = RigDef::path_for(model);
    let open = project.rigs.iter().find(|doc| doc.path == path);
    let mut rig = match open {
        Some(doc) => doc.def.clone(),
        None => fs::read(project.root.join(path.as_str()))
            .ok()
            .and_then(|bytes| RigDef::decode(&bytes).ok())
            .unwrap_or_else(|| RigDef::new(model.clone(), 0)),
    };
    let file = project.root.join(model.as_str());
    rig.skeleton = gltf_anim::rig_bones(&file, rig.scene).ok()?;
    if rig.humanoid.is_empty() {
        let names: Vec<String> = rig.skeleton.iter().map(|bone| bone.name.clone()).collect();
        rig.humanoid = mge_anim::guess_humanoid(&names);
    }
    (!rig.humanoid.is_empty()).then_some(rig)
}

pub fn export(project: &Project, target: &Path) -> Result<ExportReport> {
    fs::create_dir_all(target)?;
    if same_file(&project.root, target) {
        return Err("the export folder must not be the project folder".into());
    }
    let mut exporter = Exporter {
        root: &project.root,
        target,
        raw: BTreeSet::new(),
        baked: BTreeSet::new(),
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
        let mut def = material.def.clone();
        exporter.bake_textures(match &mut def {
            MaterialDef::Standard(standard) => standard,
            MaterialDef::Custom(custom) => &mut custom.base,
        })?;
        exporter.document(&material.path, def)?;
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
    for lod in &project.lods {
        if !used.contains(&lod.path) {
            continue;
        }
        exporter.document(&lod.path, lod.def.clone())?;
        if lod.def.has_generated() {
            let meshes = LodAssetDef::meshes_path(&lod.path);
            let file = target.join(meshes.as_str());
            fs::write(file, lod.meshes.to_bytes()?)?;
            exporter.report.files += 1;
        }
    }

    // animators bring their clips along, opened in the editor or not
    let mut clips = BTreeSet::new();
    for path in used.iter().filter(|path| project::is_animator(path.as_str())) {
        let open = project.animators.iter().find(|doc| doc.path == *path);
        let Some(def) = exporter.stored::<AnimatorDef>(open.map(|doc| &doc.def), path) else {
            continue;
        };
        clips.extend(def.clips.iter().map(|clip| clip.path.clone()));
        exporter.document(path, def)?;
    }
    // a clip says which model it was made for when that model has body parts, so a game can
    // play it on another one
    let mut rigs: BTreeMap<AssetRef, RigDef> = BTreeMap::new();
    for path in &clips {
        let open = project.clips.iter().find(|doc| doc.path == *path);
        let Some(mut def) = exporter.stored::<AnimClipDef>(open.map(|doc| &doc.def), path) else {
            continue;
        };
        if let Some(model) = def.model.take() {
            let at = RigDef::path_for(&model);
            if !rigs.contains_key(&at)
                && let Some(rig) = rig_of(project, &model)
            {
                rigs.insert(at.clone(), rig);
            }
            if rigs.contains_key(&at) {
                def.model = Some(model);
            }
        }
        exporter.document(path, def)?;
    }

    // an animated model brings what its skeleton means, for the chains a game reaches with
    let mut rigged = BTreeSet::new();
    for doc in project.maps.iter().chain(&project.prefabs) {
        for entity in &doc.def.entities {
            let animated = entity
                .components
                .iter()
                .any(|component| matches!(component, ComponentDef::Animator(_)));
            let model = entity.components.iter().find_map(|component| match component {
                ComponentDef::Model(model) => Some(&model.source),
                _ => None,
            });
            if let (true, Some(model)) = (animated, model) {
                rigged.insert(RigDef::path_for(model));
            }
        }
    }
    for path in &rigged {
        if rigs.contains_key(path) {
            continue;
        }
        let open = project.rigs.iter().find(|doc| doc.path == *path);
        // most models have none
        if open.is_none() && !project.root.join(path.as_str()).is_file() {
            continue;
        }
        if let Some(mut def) = exporter.stored::<RigDef>(open.map(|doc| &doc.def), path) {
            let model = project.root.join(def.model.as_str());
            if let Ok(bones) = gltf_anim::rig_bones(&model, def.scene) {
                def.skeleton = bones;
            }
            rigs.insert(path.clone(), def);
        }
    }
    for (path, def) in rigs {
        exporter.document(&path, def)?;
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
        fs::write(root.join("assets/anims/walk.anim.ron"), walk.to_ron().unwrap()).unwrap();
        fs::write(root.join("assets/anims/idle.anim.ron"), walk.to_ron().unwrap()).unwrap();
        fs::write(root.join("assets/anims/unused.anim.ron"), walk.to_ron().unwrap()).unwrap();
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
        fs::write(root.join("assets/anims/run.anim.ron"), run.to_ron().unwrap()).unwrap();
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
        editor.add_entity("hero", None, vec![model("assets/hero.glb"), component.clone()]);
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
        assert_eq!(exported.clips[0].path.as_str(), "assets/anims/walk.anim.bin");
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

        let report = export(&editor.project, &target).unwrap();
        // two bakes and the file that could not be read
        assert_eq!(report.files, 3);
        assert!(!target.join("textures/rock.png").exists());
        assert!(target.join("textures/broken.png").exists());
        let color = fs::read(target.join("textures/rock.srgb.mgetex")).unwrap();
        let image = mge_runtime::texture::read_texture(&color).unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        assert!(target.join("textures/rock.linear.mgetex").exists());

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
            Some(AssetRef::new("textures/rock.linear.mgetex"))
        );
        assert_eq!(
            def.occlusion_texture,
            Some(AssetRef::new("textures/broken.png"))
        );
        let _ = fs::remove_dir_all(&base);
    }
}
