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
    project::{CLIP_EXTENSION, Result, gltf_uris, same_file},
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
            proposing,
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
    write_picture(&picture, target)
}

/// Encodes a picture by the ending of `target` and writes it in one go.
fn write_picture(picture: &image::RgbImage, target: &Path) -> Result<()> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::from_path(target)?)?;
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_whole(target, bytes.get_ref())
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
    write_picture(&packed, target)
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
        write_whole(
            &dir.join(format!("{file}{CLIP_EXTENSION}")),
            clip.to_ron()?.as_ref(),
        )?;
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

/// What the thread does with a file.
enum Work {
    /// Reads a model of another format and writes it as glTF.
    Convert(bvh::Options),
    /// Copies the file, the animations of a model are written as clips.
    Copy {
        clips: bool,
    },
    FlipGreen,
    Pack {
        roughness: Option<PathBuf>,
        metallic: Option<PathBuf>,
    },
}

/// A file to bring in, where it lies and where it goes in the project.
struct Job {
    root: PathBuf,
    source: PathBuf,
    target: String,
    work: Work,
    /// Set when the import it came with was stopped.
    stop: Arc<AtomicBool>,
    /// Keeps the editor awake until the file is dealt with.
    _busy: crate::jobs::Busy,
}

impl Job {
    fn run(&self) -> Result<Written> {
        let target = self.root.join(&self.target);
        let mut written = Written::default();
        match &self.work {
            Work::Convert(motion) => {
                let (model, clips) =
                    convert_model(&self.root, &self.source, &self.target, *motion)?;
                written.models = usize::from(model);
                written.clips = clips;
            }
            Work::Copy { clips } => {
                copy_in(&self.source, &target)?;
                written.files = 1;
                if *clips {
                    let read = gltf_anim::clips(&target, &AssetRef::new(&*self.target));
                    let dir = clip_dir(&self.root, &self.target);
                    match read.and_then(|found| write_clips(&dir, &found)) {
                        Ok(count) => written.clips = count,
                        Err(error) => written.trouble = Some(format!("animations: {error}")),
                    }
                }
            }
            Work::FlipGreen => {
                flip_green(&self.source, &target)?;
                written.files = 1;
            }
            Work::Pack {
                roughness,
                metallic,
            } => {
                pack(roughness.as_deref(), metallic.as_deref(), &target)?;
                written.files = 1;
            }
        }
        Ok(written)
    }
}

/// What a job left in the project.
#[derive(Default)]
struct Written {
    files: usize,
    models: usize,
    clips: usize,
    /// Something that went wrong after the file itself was written.
    trouble: Option<String>,
}

enum Converted {
    Started(String),
    Done(String, std::result::Result<Written, String>),
    Skipped,
}

/// Materials that are made once the textures of their import are there.
struct Waiting {
    /// How many jobs have to be through first.
    after: usize,
    stop: Arc<AtomicBool>,
    materials: Vec<(String, StandardMaterialDef)>,
}

/// Files being brought in off the main thread: copying a big folder, repacking
/// textures and reading models of other formats take seconds.
pub struct Conversion {
    jobs: Sender<Job>,
    results: Mutex<Receiver<Converted>>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    pub done: usize,
    /// File that is being read.
    pub current: String,
    /// Jobs handed to the thread, and how many of them are dealt with.
    queued: usize,
    settled: usize,
    waiting: Vec<Waiting>,
    files: usize,
    models: usize,
    clips: usize,
    materials: usize,
    failed: Vec<String>,
    /// What the project had before, the import becomes a step of undo.
    present: Option<Present>,
}

/// The files and materials of a project before an import.
struct Present {
    files: std::collections::HashSet<String>,
    materials: Vec<AssetRef>,
}

impl Present {
    fn of(project: &crate::project::Project) -> Self {
        Self {
            files: asset_files(&project.root).into_iter().collect(),
            materials: project.materials.iter().map(|m| m.path.clone()).collect(),
        }
    }

    /// What came in since, materials first: they name the pictures.
    fn new_in(&self, project: &crate::project::Project) -> Vec<String> {
        let materials = (project.materials.iter())
            .filter(|m| !self.materials.contains(&m.path))
            .map(|m| m.path.0.clone());
        let files =
            (asset_files(&project.root).into_iter()).filter(|file| !self.files.contains(file));
        materials.chain(files).collect()
    }
}

