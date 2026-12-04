//! Work around project files: import, dropped files and material autosave.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, TryRecvError, channel},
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
            converting,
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
        write_whole(&dir.join(format!("{file}{CLIP_EXTENSION}")), clip.to_ron()?.as_ref())?;
        taken.push(file);
    }
    Ok(clips.len())
}

/// Writes a file so that it is never seen half written, the project is scanned meanwhile.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    std::fs::write(&part, bytes)?;
    if let Err(error) = std::fs::rename(&part, path) {
        let _ = std::fs::remove_file(&part);
        return Err(error.into());
    }
    Ok(())
}

/// A model to convert, where it lies and where it goes in the project.
struct Job {
    root: PathBuf,
    source: PathBuf,
    target: String,
    motion: bvh::Options,
    /// Set when the import it came with was stopped.
    stop: Arc<AtomicBool>,
}

enum Converted {
    Started(String),
    /// Whether a model was written and how many clips, or what went wrong.
    Done(String, std::result::Result<(bool, usize), String>),
    Skipped,
}

/// Models of other formats being converted off the main thread, reading a big
/// file takes seconds.
pub struct Conversion {
    jobs: Sender<Job>,
    results: Mutex<Receiver<Converted>>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    pub done: usize,
    /// File that is being read.
    pub current: String,
    files: usize,
    clips: usize,
    failed: Vec<String>,
}

impl Conversion {
    fn start() -> Self {
        let (jobs, waiting) = channel::<Job>();
        let (sender, results) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        std::thread::spawn(move || {
            // ends when the editor lets go of the conversion
            for job in waiting {
                if job.stop.load(Ordering::Relaxed) {
                    let _ = sender.send(Converted::Skipped);
                    continue;
                }
                let name = job
                    .source
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let _ = sender.send(Converted::Started(name.clone()));
                // a broken file must not take the thread with it
                let result = std::panic::catch_unwind(|| {
                    convert_model(&job.root, &job.source, &job.target, job.motion)
                        .map_err(|error| error.to_string())
                })
                .unwrap_or_else(|_| Err("the file could not be read".to_owned()));
                let _ = sender.send(Converted::Done(name, result));
            }
        });
        Self {
            jobs,
            results: Mutex::new(results),
            cancel,
            total: 0,
            done: 0,
            current: String::new(),
            files: 0,
            clips: 0,
            failed: Vec::new(),
        }
    }

