//! Writes the crate of a game next to a new project, so that the play button
//! of the editor has something to build and start.

use std::{
    fs,
    path::{Path, PathBuf},
};

use mge_format::MapKind;

use crate::game_config::{self, BuildConfig, BuildTarget, GameConfig};

/// The crates of the engine, a game depends on them by path.
const ENGINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// What the crate is written from.
pub struct Plan<'a> {
    /// The folder of the project, the crate lands next to it.
    pub project: &'a Path,
    /// The name the user gave the game, for the title of its window.
    pub title: &'a str,
    /// The map a start without the editor opens.
    pub map: &'a str,
    pub kind: MapKind,
    pub game: Game,
}

/// What the game does out of the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Game {
    /// Shows the map.
    #[default]
    Plain,
    /// Reads the data of `crate::incremental`.
    Incremental,
    /// A server and its clients, see `mge_net`.
    Multiplayer,
}

/// The folder the crate of a project is written to: next to the project, a
/// game that watches its data must not watch its own builds.
pub fn folder(project: &Path) -> PathBuf {
    let name = project.file_name().unwrap_or_default().to_string_lossy();
    project.with_file_name(format!("{name}_game"))
}

/// A package name made from the name of the project folder.
fn package(project: &Path) -> String {
    let name = project.file_name().unwrap_or_default().to_string_lossy();
    let mut package: String = name
        .chars()
        .map(|letter| match letter {
            letter if letter.is_ascii_alphanumeric() => letter.to_ascii_lowercase(),
            '-' => '-',
            _ => '_',
        })
        .collect();
    // a package starts with a letter
    if !package.starts_with(|letter: char| letter.is_ascii_alphabetic()) {
        package.insert_str(0, "game_");
    }
    // cargo keeps these names for the folders of its builds and for itself
    const TAKEN: [&str; 8] = [
        "build",
        "deps",
        "examples",
        "incremental",
        "test",
        "core",
        "std",
        "bevy",
    ];
    if TAKEN.contains(&package.as_str()) {
        package.push_str("_game");
    }
    package
}

/// Why no crate can be written for the project, if anything.
pub fn check(project: &Path) -> Result<(), String> {
    let folder = folder(project);
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()));
    }
    Ok(())
}

/// A path as text inside of quotes, in a manifest and in Rust alike.
fn quoted(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace('"', "\\\"")
}

/// The repository a released editor takes the engine crates from.
const REPOSITORY: &str = "https://github.com/maxischmaxi/max-game-editor";

/// A game depends on the engine crates by path when the editor was built from
/// its sources; an installed editor has no sources, its game takes the crates
/// of the same release from the repository.
fn engine_from_git(text: &str, engine: &Path) -> String {
    if engine.join("mge_runtime/Cargo.toml").is_file() {
        return text.to_owned();
    }
    let git = format!(
        "git = \"{REPOSITORY}\", tag = \"v{}\"",
        env!("CARGO_PKG_VERSION")
    );
    let mut text = text.to_owned();
    for name in ["mge_runtime", "mge_save", "mge_net"] {
        let path = format!("path = \"{}/{name}\"", quoted(engine));
        text = text.replace(&path, &git);
    }
    text
}

/// Writes the crate and tells the project about it. Answers with its folder.
pub fn create(plan: &Plan) -> std::io::Result<PathBuf> {
    let folder = folder(plan.project);
    if folder.exists() {
        return Err(std::io::Error::other(format!(
            "{} already exists",
            folder.display()
        )));
    }
    let made = write_crate(plan, folder.clone());
    // half a crate would be refused as already there next time
    if made.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    made
}

