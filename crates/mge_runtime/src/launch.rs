//! Where the data of the game is and what the process was asked to show.
//!
//! A game adds [`LaunchPlugin`] before the default plugins. It mounts the folder
//! of the world as the asset source `project`: the folder the environment names
//! while developing, the `data` folder next to the executable in a build.
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! let mut app = App::new();
//! app.add_plugins(LaunchPlugin::default())
//!     .add_plugins((DefaultPlugins, MgePlugin::default()));
//! // later, in a system with `launch: Res<Launch>`:
//! // let world = launch.world_path();
//! // let map = launch.map.as_deref().unwrap_or("map_1");
//! ```
//!
//! While developing: `MGE_MAP=test_map cargo run`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bevy::asset::io::AssetSourceBuilder;
use bevy::prelude::*;
use mge_format::AssetRef;

/// Variable naming the project folder.
pub const ENV_PROJECT: &str = "MGE_PROJECT";
/// Variable naming the world file inside the project folder.
pub const ENV_WORLD: &str = "MGE_WORLD";
/// Variable naming the map to show.
pub const ENV_MAP: &str = "MGE_MAP";
/// Variable naming the file the game writes its schema to before it exits.
pub const ENV_SCHEMA: &str = "MGE_SCHEMA";
/// Variable naming the file the game writes its frame times to, see [`crate::profile`].
pub const ENV_PROFILE: &str = "MGE_PROFILE";

/// Asset source the folder of the world is mounted as.
pub const SOURCE: &str = "project";
/// Folder next to the executable a build keeps its data in.
pub const DATA_DIR: &str = "data";
/// The list of the files of an export, right inside its data folder.
pub const MANIFEST_FILE: &str = "manifest.txt";
/// Exit code of a game that did not find its data and cannot say so in a window.
pub const EXIT_NO_DATA: i32 = 2;

/// What the process was asked to show. All fields are empty in a normal start
/// that did not look for its data.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Launch {
    /// Folder that holds the world document.
    pub project: Option<PathBuf>,
    /// World file name inside the project folder.
    pub world: Option<String>,
    /// Map to show instead of the default map.
    pub map: Option<String>,
    /// The game only writes what it registered to this file, for the editor.
    pub schema: Option<PathBuf>,
    /// The game writes how long its frames take to this file, for the editor.
    pub profile: Option<PathBuf>,
    /// True when the data is an export, with binary documents.
    pub shipped: bool,
}

/// The files an export came with. A page cannot look into a folder, so what
/// would scan one asks this list instead. A game that runs from its project
/// has none.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Manifest {
    /// World file name inside the data folder.
    pub world: String,
    /// Every file of the data folder, relative to it, with `/`.
    pub files: BTreeSet<String>,
}

impl Manifest {
    /// Reads `world <file>` and then one path per line. `None` when the
    /// text does not start with a world.
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        let world = lines.next()?.strip_prefix("world ")?.trim().to_owned();
        if world.is_empty() {
            return None;
        }
        Some(Self {
            world,
            files: lines.map(str::to_owned).collect(),
        })
    }

    /// Whether the export has this file.
    pub fn exists(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    /// The files whose path starts with `prefix`, sorted.
    pub fn list<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> {
        use std::ops::Bound::{Included, Unbounded};
        (self.files.range::<str, _>((Included(prefix), Unbounded)))
            .take_while(move |path| path.starts_with(prefix))
            .map(String::as_str)
    }

    /// The list of the data folder of a build, when it has one.
    fn read(data: &Path) -> Option<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        let text = std::fs::read_to_string(data.join(MANIFEST_FILE)).ok()?;
        #[cfg(target_arch = "wasm32")]
        let text = crate::platform::page_manifest(&data.to_string_lossy())?;
        Self::parse(&text)
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LaunchError {
    #[error("game data not found: {}", looked_in.display())]
    NoData { looked_in: PathBuf },
}

/// Whether a file name is a world document, and whether it is the binary one.
pub fn world_file(name: &str) -> Option<bool> {
    let reference = AssetRef::new(name);
    (reference.document_kind() == Some("world")).then(|| reference.to_binary() == reference)
}

/// The world documents right inside a folder, with whether they are binary.
fn worlds_in(folder: &Path) -> Vec<(String, bool)> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut worlds: Vec<(String, bool)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some((world_file(&name)?, name))
        })
        .map(|(binary, name)| (name, binary))
        .collect();
    worlds.sort();
    worlds
}