    /// Leaves out the files that were not begun yet.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Queues a model. One that comes after a stop is converted again.
    fn add(&mut self, root: &Path, source: &Path, target: &str, motion: bvh::Options) {
        if self.cancelled() {
            self.cancel = Arc::new(AtomicBool::new(false));
        }
        let job = Job {
            root: root.to_owned(),
            source: source.to_owned(),
            target: target.to_owned(),
            motion,
            stop: self.cancel.clone(),
        };
        if self.jobs.send(job).is_ok() {
            self.total += 1;
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Takes in what the thread finished. Returns whether a file arrived.
    fn collect(&mut self) -> bool {
        let mut arrived = false;
        loop {
            let next = match self.results.lock() {
                Ok(results) => results.try_recv(),
                Err(_) => Err(TryRecvError::Disconnected),
            };
            match next {
                Ok(Converted::Started(name)) => self.current = name,
                Ok(Converted::Done(name, result)) => {
                    self.done += 1;
                    arrived = true;
                    match result {
                        Ok((model, clips)) => {
                            self.files += usize::from(model);
                            self.clips += clips;
                        }
                        Err(error) => self.failed.push(format!("{name}: {error}")),
                    }
                }
                Ok(Converted::Skipped) => self.total = self.total.saturating_sub(1),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // the thread is gone, nothing more will come
                    let lost = self.total.saturating_sub(self.done);
                    if lost > 0 {
                        self.failed.push(format!("{lost} file(s) were not converted"));
                    }
                    self.total = self.done;
                    break;
                }
            }
        }
        arrived
    }

    fn finished(&self) -> bool {
        self.done >= self.total
    }

    fn report(&self) -> String {
        if !self.failed.is_empty() {
            return format!(
                "could not convert {} of {} model(s):\n{}",
                self.failed.len(),
                self.done,
                self.failed.join("\n")
            );
        }
        let stopped = if self.cancelled() { ", stopped" } else { "" };
        format!(
            "converted {} model(s), {} animation(s){stopped}",
            self.files, self.clips
        )
    }
}

/// Follows the conversion and shows what it made as it arrives.
fn converting(mut editor: ResMut<Editor>) {
    if editor.conversion.is_some() {
        follow_conversion(&mut editor);
    }
}

fn follow_conversion(editor: &mut Editor) {
    let Some(conversion) = &mut editor.conversion else {
        return;
    };
    let arrived = conversion.collect();
    let report = conversion.finished().then(|| conversion.report());
    if arrived {
        editor.project.scan_assets();
    }
    if let Some(report) = report {
        editor.conversion = None;
        editor.status = report;
    }
}

/// Blocks until the conversion is through.
#[cfg(test)]
pub fn wait(editor: &mut Editor) {
    while editor.conversion.is_some() {
        follow_conversion(editor);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Reads a model of a foreign format and writes it as glTF, its animations
/// as clips. A file with bones only, like a motion without its character,
/// leaves just the clips. Returns whether a model was written and how many clips.
fn convert_model(
    root: &Path,
    source: &Path,
    target: &str,
    motion: bvh::Options,
) -> Result<(bool, usize)> {
    let bvh = source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("bvh"));
    let mut model = if bvh {
        bvh::read(source, motion)?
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
        write_whole(&file, &glb_write::write(&model))?;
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
    let mut convert: Vec<(&Path, &str, bvh::Options)> = Vec::new();
    for item in plan.items.iter().filter(|item| item.enabled) {
        let target = root.join(&item.target);
        let result = match item.step {
            Step::WithModel => continue,
            Step::Copy | Step::CopyModel => editor.project.copy_in(&item.source, &item.target),
            Step::ConvertModel => {
                // reading takes a while, a thread does it
                let motion = item.motion.map(|(_, options)| options).unwrap_or_default();
                convert.push((&item.source, &item.target, motion));
                continue;
            }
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

    let models = convert.len();
    if models > 0 {
        let conversion = editor.conversion.get_or_insert_with(Conversion::start);
        for (source, target, motion) in convert {
            conversion.add(&root, source, target, motion);
        }
    }
    editor.status = if failed.is_empty() {
        let clips = match clips {
            0 => String::new(),
            count => format!(", {count} animation(s)"),
        };
        let models = match models {
            0 => String::new(),
            count => format!(", converting {count} model(s)"),
        };
        if files + materials == 0 && !models.is_empty() {
            format!("converting {} model(s)", convert_count(editor))
        } else {
            format!("imported {files} file(s){clips}, created {materials} material(s){models}")
        }
    } else {
        format!(
            "could not import {} of {} file(s):\n{}",
            failed.len(),
            failed.len() + files,
            failed.join("\n")
        )
    };
}

fn convert_count(editor: &Editor) -> usize {
    editor
        .conversion
        .as_ref()
        .map_or(0, |conversion| conversion.total - conversion.done)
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

    #[test]
    fn models_of_other_formats_are_converted_off_the_main_thread() {
        let (root, mut editor) = scratch("convert");
        let source = root.join("source");
        let quad = "o quad\nv 0 0 0\nv 1 0 0\nv 1 2 0\nv 0 2 0\nf 1 2 3 4\n";
        std::fs::write(source.join("quad.obj"), quad).unwrap();
        std::fs::write(source.join("broken.fbx"), b"not a model").unwrap();
        // a motion without its character, when the machine has one
        let motion = std::env::var_os("MGE_FBX").map(PathBuf::from);
        if let Some(motion) = &motion {
            std::fs::copy(motion, source.join("motion.fbx")).unwrap();
        }

        let plan = import_plan::plan(&[source], &editor.project);
        run(&mut editor, &plan);
        // the call comes back at once, the thread has the files
        let conversion = editor.conversion.as_ref().expect("a conversion runs");
        assert_eq!(conversion.total, 2 + usize::from(motion.is_some()));
        wait(&mut editor);

        let project = root.join("project");
        assert!(project.join("assets/models/quad.glb").is_file());
        assert!(!project.join("assets/models/broken.glb").exists());
        assert!(editor.status.contains("could not convert 1 of"), "{}", editor.status);
        assert!(editor.status.contains("broken.fbx"), "{}", editor.status);
        // what arrived is in the list of the project without a scan by hand
        let listed = |path: &str| editor.project.assets.iter().any(|asset| asset == path);
        assert!(listed("assets/models/quad.glb"));
        if motion.is_some() {
            assert!(!project.join("assets/models/motion.glb").exists());
            assert!(editor.project.assets.iter().any(|asset| asset.ends_with(".anim.ron")));
        }
        // nothing is left half written
        let parts = walk(&project).into_iter().filter(|file| file.ends_with(".part")).count();
        assert_eq!(parts, 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_conversion_that_is_stopped_leaves_out_what_was_not_begun() {
        let (root, mut editor) = scratch("stop");
        let source = root.join("source");
        for index in 0..4 {
            let quad = "o quad\nv 0 0 0\nv 1 0 0\nv 1 2 0\nf 1 2 3\n";
            std::fs::write(source.join(format!("quad{index}.obj")), quad).unwrap();
        }
        let plan = import_plan::plan(&[source], &editor.project);
        // stopped before the thread gets to the last file at the latest
        run(&mut editor, &plan);
        editor.conversion.as_ref().unwrap().cancel();
        // an import that comes after the stop is not held back by it
        let late = root.join("late");
        std::fs::create_dir_all(&late).unwrap();
        std::fs::copy(root.join("source/quad0.obj"), late.join("late.obj")).unwrap();
        let after = import_plan::plan(&[late], &editor.project);
        run(&mut editor, &after);
        wait(&mut editor);
        assert!(root.join("project/assets/models/late.glb").is_file());
        assert!(!editor.status.contains("could not"), "{}", editor.status);
        run(&mut editor, &plan);
        wait(&mut editor);
        assert!(root.join("project/assets/models/quad3.glb").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    fn walk(dir: &Path) -> Vec<String> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(walk(&path));
            } else {
                files.push(path.to_string_lossy().into_owned());
            }
        }
        files
    }
}