fn write_crate(plan: &Plan, folder: PathBuf) -> std::io::Result<PathBuf> {
    let package = package(plan.project);
    let engine_path = fs::canonicalize(ENGINE).unwrap_or_else(|_| PathBuf::from(ENGINE));
    let engine = quoted(&engine_path);
    let (physics, plugins) = match plan.kind {
        MapKind::D3 => ("avian3d", "DefaultPlugins"),
        MapKind::D2 => (
            "avian2d",
            "DefaultPlugins\n                .set(ImagePlugin::default_nearest())",
        ),
    };
    let camera = match plan.kind {
        MapKind::D3 => CAMERA_3D,
        MapKind::D2 => CAMERA_2D,
    };
    let project = plan.project.file_name().unwrap_or_default();
    let fill = |text: &str| {
        text.replace("{package}", &package)
            .replace("{engine}", &engine)
            .replace("{physics}", physics)
            .replace("{plugins}", plugins)
            .replace("{camera}", camera)
            .replace("{project}", &quoted(Path::new(project)))
            .replace("{title}", &plan.title.replace('\\', "").replace('"', "'"))
            .replace("{map}", &plan.map.replace('\\', "").replace('"', "'"))
    };
    fs::create_dir_all(folder.join("src"))?;
    let (crates, main) = match plan.game {
        Game::Plain => ("", MAIN),
        Game::Incremental => (SAVES, MAIN_INCREMENTAL),
        Game::Multiplayer => (NET, MAIN_MULTIPLAYER),
    };
    let manifest = MANIFEST.replace(CRATES_MARK, crates);
    fs::write(
        folder.join("Cargo.toml"),
        engine_from_git(&fill(&manifest), &engine_path),
    )?;
    fs::write(folder.join(".gitignore"), "/target\n")?;
    fs::write(folder.join("src/main.rs"), fill(main))?;
    let mut build = BuildConfig::of_crate(&folder).unwrap_or_default();
    if plan.game == Game::Multiplayer {
        // every game of the template has dev features
        build.targets.push(BuildTarget::server(&package, true));
    }
    let config = GameConfig {
        program: game_config::detect(&folder).unwrap_or_default(),
        package: build,
        folder: folder.clone(),
        ..GameConfig::default()
    };
    game_config::write_shared(plan.project, &config)?;
    Ok(folder)
}

const MANIFEST: &str = r#"[package]
name = "{package}"
version = "0.1.0"
edition = "2024"

[dependencies]
# sound comes from the runtime, not from bevy
bevy = { version = "0.20", default-features = false, features = ["2d", "3d", "ui"] }
{physics} = "0.8"
mge_runtime = { path = "{engine}/mge_runtime", features = ["audio", "{physics}", "gamepad", "picking", "ui", "window"] }
{crates}
[features]
default = ["dev"]
# reloads maps, prefabs and materials when the editor saves; release builds use --no-default-features
dev = ["bevy/file_watcher"]
# changed systems are patched into the running game, the editor does it with "Hot patching" in the
# game settings: `dx serve --hot-patch --features hotpatch`, from `cargo install dioxus-cli@0.7.10`
hotpatch = ["bevy/hotpatching"]

# what the editor builds to give away
[profile.release]
lto = "thin"
codegen-units = 1
strip = true

# what a page loads: small before fast
[profile.wasm-release]
inherits = "release"
opt-level = "s"
strip = true

# fast iteration: optimize dependencies, keep own code quick to compile
[profile.dev]
opt-level = 1

[profile.dev.package."*"]
opt-level = 3
"#;

/// Where the manifest names the crates only some games need.
const CRATES_MARK: &str = "{crates}\n";
const SAVES: &str = "mge_save = { path = \"{engine}/mge_save\" }\nserde = { version = \"1\", features = [\"derive\"] }\n";
const NET: &str = "mge_net = { path = \"{engine}/mge_net\" }\nserde = { version = \"1\", features = [\"derive\"] }\n";
const MAIN_INCREMENTAL: &str = include_str!("../assets/incremental/main.rs.txt");
const MAIN_MULTIPLAYER: &str = include_str!("../assets/multiplayer/main.rs.txt");