impl Launch {
    /// Reads the variables; a missing or empty one leaves its field empty.
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    fn from_vars(var: impl Fn(&str) -> Option<String>) -> Self {
        let get = |name| var(name).filter(|value| !value.trim().is_empty());
        let world = get(ENV_WORLD);
        Self {
            project: get(ENV_PROJECT).map(PathBuf::from),
            shipped: world.as_deref().and_then(world_file) == Some(true),
            world,
            map: get(ENV_MAP),
            schema: get(ENV_SCHEMA).map(PathBuf::from),
            profile: get(ENV_PROFILE).map(PathBuf::from),
        }
    }

    /// The environment first, then `data` next to the executable. A page
    /// only has the `data` folder next to it.
    pub fn detect() -> Result<Self, LaunchError> {
        let folder = exe_folder();
        let var = |name: &str| crate::platform::var(name);
        Ok(Self::detect_in(var, folder.as_deref(), None)?.0)
    }

    /// `fallback` is the project of a game that is being developed, used when
    /// neither the environment nor the executable has data.
    fn detect_in(
        var: impl Fn(&str) -> Option<String>,
        exe_folder: Option<&Path>,
        fallback: Option<&Path>,
    ) -> Result<(Self, Option<Manifest>), LaunchError> {
        let mut launch = Self::from_vars(var);
        if launch.project.is_some() {
            launch.find_world();
            return Ok((launch, None));
        }
        let data = exe_folder.map(|folder| folder.join(DATA_DIR));
        if let Some(data) = &data {
            // a build only shows the world it came with
            if let Some(manifest) = Manifest::read(data) {
                launch.world = Some(manifest.world.clone());
                launch.project = Some(data.clone());
                launch.shipped = true;
                return Ok((launch, Some(manifest)));
            }
            // builds from before the list was written
            let mut binary = worlds_in(data).into_iter().filter(|(_, binary)| *binary);
            if let (Some((world, _)), None) = (binary.next(), binary.next()) {
                launch.world = Some(world);
                launch.project = Some(data.clone());
                launch.shipped = true;
                return Ok((launch, None));
            }
        }
        if let Some(fallback) = fallback.filter(|folder| folder.is_dir()) {
            launch.project = Some(fallback.to_owned());
            launch.find_world();
            return Ok((launch, None));
        }
        // the editor only asks for the schema, that needs no data
        if launch.schema.is_some() {
            return Ok((launch, None));
        }
        Err(LaunchError::NoData {
            looked_in: data.unwrap_or_else(|| PathBuf::from(DATA_DIR)),
        })
    }

    /// Names the world of the project when the folder holds exactly one.
    fn find_world(&mut self) {
        if self.world.is_some() {
            return;
        }
        let Some(folder) = &self.project else {
            return;
        };
        let mut worlds = worlds_in(folder);
        // the text of a world wins over an export next to it
        if worlds.iter().any(|(_, binary)| !binary) {
            worlds.retain(|(_, binary)| !binary);
        }
        if let [(world, binary)] = worlds.as_slice() {
            self.shipped = *binary;
            self.world = Some(world.clone());
        }
    }

    /// `project://<world file>`, when the world is known.
    pub fn world_path(&self) -> Option<String> {
        self.world
            .as_ref()
            .map(|world| format!("{SOURCE}://{world}"))
    }
}