/// The files below the assets folder of `root`, relative to it.
fn asset_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    crate::project::collect_files(root, &root.join("assets"), &mut files);
    (files.into_iter())
        .map(|file| file.to_string_lossy().replace('\\', "/"))
        .collect()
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
                let run = || job.run().map_err(|error| error.to_string());
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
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
            queued: 0,
            settled: 0,
            waiting: Vec::new(),
            files: 0,
            models: 0,
            clips: 0,
            materials: 0,
            failed: Vec::new(),
            present: None,
        }
    }

    /// Leaves out the files that were not begun yet.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Queues a file. One that comes after a stop is brought in again.
    fn add(&mut self, root: &Path, source: &Path, target: &str, work: Work) {
        if self.cancelled() {
            self.cancel = Arc::new(AtomicBool::new(false));
        }
        let job = Job {
            root: root.to_owned(),
            source: source.to_owned(),
            target: target.to_owned(),
            work,
            stop: self.cancel.clone(),
            _busy: crate::jobs::Busy::new(),
        };
        if self.jobs.send(job).is_ok() {
            self.total += 1;
            self.queued += 1;
        }
    }

    /// Materials to make when everything queued so far is through.
    fn add_materials(&mut self, materials: Vec<(String, StandardMaterialDef)>) {
        if !materials.is_empty() {
            self.waiting.push(Waiting {
                after: self.queued,
                stop: self.cancel.clone(),
                materials,
            });
        }
    }

    /// The materials whose textures arrived, the ones of a stopped import are dropped.
    fn due(&mut self) -> Vec<(String, StandardMaterialDef)> {
        let settled = self.settled;
        let (due, waiting) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|waiting| waiting.after <= settled);
        self.waiting = waiting;
        let due: Vec<Waiting> = due;
        due.into_iter()
            .filter(|waiting| !waiting.stop.load(Ordering::Relaxed))
            .flat_map(|waiting| waiting.materials)
            .collect()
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
                    self.settled += 1;
                    arrived = true;
                    match result {
                        Ok(written) => {
                            self.files += written.files;
                            self.models += written.models;
                            self.clips += written.clips;
                            if let Some(trouble) = written.trouble {
                                self.failed.push(format!("{name}: {trouble}"));
                            }
                        }
                        Err(error) => self.failed.push(format!("{name}: {error}")),
                    }
                }
                Ok(Converted::Skipped) => {
                    self.total = self.total.saturating_sub(1);
                    self.settled += 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // the thread is gone, nothing more will come
                    let lost = self.total.saturating_sub(self.done);
                    if lost > 0 {
                        self.failed
                            .push(format!("{lost} file(s) were not imported"));
                    }
                    self.total = self.done;
                    self.settled = self.queued;
                    break;
                }
            }
        }
        arrived
    }

    fn finished(&self) -> bool {
        self.done >= self.total && self.waiting.is_empty()
    }

    fn report(&self) -> String {
        if !self.failed.is_empty() {
            return format!(
                "could not import {} of {} file(s):\n{}",
                self.failed.len(),
                self.done,
                self.failed.join("\n")
            );
        }
        let counts = [
            (self.files, "imported", "file(s)"),
            (self.models, "converted", "model(s)"),
            (self.clips, "read", "animation(s)"),
            (self.materials, "created", "material(s)"),
        ];
        let parts: Vec<String> = counts
            .iter()
            .filter(|(count, ..)| *count > 0)
            .map(|(count, verb, what)| format!("{verb} {count} {what}"))
            .collect();
        let stopped = if self.cancelled() { ", stopped" } else { "" };
        if parts.is_empty() {
            return format!("nothing was imported{stopped}");
        }
        format!("{}{stopped}", parts.join(", "))
    }
}

/// Copies a file to its place in the project. A text gltf takes the files it
/// points to along, they are there before the model shows up.
fn copy_in(source: &Path, target: &Path) -> Result<()> {
    let dir = target.parent().ok_or("no target folder")?;
    std::fs::create_dir_all(dir)?;
    if source.extension().is_some_and(|ext| ext == "gltf") {
        let from = source.parent().unwrap_or(Path::new("."));
        for uri in gltf_uris(&std::fs::read_to_string(source)?) {
            let relative = Path::new(&uri);
            // only files next to or below the gltf are taken along
            if relative.is_absolute() || uri.contains("..") {
                continue;
            }
            let target = dir.join(relative);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            copy_whole(&from.join(relative), &target)?;
        }
    }
    copy_whole(source, target)
}

/// Copies so that the file is never seen half written.
fn copy_whole(source: &Path, target: &Path) -> Result<()> {
    if same_file(source, target) {
        return Ok(());
    }
    let mut part = target.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let copied = std::fs::copy(source, &part).and_then(|_| std::fs::rename(&part, target));
    if let Err(error) = copied {
        let _ = std::fs::remove_file(&part);
        return Err(error.into());
    }
    Ok(())
}