const MAIN: &str = r#"//! {title}, made with the max game editor.
//!
//! The play button of the editor builds and starts the game on the map that
//! is open there. From a terminal `cargo run` starts it on the project next
//! to this crate, `MGE_PROJECT` and `MGE_MAP` name another one.

use std::path::PathBuf;

use {physics}::prelude::*;
use bevy::prelude::*;
use mge_runtime::format::CameraDef;
use mge_runtime::prelude::*;

/// The map a start without the editor opens.
const MAP: &str = "{map}";

fn main() {
    // the project while the game is developed, a build brings its own data
    let project = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../{project}"));
    App::new()
        // finds the project before the asset plugin starts
        .add_plugins(LaunchPlugin {
            fallback: cfg!(feature = "dev").then_some(project),
            ..default()
        })
        .add_plugins((
            {plugins}
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "{title}".into(),
                        ..default()
                    }),
                    ..default()
                })
                .set(LaunchPlugin::asset_plugin()),
            // physics runs in fixed steps, drawn in between it would stutter
            PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
            MgePlugin::default(),
            WindowIconPlugin::default(),
        ))
        .add_systems(Startup, setup.run_if(not(resource_exists::<LaunchFailed>)))
        .add_observer(use_editor_camera)
        .add_observer(need_a_camera)
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>, launch: Res<Launch>) {
    let Some(world) = launch.world_path() else {
        error!("the project folder holds no world, or more than one: set MGE_WORLD");
        return;
    };
    commands.insert_resource(ActiveWorld(server.load(world)));
    commands.spawn_map(launch.map.as_deref().unwrap_or(MAP));
}
{camera}"#;

const CAMERA_3D: &str = r#"
/// Turns the camera placed in the editor into a real one.
fn use_editor_camera(
    added: On<Add<MgeCamera>>,
    cameras: Query<&MgeCamera>,
    mut commands: Commands,
) {
    let Ok(camera) = cameras.get(added.entity) else {
        return;
    };
    let projection = match camera.0 {
        CameraDef::Perspective { fov_y } => Projection::Perspective(PerspectiveProjection {
            fov: fov_y,
            ..default()
        }),
        CameraDef::Orthographic { height } => Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                viewport_height: height,
            },
            ..OrthographicProjection::default_3d()
        }),
    };
    commands
        .entity(added.entity)
        .insert((Camera3d::default(), projection));
}