/// The folder the data folder is in: the one of the executable, for a page
/// the one of the page itself.
fn exe_folder() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return Some(PathBuf::new());
    }
    let exe = std::env::current_exe().ok()?;
    exe.parent().map(data_parent)
}

/// The folder that holds `data` for a program in `folder`: in a macOS bundle
/// the program lies in `Contents/MacOS` and the data in `Contents/Resources`.
fn data_parent(folder: &Path) -> PathBuf {
    if folder.ends_with("Contents/MacOS") {
        let resources = folder.with_file_name("Resources");
        if resources.join(DATA_DIR).is_dir() {
            return resources;
        }
    }
    folder.to_path_buf()
}

/// Why the game has no data. There is no [`Launch`] with a project then.
#[derive(Resource, Debug, Clone)]
pub struct LaunchFailed(pub LaunchError);

/// Finds the data of the game, mounts it as the asset source `project` and
/// inserts [`Launch`], for a build with a list of its files also
/// [`Manifest`]. Must be added before the default plugins, and the asset
/// plugin of the game should be [`LaunchPlugin::asset_plugin`].
#[derive(Debug, Clone, Default)]
pub struct LaunchPlugin {
    /// Project folder of a game that is being developed, for a start without
    /// the variables. A build never needs it.
    pub fallback: Option<PathBuf>,
    /// Lays the mods of the player over the data, see [`crate::mods`]. Not
    /// in a page, it cannot look into folders.
    pub mods: bool,
}

impl LaunchPlugin {
    /// The asset plugin a game sets in its default plugins:
    /// `DefaultPlugins.set(LaunchPlugin::asset_plugin())`. The data has no
    /// `.meta` files, and a page would ask the server for each of them.
    pub fn asset_plugin() -> AssetPlugin {
        AssetPlugin {
            meta_check: bevy::asset::AssetMetaCheck::Never,
            ..default()
        }
    }
}

impl Plugin for LaunchPlugin {
    fn build(&self, app: &mut App) {
        let exe_folder = exe_folder();
        let exe_folder = exe_folder.as_deref();
        let var = |name: &str| crate::platform::var(name);
        let mut mods = None;
        let launch = match Launch::detect_in(var, exe_folder, self.fallback.as_deref()) {
            Ok((launch, mut manifest)) => {
                if self.mods && cfg!(not(target_arch = "wasm32")) {
                    let found = crate::mods::Mods::detect(var, launch.project.as_deref());
                    for (folder, error) in &found.broken {
                        warn!("the mod in {} is broken: {error}", folder.display());
                    }
                    for found in &found.active {
                        info!("mod {} {}", found.info.name, found.info.version);
                    }
                    // what scans the list finds the files the mods add
                    if let Some(manifest) = &mut manifest {
                        manifest.files.extend(found.files());
                    }
                    mods = Some(found);
                }
                if let Some(manifest) = manifest {
                    app.insert_resource(manifest);
                }
                launch
            }
            Err(error) => {
                error!("{error}");
                eprintln!("{error}");
                if cfg!(not(feature = "ui")) {
                    crate::platform::exit(EXIT_NO_DATA);
                }
                app.insert_resource(LaunchFailed(error));
                #[cfg(feature = "ui")]
                app.add_systems(Startup, say_no_data);
                Launch::default()
            }
        };
        // a source has to be there before the asset plugin, also an empty one
        let folder = (launch.project.clone())
            .or_else(|| exe_folder.map(Path::to_path_buf))
            .unwrap_or_default();
        match mods {
            #[cfg(not(target_arch = "wasm32"))]
            Some(mods) if !mods.active.is_empty() => {
                let reader = crate::mods::LayeredReader::new(&folder, &mods);
                let reader = std::sync::Arc::new(reader);
                let path = folder.to_string_lossy().into_owned();
                let source = AssetSourceBuilder::new(move || Box::new(Shared(reader.clone())))
                    .with_writer(bevy::asset::io::AssetSource::get_default_writer(path));
                app.register_asset_source(SOURCE, source);
                app.insert_resource(mods);
            }
            mods => {
                let folder = folder.to_string_lossy();
                app.register_asset_source(
                    SOURCE,
                    AssetSourceBuilder::platform_default(&folder, None),
                );
                app.insert_resource(mods.unwrap_or_default());
            }
        }
        app.insert_resource(launch);
    }
}