/// Follows the conversion and shows what it made as it arrives.
fn converting(mut editor: ResMut<Editor>) {
    if editor.conversion.is_some() {
        follow_conversion(&mut editor);
    }
}

pub fn follow_conversion(editor: &mut Editor) {
    let Some(conversion) = &mut editor.conversion else {
        return;
    };
    let arrived = conversion.collect();
    let mut first = None;
    for (wanted, def) in conversion.due() {
        // the name was free when the plan was made
        let taken = |name: &str| editor.project.materials.iter().any(|m| m.name == name);
        let mut name = wanted.clone();
        let mut n = 2;
        while taken(&name) {
            name = format!("{wanted}_{n}");
            n += 1;
        }
        match editor
            .project
            .add_material_named(name, MaterialDef::Standard(def))
        {
            Ok(material) => {
                conversion.materials += 1;
                first.get_or_insert(material);
            }
            Err(error) => conversion
                .failed
                .push(format!("material {wanted}: {error}")),
        }
    }
    if let Some(material) = first {
        editor.selected_material = Some(material);
    }
    let report = conversion.finished().then(|| conversion.report());
    if arrived {
        editor.project.request_scan();
    }
    if let Some(report) = report {
        let present = editor
            .conversion
            .take()
            .and_then(|conversion| conversion.present);
        let came = present.map(|present| present.new_in(&editor.project));
        if let Some(paths) = came.filter(|paths| !paths.is_empty()) {
            editor.record_import(paths);
        }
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

/// Queues what the plan asks for, a thread does the work.
pub fn run(editor: &mut Editor, plan: &Plan) {
    let root = editor.project.root.clone();
    let mut packed: Vec<&str> = Vec::new();
    let mut files: Vec<(&Path, &str, Work)> = Vec::new();
    let mut models: Vec<(&Path, &str, Work)> = Vec::new();
    for item in plan.items.iter().filter(|item| item.enabled) {
        let work = match item.step {
            Step::WithModel => continue,
            Step::Copy => Work::Copy { clips: false },
            Step::CopyModel => Work::Copy { clips: true },
            Step::ConvertModel => {
                let motion = item.motion.map(|(_, options)| options).unwrap_or_default();
                models.push((&item.source, &item.target, Work::Convert(motion)));
                continue;
            }
            Step::FlipGreen => Work::FlipGreen,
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
                        .map(|other| other.source.clone())
                };
                Work::Pack {
                    roughness: source(Role::Roughness),
                    metallic: source(Role::Metallic),
                }
            }
        };
        files.push((&item.source, &item.target, work));
    }
    // a packed texture has two sources, it is not read again
    let reimported = |target: &str| !packed.contains(&target);
    let sets = plan.sets.iter().enumerate();
    let materials: Vec<(String, StandardMaterialDef)> = sets
        .filter(|(_, set)| set.create_material)
        .filter_map(|(index, set)| Some((set.material.clone(), set_material(plan, index)?)))
        .collect();
    if files.is_empty() && models.is_empty() && materials.is_empty() {
        editor.status = "nothing to import was picked".to_owned();
        return;
    }

    let present = editor
        .conversion
        .is_none()
        .then(|| Present::of(&editor.project));
    // a reimport reads the files again from where they came from
    for (source, target, _) in files.iter().chain(&models) {
        if reimported(target) {
            editor.project.note_import(target, source);
        }
    }
    let conversion = editor.conversion.get_or_insert_with(Conversion::start);
    if present.is_some() {
        conversion.present = present;
    }
    let count = files.len() + models.len();
    for (source, target, work) in files {
        conversion.add(&root, source, target, work);
    }
    // the materials only wait for the textures, the models take the longest
    conversion.add_materials(materials);
    for (source, target, work) in models {
        conversion.add(&root, source, target, work);
    }
    editor.status = format!("importing {count} file(s)…");
}