/// A map without a camera still shows something.
fn need_a_camera(_: On<MapReady>, cameras: Query<(), With<MgeCamera>>, mut commands: Commands) {
    if cameras.is_empty() {
        commands.spawn((
            Camera3d::default(),
            Transform::from_xyz(8.0, 6.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }
}
"#;

const CAMERA_2D: &str = r#"
/// Turns the camera placed in the editor into a real one.
fn use_editor_camera(
    added: On<Add<MgeCamera>>,
    cameras: Query<&MgeCamera>,
    mut commands: Commands,
) {
    let Ok(MgeCamera(CameraDef::Orthographic { height })) = cameras.get(added.entity) else {
        return;
    };
    commands.entity(added.entity).insert((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::FixedVertical {
                viewport_height: *height,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));
}

/// A map without a camera still shows something.
fn need_a_camera(_: On<MapReady>, cameras: Query<(), With<MgeCamera>>, mut commands: Commands) {
    if cameras.is_empty() {
        commands.spawn(Camera2d);
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_editor_takes_the_engine_from_the_repository() {
        let gone = Path::new("/nowhere/crates");
        let text = format!(
            "mge_runtime = {{ path = \"{}/mge_runtime\", features = [] }}",
            quoted(gone)
        );
        let fixed = engine_from_git(&text, gone);
        assert!(fixed.contains(REPOSITORY), "{fixed}");
        assert!(fixed.contains(&format!("tag = \"v{}\"", env!("CARGO_PKG_VERSION"))));
        // from the sources the path stays
        let here = Path::new(ENGINE);
        let text = format!(
            "mge_runtime = {{ path = \"{}/mge_runtime\" }}",
            quoted(here)
        );
        assert_eq!(engine_from_git(&text, here), text);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_crate_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_crate_lands_next_to_the_project() {
        let dir = scratch("next");
        let project = dir.join("my_game");
        fs::create_dir_all(&project).unwrap();
        let plan = Plan {
            project: &project,
            title: "My \"Game\"",
            map: "map_1",
            kind: MapKind::D3,
            game: Game::Plain,
        };
        assert_eq!(check(&project), Ok(()));
        let folder = create(&plan).unwrap();
        assert_eq!(folder, dir.join("my_game_game"));
        assert!(check(&project).is_err());
        assert!(create(&plan).is_err());

        let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
        assert_eq!(
            game_config::package_name(&manifest).as_deref(),
            Some("my_game")
        );
        assert!(manifest.contains("avian3d = \"0.8\""));
        assert!(manifest.contains("/mge_runtime\""));
        let main = fs::read_to_string(folder.join("src/main.rs")).unwrap();
        assert!(main.contains("const MAP: &str = \"map_1\";"));
        assert!(main.contains("\"/../my_game\""));
        assert!(main.contains("title: \"My 'Game'\".into()"));
        // nothing of the templates is left over
        for text in [&manifest, &main] {
            for mark in [
                "{package}",
                "{engine}",
                "{physics}",
                "{plugins}",
                "{camera}",
                "{crates}",
            ] {
                assert!(!text.contains(mark), "{mark}");
            }
        }

        // the project knows its game, by a path that moves with the two folders
        let stored = fs::read_to_string(project.join(game_config::FILE)).unwrap();
        assert!(stored.contains("../my_game_game"), "{stored}");
        let config = game_config::of(&project).unwrap();
        assert_eq!(config.folder, folder);
        assert!(config.program.starts_with("target/debug/my_game"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_2d_game_gets_2d_physics_and_camera() {
        let dir = scratch("flat");
        let project = dir.join("2d jump");
        fs::create_dir_all(&project).unwrap();
        let folder = create(&Plan {
            project: &project,
            title: "Jump",
            map: "main",
            kind: MapKind::D2,
            game: Game::Plain,
        })
        .unwrap();
        let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
        // a package starts with a letter and has no spaces
        assert_eq!(
            game_config::package_name(&manifest).as_deref(),
            Some("game_2d_jump")
        );
        assert!(manifest.contains("avian2d = \"0.8\""));
        assert_eq!(package(Path::new("/x/incremental")), "incremental_game");
        let main = fs::read_to_string(folder.join("src/main.rs")).unwrap();
        assert!(main.contains("use avian2d::prelude::*;") && main.contains("Camera2d"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_game_for_several_players_knows_its_server() {
        let dir = scratch("net");
        let project = dir.join("arena");
        fs::create_dir_all(&project).unwrap();
        let folder = create(&Plan {
            project: &project,
            title: "Arena",
            map: "main",
            kind: MapKind::D3,
            game: Game::Multiplayer,
        })
        .unwrap();
        let manifest = fs::read_to_string(folder.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("/mge_net\""));
        let main = fs::read_to_string(folder.join("src/main.rs")).unwrap();
        assert!(main.contains("const GAME: &str = \"arena\";"));
        for text in [&manifest, &main] {
            for mark in [
                "{package}",
                "{engine}",
                "{physics}",
                "{plugins}",
                "{crates}",
                "{map}",
            ] {
                assert!(!text.contains(mark), "{mark}");
            }
        }
        let config = game_config::of(&project).unwrap();
        let server = (config.package.targets.iter())
            .find(|target| target.kind == game_config::TargetKind::Server)
            .unwrap();
        assert!(server.enabled && !server.for_players());
        assert_eq!(
            server.command,
            "cargo build --release --no-default-features"
        );
        assert_eq!(server.binary, "target/release/arena");
        let _ = fs::remove_dir_all(&dir);
    }
}
