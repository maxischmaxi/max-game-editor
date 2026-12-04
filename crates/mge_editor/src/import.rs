//! Work around project files: import, dropped files and material autosave.

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::Duration,
};

use bevy::{asset::AssetPath, prelude::*, window::FileDragAndDrop};
use mge_format::{AnimClipDef, AssetRef, Document, MaterialDef, Rgba, StandardMaterialDef};
use mge_runtime::MgeMaterial;

use crate::{
    PROJECT_SOURCE, bvh, fbx, glb_write, gltf_anim,
    import_plan::{self, Plan, Role, Step},
    project::{CLIP_EXTENSION, Result},
    state::{Editor, ImportPick, Sync},
};

/// Pause after the last edit before a material is written.
const WRITE_DELAY: Duration = Duration::from_millis(120);

/// Result of the file dialog that is currently open.
#[derive(Resource, Default)]
struct ImportDialog(Option<Mutex<Receiver<Vec<PathBuf>>>>);

pub fn plugin(app: &mut App) {
    app.init_resource::<ImportDialog>().add_systems(
        Update,
        (
            import_dialog,
            dropped_files,
            write_materials,
            rebuild_on_reload,
        ),
    );
}

/// Grayscale picture with its size.
fn gray(path: &Path) -> Result<image::GrayImage> {
    Ok(image::open(path)?.into_luma8())
}

/// Turns a DirectX normal map into the OpenGL layout.
fn flip_green(source: &Path, target: &Path) -> Result<()> {
    let mut picture = image::open(source)?.into_rgb8();
    for pixel in picture.pixels_mut() {
        pixel.0[1] = 255 - pixel.0[1];
    }
    picture.save(target)?;
    Ok(())
}

/// Writes roughness into green and metalness into blue, as glTF does.
fn pack(roughness: Option<&Path>, metalness: Option<&Path>, target: &Path) -> Result<()> {
    let roughness = roughness.map(gray).transpose()?;
    let mut metalness = metalness.map(gray).transpose()?;
    let (width, height) = roughness
        .as_ref()
        .or(metalness.as_ref())
        .map(|picture| picture.dimensions())
        .ok_or("nothing to pack")?;
    if let Some(picture) = &mut metalness
        && picture.dimensions() != (width, height)
    {
        *picture = image::imageops::resize(
            picture,
            width,
            height,
            image::imageops::FilterType::Triangle,
        );
    }
    let packed = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            255,
            roughness
                .as_ref()
                .map_or(255, |picture| picture.get_pixel(x, y).0[0]),
            metalness
                .as_ref()
                .map_or(0, |picture| picture.get_pixel(x, y).0[0]),
        ])
    });
    packed.save(target)?;
    Ok(())
}

/// Material that uses the enabled textures of a set.
fn set_material(plan: &Plan, set: usize) -> Option<StandardMaterialDef> {
    let texture = |role| {
        plan.texture(set, role)
            .map(|item| AssetRef::new(item.target.clone()))
    };
    let mut def = StandardMaterialDef {
        base_color_texture: texture(Role::BaseColor),
        normal_map_texture: texture(Role::NormalGl).or_else(|| texture(Role::NormalDx)),
        occlusion_texture: texture(Role::Occlusion),
        emissive_texture: texture(Role::Emissive),
        metallic_roughness_texture: texture(Role::Roughness).or_else(|| texture(Role::Metallic)),
        ..default()
    };
    // the textures scale these factors
    if plan.texture(set, Role::Roughness).is_some() {
        def.perceptual_roughness = 1.0;
    }
    if plan.texture(set, Role::Metallic).is_some() {
        def.metallic = 1.0;
    }
    if def.emissive_texture.is_some() {
        def.emissive = Rgba::WHITE;
    }
    let used = def.base_color_texture.is_some()
        || def.normal_map_texture.is_some()
        || def.occlusion_texture.is_some()
        || def.emissive_texture.is_some()
        || def.metallic_roughness_texture.is_some();
    used.then_some(def)
}

/// Folder for the animations of a model in the project.
fn clip_dir(root: &Path, model: &str) -> PathBuf {
    let stem = Path::new(model)
        .file_stem()
        .map(|stem| gltf_anim::file_stem(&stem.to_string_lossy()))
        .unwrap_or_default();
    root.join("assets/anims").join(stem)
}

/// Writes clips into a folder, next to the ones already there. Returns how many.
fn write_clips(dir: &Path, clips: &[(String, AnimClipDef)]) -> Result<usize> {
    let mut taken: Vec<String> = Vec::new();
    for (name, clip) in clips {
        let base = gltf_anim::file_stem(name);
        let mut file = base.clone();
        let mut n = 2;
        // clips of an earlier import are kept
        while taken.contains(&file) || dir.join(format!("{file}{CLIP_EXTENSION}")).exists() {
            file = format!("{base}_{n}");
            n += 1;
        }
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(format!("{file}{CLIP_EXTENSION}")), clip.to_ron()?)?;
        taken.push(file);
    }
    Ok(clips.len())
}