/// One reader of the mods for every reader the asset server asks for.
#[cfg(not(target_arch = "wasm32"))]
struct Shared(std::sync::Arc<crate::mods::LayeredReader>);

#[cfg(not(target_arch = "wasm32"))]
impl bevy::asset::io::AssetReader for Shared {
    async fn read<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<impl bevy::asset::io::Reader + 'a, bevy::asset::io::AssetReaderError> {
        self.0.read(path).await
    }
    async fn read_meta<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<impl bevy::asset::io::Reader + 'a, bevy::asset::io::AssetReaderError> {
        self.0.read_meta(path).await
    }
    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<bevy::asset::io::PathStream>, bevy::asset::io::AssetReaderError> {
        self.0.read_directory(path).await
    }
    async fn is_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<bool, bevy::asset::io::AssetReaderError> {
        self.0.is_directory(path).await
    }
}

/// A broken install says what is wrong instead of showing an empty window.
#[cfg(feature = "ui")]
fn say_no_data(mut commands: Commands, failed: Res<LaunchFailed>) {
    let camera = Camera {
        // above whatever the game draws
        order: isize::MAX,
        clear_color: ClearColorConfig::Custom(Color::BLACK),
        ..default()
    };
    commands.spawn((Camera2d, camera, IsDefaultUiCamera));
    commands.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        BackgroundColor(Color::BLACK),
        GlobalZIndex(i32::MAX),
        children![(Text::new(failed.0.to_string()), TextColor(Color::WHITE))],
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_reads_the_variables() {
        let launch = Launch::from_vars(|name| match name {
            ENV_PROJECT => Some("/games/demo".to_owned()),
            ENV_WORLD => Some("demo.world.ron".to_owned()),
            ENV_MAP => Some("cave".to_owned()),
            ENV_SCHEMA => Some("/tmp/schema.ron".to_owned()),
            _ => None,
        });
        assert_eq!(launch.project, Some(PathBuf::from("/games/demo")));
        assert_eq!(launch.world.as_deref(), Some("demo.world.ron"));
        assert_eq!(launch.map.as_deref(), Some("cave"));
        assert_eq!(launch.schema, Some(PathBuf::from("/tmp/schema.ron")));
    }

    #[test]
    fn launch_is_empty_without_variables() {
        assert_eq!(Launch::from_vars(|_| None), Launch::default());
        // an empty variable counts as missing
        assert_eq!(
            Launch::from_vars(|_| Some(" ".to_owned())),
            Launch::default()
        );
    }

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mge_launch_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join(DATA_DIR)).unwrap();
        for file in files {
            std::fs::write(folder.join(DATA_DIR).join(file), b"").unwrap();
        }
        folder
    }

    #[test]
    fn the_environment_wins() {
        let exe = folder("env", &["game.world.bin"]);
        let var = |name: &str| (name == ENV_PROJECT).then(|| "/games/demo".to_owned());
        let (launch, manifest) = Launch::detect_in(var, Some(&exe), None).unwrap();
        assert_eq!(manifest, None);
        assert_eq!(launch.project, Some(PathBuf::from("/games/demo")));
        assert!(!launch.shipped);
        assert_eq!(launch.world, None);
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn data_next_to_the_executable_is_found() {
        let exe = folder("data", &["game.world.bin", "icon.png", "notes.world.txt"]);
        let var = |name: &str| (name == ENV_MAP).then(|| "cave".to_owned());
        let (launch, _) = Launch::detect_in(var, Some(&exe), Some(Path::new("/"))).unwrap();
        assert_eq!(launch.project, Some(exe.join(DATA_DIR)));
        assert_eq!(launch.world.as_deref(), Some("game.world.bin"));
        assert_eq!(
            launch.world_path().as_deref(),
            Some("project://game.world.bin")
        );
        assert_eq!(launch.map.as_deref(), Some("cave"));
        assert!(launch.shipped);
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn a_mac_bundle_keeps_its_data_among_the_resources() {
        let root = std::env::temp_dir().join(format!("mge-bundle-{}", std::process::id()));
        let contents = root.join("Game.app/Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        // without data among the resources the folder of the program counts
        assert_eq!(data_parent(&contents.join("MacOS")), contents.join("MacOS"));
        std::fs::create_dir_all(contents.join("Resources").join(DATA_DIR)).unwrap();
        assert_eq!(
            data_parent(&contents.join("MacOS")),
            contents.join("Resources")
        );
        assert_eq!(data_parent(&root), root);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_manifest_names_the_world() {
        // the list decides, also with a second world lying around
        let exe = folder("manifest", &["a.world.bin", "b.world.bin"]);
        let text = "world b.world.bin\nb.world.bin\nmaps/cave.map.bin\n";
        std::fs::write(exe.join(DATA_DIR).join(MANIFEST_FILE), text).unwrap();
        let (launch, manifest) = Launch::detect_in(|_| None, Some(&exe), None).unwrap();
        assert_eq!(launch.world.as_deref(), Some("b.world.bin"));
        assert!(launch.shipped);
        assert!(manifest.unwrap().exists("maps/cave.map.bin"));
        assert_eq!(Manifest::parse("b.world.bin\n"), None);
        assert_eq!(Manifest::parse(""), None);
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn the_manifest_lists_files_under_a_prefix() {
        let text = "world game.world.bin\r\ntext/en.lang\nmaps/b.map.bin\n\ntext/de.lang\ntextures/a.png\n";
        let manifest = Manifest::parse(text).unwrap();
        assert_eq!(manifest.world, "game.world.bin");
        let texts: Vec<&str> = manifest.list("text/").collect();
        assert_eq!(texts, ["text/de.lang", "text/en.lang"]);
        assert_eq!(manifest.list("sounds/").count(), 0);
        assert!(manifest.exists("maps/b.map.bin"));
        assert!(!manifest.exists("maps/"));
    }

    #[test]
    fn two_worlds_are_an_error() {
        let exe = folder("two", &["a.world.bin", "b.world.bin"]);
        let error = Launch::detect_in(|_| None, Some(&exe), None).unwrap_err();
        let looked_in = exe.join(DATA_DIR);
        assert_eq!(error, LaunchError::NoData { looked_in });
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let exe = std::env::temp_dir().join(format!("mge_launch_none_{}", std::process::id()));
        let error = Launch::detect_in(|_| None, Some(&exe), None).unwrap_err();
        assert!(error.to_string().starts_with("game data not found: "));
        // a text world is not a build
        let exe = folder("text", &["game.world.ron"]);
        assert!(Launch::detect_in(|_| None, Some(&exe), None).is_err());
        // the editor asks for the schema without any data
        let var = |name: &str| (name == ENV_SCHEMA).then(|| "/tmp/schema.ron".to_owned());
        assert!(Launch::detect_in(var, Some(&exe), None).is_ok());
        let _ = std::fs::remove_dir_all(&exe);
    }

    #[test]
    fn a_project_being_developed_is_the_last_resort() {
        let exe = folder("dev", &[]);
        let project = exe.join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("game.world.ron"), b"").unwrap();
        std::fs::write(project.join("game.world.bin"), b"").unwrap();
        let (launch, _) = Launch::detect_in(|_| None, Some(&exe), Some(&project)).unwrap();
        assert_eq!(launch.project, Some(project));
        assert_eq!(launch.world.as_deref(), Some("game.world.ron"));
        assert!(!launch.shipped);
        let _ = std::fs::remove_dir_all(&exe);
    }
}