/// Reads `file` again from the file it was imported from, as it came in then.
pub fn reimport(editor: &mut Editor, file: &str) -> std::result::Result<(), String> {
    let source = (editor.project.world.imports.get(&AssetRef::new(file)))
        .and_then(|import| import.source.clone())
        .ok_or_else(|| format!("{file} was not imported from a file the editor knows"))?;
    let source = PathBuf::from(source);
    if !source.is_file() {
        return Err(format!("{} is gone", source.display()));
    }
    let materials = import_plan::material_names(&editor.project);
    let plan = import_plan::plan_with(std::slice::from_ref(&source), materials);
    let item = (plan.items.iter())
        .find(|item| item.enabled && item.step != Step::WithModel)
        .ok_or_else(|| format!("{} cannot be imported any more", source.display()))?;
    let work = match item.step {
        Step::Copy => Work::Copy { clips: false },
        Step::CopyModel => Work::Copy { clips: true },
        Step::ConvertModel => {
            Work::Convert(item.motion.map(|(_, options)| options).unwrap_or_default())
        }
        Step::FlipGreen => Work::FlipGreen,
        Step::Pack | Step::WithModel => {
            return Err(format!(
                "{} cannot be read again on its own",
                source.display()
            ));
        }
    };
    let root = editor.project.root.clone();
    let conversion = editor.conversion.get_or_insert_with(Conversion::start);
    // the file keeps its place, whatever refers to it stays
    conversion.add(&root, &source, file, work);
    editor.status = format!("reimporting {file}…");
    Ok(())
}

/// Shows what an import of the picked paths would do.
fn propose(editor: &mut Editor, picked: Vec<PathBuf>) {
    if picked.is_empty() {
        return;
    }
    // a big folder takes a while to read, the window opens once that is done
    let materials = import_plan::material_names(&editor.project);
    let reading = crate::jobs::Job::start("Reading the files to import", move |_| {
        Ok(import_plan::plan_with(&picked, materials))
    });
    editor.import_reading = Some(reading);
}

/// Opens the import window once the picked files were looked at.
fn proposing(mut editor: ResMut<Editor>) {
    let Some(result) = editor.import_reading.as_ref().and_then(|job| job.poll()) else {
        return;
    };
    editor.import_reading = None;
    match result {
        Ok(plan) if plan.items.is_empty() => {
            editor.status = "nothing to import was found".to_owned();
        }
        Ok(plan) => editor.import_plan = Some(plan),
        Err(error) => editor.status = format!("the files could not be read: {error}"),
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
        // the call comes back at once, the thread has the files
        assert_eq!(editor.status, "importing 3 file(s)…");
        wait(&mut editor);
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
    fn a_file_remembers_its_source_and_is_read_again() {
        let (root, mut editor) = scratch("reimport");
        let source = root.join("source");
        picture(&source.join("hero.png"), [200, 100, 50]);
        let plan = import_plan::plan(
            std::slice::from_ref(&source.join("hero.png")),
            &editor.project,
        );
        run(&mut editor, &plan);
        wait(&mut editor);
        let file = "assets/textures/hero.png";
        let import = &editor.project.world.imports[&AssetRef::new(file)];
        assert!(
            import
                .source
                .as_deref()
                .unwrap()
                .ends_with("source/hero.png")
        );

        // the artist paints it again, the reimport takes the new pixels
        picture(&source.join("hero.png"), [10, 20, 30]);
        reimport(&mut editor, file).unwrap();
        wait(&mut editor);
        let pixel = image::open(root.join("project").join(file))
            .unwrap()
            .to_rgb8();
        assert_eq!(pixel.get_pixel(0, 0).0, [10, 20, 30]);

        // a setting of the file stays through a rename and goes with a delete
        (editor.project).set_filter(file, mge_format::TextureFilter::Nearest);
        let renamed = editor.project.rename_asset(file, "knight").unwrap();
        let world = &editor.project.world;
        assert_eq!(
            world.filter(&AssetRef::new(&renamed)),
            mge_format::TextureFilter::Nearest
        );
        assert!(!world.imports.contains_key(&AssetRef::new(file)));
        std::fs::remove_file(source.join("hero.png")).unwrap();
        assert!(
            reimport(&mut editor, &renamed)
                .unwrap_err()
                .ends_with("is gone")
        );
        let _ = std::fs::remove_dir_all(&root);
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
        assert!(
            editor.status.contains("could not import 1 of"),
            "{}",
            editor.status
        );
        assert!(editor.status.contains("broken.fbx"), "{}", editor.status);
        // what arrived is in the list of the project without a scan by hand
        let listed = |path: &str| editor.project.assets.iter().any(|asset| asset == path);
        assert!(listed("assets/models/quad.glb"));
        if motion.is_some() {
            assert!(!project.join("assets/models/motion.glb").exists());
            assert!(
                editor
                    .project
                    .assets
                    .iter()
                    .any(|asset| asset.ends_with(".anim.ron"))
            );
        }
        // nothing is left half written
        let parts = walk(&project)
            .into_iter()
            .filter(|file| file.ends_with(".part"))
            .count();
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