/// Reads a model of a foreign format and writes it as glTF, its animations
/// as clips. A file with bones only, like a motion without its character,
/// leaves just the clips. Returns whether a model was written and how many clips.
fn convert_model(root: &Path, source: &Path, target: &str) -> Result<(bool, usize)> {
    let bvh = source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("bvh"));
    let mut model = if bvh {
        bvh::read(source)?
    } else {
        fbx::read(source)?
    };
    let seen = model.has_geometry();
    if !seen && model.clips.is_empty() {
        return Err("neither a mesh nor an animation in it".into());
    }
    if seen {
        let file = root.join(target);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(file, glb_write::write(&model))?;
        for (_, clip) in &mut model.clips {
            clip.model = Some(AssetRef::new(target));
        }
    }
    // a motion alone has no model to be filed under
    let dir = if seen {
        clip_dir(root, target)
    } else {
        root.join("assets/anims")
    };
    let clips = write_clips(&dir, &model.clips)?;
    Ok((seen, clips))
}

pub fn run(editor: &mut Editor, plan: &Plan) {
    let root = editor.project.root.clone();
    let mut files = 0;
    let mut clips = 0;
    let mut failed: Vec<String> = Vec::new();
    let mut packed: Vec<&str> = Vec::new();
    for item in plan.items.iter().filter(|item| item.enabled) {
        let target = root.join(&item.target);
        let result = match item.step {
            Step::WithModel => continue,
            Step::Copy | Step::CopyModel => editor.project.copy_in(&item.source, &item.target),
            Step::ConvertModel => match convert_model(&root, &item.source, &item.target) {
                Ok((model, count)) => {
                    clips += count;
                    // a motion alone is no file of its own
                    if !model {
                        continue;
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            },
            Step::FlipGreen => target
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(Into::into)
                .and_then(|()| flip_green(&item.source, &target)),
            Step::Pack => {
                // roughness and metalness of a set share the target
                if packed.contains(&item.target.as_str()) {
                    continue;
                }
                packed.push(&item.target);
                let source = |role| {
                    item.set
                        .and_then(|set| plan.texture(set, role))
                        .filter(|other| other.step == Step::Pack)
                        .map(|other| other.source.as_path())
                };
                target
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .map_err(Into::into)
                    .and_then(|()| pack(source(Role::Roughness), source(Role::Metallic), &target))
            }
        };
        match result {
            Ok(()) => files += 1,
            Err(error) => {
                failed.push(format!("{}: {error}", item.source.display()));
                continue;
            }
        }
        if item.step == Step::CopyModel {
            let read = gltf_anim::clips(&root.join(&item.target), &AssetRef::new(&*item.target));
            match read.and_then(|found| write_clips(&clip_dir(&root, &item.target), &found)) {
                Ok(count) => clips += count,
                Err(error) => failed.push(format!("animations of {}: {error}", item.target)),
            }
        }
    }

    let mut materials = 0;
    let mut first = None;
    for (index, set) in plan.sets.iter().enumerate() {
        if !set.create_material {
            continue;
        }
        let Some(def) = set_material(plan, index) else {
            continue;
        };
        // the name was free when the plan was made
        let taken = |name: &str| {
            editor
                .project
                .materials
                .iter()
                .any(|material| material.name == name)
        };
        let mut name = set.material.clone();
        let mut n = 2;
        while taken(&name) {
            name = format!("{}_{n}", set.material);
            n += 1;
        }
        match editor
            .project
            .add_material_named(name, MaterialDef::Standard(def))
        {
            Ok(material) => {
                materials += 1;
                first.get_or_insert(material);
            }
            Err(error) => failed.push(format!("material {}: {error}", set.material)),
        }
    }
    editor.project.scan_assets();
    if let Some(material) = first {
        editor.selected_material = Some(material);
    }

    editor.status = if failed.is_empty() {
        let clips = match clips {
            0 => String::new(),
            count => format!(", {count} animation(s)"),
        };
        format!("imported {files} file(s){clips}, created {materials} material(s)")
    } else {
        format!(
            "could not import {} of {} file(s):\n{}",
            failed.len(),
            failed.len() + files,
            failed.join("\n")
        )
    };
}

/// Shows what an import of the picked paths would do.
fn propose(editor: &mut Editor, picked: Vec<PathBuf>) {
    if picked.is_empty() {
        return;
    }
    let plan = import_plan::plan(&picked, &editor.project);
    if plan.items.is_empty() {
        editor.status = "nothing to import was found".to_owned();
    } else {
        editor.import_plan = Some(plan);
    }
}

fn import_dialog(mut editor: ResMut<Editor>, mut dialog: ResMut<ImportDialog>) {
    if let Some(pick) = editor.import_requested.take()
        && dialog.0.is_none()
    {
        let (sender, receiver) = channel();
        // the dialog blocks, keep it off the main thread
        std::thread::spawn(move || {
            let picked = match pick {
                ImportPick::Files => rfd::FileDialog::new()
                    .set_title("Import files")
                    .pick_files(),
                ImportPick::Folder => rfd::FileDialog::new()
                    .set_title("Import folder")
                    .pick_folders(),
            };
            let _ = sender.send(picked.unwrap_or_default());
        });
        dialog.0 = Some(Mutex::new(receiver));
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
        Ok(picked) => {
            dialog.0 = None;
            propose(&mut editor, picked);
        }
        Err(TryRecvError::Disconnected) => dialog.0 = None,
    }
}

fn dropped_files(mut editor: ResMut<Editor>, mut drops: MessageReader<FileDragAndDrop>) {
    let files: Vec<PathBuf> = drops
        .read()
        .filter_map(|drop| match drop {
            FileDragAndDrop::DroppedFile { path_buf, .. } => Some(path_buf.clone()),
            _ => None,
        })
        .collect();
    propose(&mut editor, files);
}

/// Writes edited materials and makes the asset server load them again.
fn write_materials(mut editor: ResMut<Editor>, server: Res<AssetServer>) {
    for index in 0..editor.project.materials.len() {
        let due = editor.project.materials[index]
            .edited
            .is_some_and(|edited| edited.elapsed() >= WRITE_DELAY);
        if !due {
            continue;
        }
        match editor.project.write_material(index) {
            Ok(path) => server.reload(
                AssetPath::from_path_buf(PathBuf::from(path.as_str())).with_source(PROJECT_SOURCE),
            ),
            Err(error) => editor.status = format!("could not write material: {error}"),
        }
    }
}

fn rebuild_on_reload(
    mut editor: ResMut<Editor>,
    mut events: MessageReader<AssetEvent<MgeMaterial>>,
) {
    let modified = events
        .read()
        .filter(|event| matches!(event, AssetEvent::Modified { .. }))
        .count();
    if modified > 0 && editor.rebuild_after_reload {
        editor.rebuild_after_reload = false;
        editor.sync = editor.sync.max(Sync::Rebuild);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn scratch(name: &str) -> (PathBuf, Editor) {
        let root = std::env::temp_dir().join(format!("mge_import_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("source")).unwrap();
        let editor = Editor::new(Project::open(&root.join("project")).unwrap());
        (root, editor)
    }

    fn picture(path: &Path, color: [u8; 3]) {
        image::RgbImage::from_pixel(2, 2, image::Rgb(color))
            .save(path)
            .unwrap();
    }

    #[test]
    fn a_set_is_copied_converted_and_turned_into_a_material() {
        let (root, mut editor) = scratch("set");
        let source = root.join("source");
        picture(&source.join("iron_Color.png"), [200, 100, 50]);
        picture(&source.join("iron_NormalDX.png"), [128, 40, 255]);
        picture(&source.join("iron_Roughness.png"), [90, 90, 90]);
        picture(&source.join("iron_Metalness.png"), [250, 250, 250]);
        picture(&source.join("iron_Displacement.png"), [10, 10, 10]);

        let plan = import_plan::plan(&[source], &editor.project);
        run(&mut editor, &plan);
        assert!(
            editor
                .status
                .starts_with("imported 3 file(s), created 1 material(s)"),
            "{}",
            editor.status
        );

        let textures = root.join("project/assets/textures/iron");
        let normal = image::open(textures.join("iron_NormalGL.png"))
            .unwrap()
            .into_rgb8();
        assert_eq!(normal.get_pixel(0, 0).0, [128, 215, 255]);
        let packed = image::open(textures.join("iron_MetallicRoughness.png"))
            .unwrap()
            .into_rgb8();
        assert_eq!(packed.get_pixel(0, 0).0, [255, 90, 250]);
        assert!(!textures.join("iron_Displacement.png").exists());

        let material = editor
            .project
            .materials
            .iter()
            .find(|material| material.name == "iron")
            .unwrap();
        let MaterialDef::Standard(def) = &material.def else {
            panic!("standard material expected");
        };
        let path = |texture: &Option<AssetRef>| texture.as_ref().map(|texture| texture.0.clone());
        assert_eq!(
            path(&def.base_color_texture).as_deref(),
            Some("assets/textures/iron/iron_Color.png")
        );
        assert_eq!(
            path(&def.normal_map_texture).as_deref(),
            Some("assets/textures/iron/iron_NormalGL.png")
        );
        assert_eq!(
            path(&def.metallic_roughness_texture).as_deref(),
            Some("assets/textures/iron/iron_MetallicRoughness.png")
        );
        assert_eq!((def.perceptual_roughness, def.metallic), (1.0, 1.0));
        let _ = std::fs::remove_dir_all(root);
    }
}
