//! What a build for Steam needs on top of a plain one: the library of Steam
//! next to the program, a Linux build made in the Steam Runtime, and the
//! scripts that upload a build.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::game_config::{BuildConfig, BuildTarget, SteamConfig};

/// Lets a game start outside Steam. Players must never get it.
pub const APP_ID_FILE: &str = "steam_appid.txt";
/// The script that builds for Linux in the Steam Runtime, in the game crate.
pub const CONTAINER_SCRIPT: &str = "tools/build-linux-steam.sh";
/// Where the container builds to, apart from what the machine itself builds.
const CONTAINER_TARGET: &str = "target/steamrt";
/// Steam Runtime 3, what Steam runs native Linux games in.
const IMAGE: &str = "registry.gitlab.steamos.cloud/steamrt/sniper/sdk";
/// The upload scripts, in the game crate.
pub const UPLOAD_FOLDER: &str = "steam";
pub const UPLOAD_SCRIPT: &str = "steam/upload.sh";
const UPLOAD_OUTPUT: &str = "steam/output";

/// Whether the game crate is made for Steam.
pub fn uses_steam(manifest: &str) -> bool {
    manifest.contains("mge_steam")
}

/// Whether the manifest has a feature of that name.
pub fn has_feature(manifest: &str, feature: &str) -> bool {
    let mut inside = false;
    manifest.lines().map(str::trim).any(|line| {
        if line.starts_with('[') {
            inside = line == "[features]";
            return false;
        }
        inside
            && line
                .split('=')
                .next()
                .is_some_and(|name| name.trim() == feature)
    })
}

/// Whether a build command builds the game with Steam.
pub fn wants_steam(parts: &[String]) -> bool {
    let listed = parts.iter().enumerate().any(|(index, part)| {
        let features = match part.as_str() {
            "--features" | "-F" => parts.get(index + 1).map(String::as_str),
            part => part.strip_prefix("--features="),
        };
        let mut features = features.unwrap_or_default().split([',', ' ']);
        features.any(|feature| feature == "steam")
    });
    listed || parts.iter().any(|part| part == CONTAINER_SCRIPT)
}

fn windows(target: &BuildTarget) -> bool {
    target.binary.ends_with(".exe")
}

/// The file of Steam that has to be next to the program.
pub fn library_name(target: &BuildTarget) -> &'static str {
    if windows(target) {
        "steam_api64.dll"
    } else if target.kind == crate::game_config::TargetKind::Mac {
        "libsteam_api.dylib"
    } else {
        "libsteam_api.so"
    }
}

/// The library the build of `binary` linked, which cargo leaves in the build
/// folder of `steamworks-sys`. The newest one when there are several.
pub fn find_library(binary: &Path, name: &str) -> Option<PathBuf> {
    let folders = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten();
    let build = binary.parent()?.join("build");
    // cargo names the folders `steamworks-sys-<hash>`, newer ones `steamworks-sys/<hash>`
    let old = folders(build.clone()).filter(|entry| {
        let name = entry.file_name();
        name.to_string_lossy().starts_with("steamworks-sys-")
    });
    let new = folders(build.join("steamworks-sys"));
    (old.chain(new))
        .map(|entry| entry.path().join("out").join(name))
        .filter(|file| file.is_file())
        .max_by_key(|file| fs::metadata(file).and_then(|file| file.modified()).ok())
}

/// Whether the file that starts a game outside Steam is in a folder.
pub fn has_app_id_file(folder: &Path) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return folder.file_name().is_some_and(|name| name == APP_ID_FILE) && folder.is_file();
    };
    entries.flatten().any(|entry| match entry.path() {
        path if path.is_dir() => has_app_id_file(&path),
        path => path.file_name().is_some_and(|name| name == APP_ID_FILE),
    })
}

/// Lets the game of `folder` start outside Steam while it is developed.
pub fn write_app_id(folder: &Path, app_id: u32) -> std::io::Result<()> {
    if app_id == 0 || !folder.join("Cargo.toml").is_file() {
        return Ok(());
    }
    fs::write(folder.join(APP_ID_FILE), app_id.to_string())
}

/// The folders outside the game crate its manifest builds from, each as the
/// workspace it belongs to. A container has to see them at the same place.
pub fn outside_sources(crate_folder: &Path, manifest: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for line in manifest.lines() {
        let Some((_, rest)) = line.split_once("path") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let Some(path) = rest
            .trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
        else {
            continue;
        };
        let Ok(folder) = crate_folder.join(path).canonicalize() else {
            continue;
        };
        let home = crate_folder
            .canonicalize()
            .unwrap_or_else(|_| crate_folder.to_owned());
        if folder.starts_with(&home) {
            continue;
        }
        // the outermost manifest above it is the workspace
        let workspace = (folder.ancestors())
            .filter(|folder| folder.join("Cargo.toml").is_file())
            .last()
            .unwrap_or(&folder)
            .to_owned();
        if !found.contains(&workspace) {
            found.push(workspace);
        }
    }
    found
}

/// The script that builds the game for Linux in the Steam Runtime: a program
/// built on a current system needs a newer libc than many players have.
pub fn container_script(sources: &[PathBuf], dev_by_default: bool) -> String {
    let mounts: String = (sources.iter())
        .map(|folder| format!("  -v \"{0}:{0}\" \\\n", folder.display()))
        .collect();
    let plain = if dev_by_default {
        " --no-default-features"
    } else {
        ""
    };
    format!(
        r#"#!/bin/sh
# Builds the game for Linux inside the Steam Runtime, so it starts on systems
# older than this one. Written by the editor, change it as you need.
set -e
cd "$(dirname "$0")/.."
tool=$(command -v podman || command -v docker)
# rust is installed here on the first run
home="$PWD/{CONTAINER_TARGET}/home"
mkdir -p "$home"
user=""
# docker would leave files that belong to root
[ "$(basename "$tool")" = docker ] && user="--user $(id -u):$(id -g)"
exec "$tool" run --rm $user \
  -v "$PWD:$PWD" \
{mounts}  -e HOME="$home" -e CARGO_HOME="$home/.cargo" -e RUSTUP_HOME="$home/.rustup" \
  -e CARGO_TARGET_DIR="$PWD/{CONTAINER_TARGET}" \
  -w "$PWD" {IMAGE} \
  sh -c '[ -x "$CARGO_HOME/bin/cargo" ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal; \
    . "$CARGO_HOME/env"; cargo build --release{plain} --features steam'
"#
    )
}

fn executable(file: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
    }
    let _ = file;
    Ok(())
}

/// Writes the container script once and gives the target that runs it.
pub fn container_target(crate_folder: &Path, package: &str) -> std::io::Result<BuildTarget> {
    let manifest = fs::read_to_string(crate_folder.join("Cargo.toml"))?;
    let file = crate_folder.join(CONTAINER_SCRIPT);
    if !file.exists() {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let sources = outside_sources(crate_folder, &manifest);
        let dev = crate::game_config::dev_by_default(&manifest);
        fs::write(&file, container_script(&sources, dev))?;
        executable(&file)?;
    }
    Ok(BuildTarget {
        name: "linux".to_owned(),
        enabled: true,
        command: format!("sh {CONTAINER_SCRIPT}"),
        binary: format!("{CONTAINER_TARGET}/release/{package}"),
        kind: crate::game_config::TargetKind::Native,
    })
}

/// Turns the build commands of the defaults into ones for Steam.
pub fn steam_targets(config: &mut BuildConfig, crate_folder: &Path) -> std::io::Result<()> {
    let package = config.name.clone();
    for target in &mut config.targets {
        let parts = crate::game_config::split(&target.command);
        if wants_steam(&parts) || !target.for_players() {
            continue;
        }
        let cargo = parts.first().is_some_and(|tool| tool == "cargo");
        if windows(target) && cargo {
            target.command.push_str(" --features steam");
        } else if cargo && !parts.iter().any(|part| part == "--target") {
            let enabled = target.enabled;
            let name = std::mem::take(&mut target.name);
            *target = BuildTarget {
                name,
                enabled,
                ..container_target(crate_folder, &package)?
            };
        }
    }
    Ok(())
}

/// What `steamcmd` uploads: the builds of the enabled targets that have a depot.
pub fn vdf(config: &BuildConfig, steam: &SteamConfig) -> String {
    let depots: String = (config.targets.iter())
        .filter(|target| target.enabled && target.for_players())
        .filter_map(|target| {
            let depot = if windows(target) {
                steam.depot_windows
            } else {
                steam.depot_linux
            };
            (depot != 0).then(|| {
                format!(
                    "    \"{depot}\" {{ \"FileMapping\" {{ \"LocalPath\" \"{}-{}/*\" \"DepotPath\" \".\" \"recursive\" \"1\" }} }}\n",
                    config.name, target.name
                )
            })
        })
        .collect();
    format!(
        "\"AppBuild\"\n{{\n  \"AppID\" \"{}\"\n  \"Desc\" \"{} {}\"\n  \"ContentRoot\" \"../{}/\"\n  \
         \"BuildOutput\" \"output/\"\n  \"SetLive\" \"{}\"\n  \"Depots\"\n  {{\n{depots}  }}\n}}\n",
        steam.app_id,
        config.name,
        config.version,
        config.output.trim().trim_matches('/'),
        steam.branch.trim(),
    )
}

/// Asks for the password itself, so it has to run in a terminal.
pub fn upload_script(user: &str) -> String {
    format!(
        "#!/bin/sh\n# Uploads the last build to Steam. Run it in a terminal, steamcmd asks for the\n\
         # password and the code of Steam Guard.\nset -e\ncd \"$(dirname \"$0\")\"\n\
         steamcmd +login \"{}\" +run_app_build \"$(pwd)/app_build.vdf\" +quit\n",
        user.trim()
    )
}

/// What keeps the upload scripts from being written.
pub fn upload_problem(config: &BuildConfig, steam: &SteamConfig) -> Option<&'static str> {
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|letter| letter.is_ascii_alphanumeric() || "_-.".contains(letter))
    };
    if steam.app_id == 0 {
        Some("set the Steam app id first")
    } else if steam.depot_linux == 0 && steam.depot_windows == 0 {
        Some("set a depot first")
    } else if !plain(steam.branch.trim()) {
        Some("name the branch the build goes to")
    } else if matches!(steam.branch.trim(), "public" | "default") {
        Some("builds never go to the public branch from here, set them live on the Steamworks site")
    } else if !plain(steam.user.trim()) {
        Some("name the Steam account that uploads")
    } else if !plain(&config.name) || !plain(&config.version) {
        Some("the name and the version of the build have to be plain")
    } else {
        None
    }
}

/// Writes `app_build.vdf` and `upload.sh` into the game crate and gives the script.
pub fn write_upload(
    crate_folder: &Path,
    config: &BuildConfig,
    steam: &SteamConfig,
) -> Result<PathBuf, String> {
    if let Some(problem) = upload_problem(config, steam) {
        return Err(problem.to_owned());
    }
    let failed = |error: std::io::Error| error.to_string();
    let folder = crate_folder.join(UPLOAD_FOLDER);
    fs::create_dir_all(&folder).map_err(failed)?;
    fs::write(folder.join("app_build.vdf"), vdf(config, steam)).map_err(failed)?;
    let script = crate_folder.join(UPLOAD_SCRIPT);
    fs::write(&script, upload_script(&steam.user)).map_err(failed)?;
    executable(&script).map_err(failed)?;
    crate::build::ignore_output(crate_folder, UPLOAD_OUTPUT).map_err(failed)?;
    Ok(script)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mge_steam_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn steam() -> SteamConfig {
        SteamConfig {
            app_id: 480,
            depot_linux: 481,
            depot_windows: 482,
            user: "builder".to_owned(),
            ..SteamConfig::default()
        }
    }

    #[test]
    fn the_vdf_lists_enabled_targets_only() {
        let mut config = BuildConfig::defaults("clicker", false);
        config.targets[1].enabled = false;
        let text = vdf(&config, &steam());
        assert!(text.contains("\"AppID\" \"480\""));
        assert!(text.contains("\"Desc\" \"clicker 0.1.0\""));
        assert!(text.contains("\"ContentRoot\" \"../dist/\""));
        assert!(text.contains("\"SetLive\" \"beta\""));
        assert!(text.contains("\"481\" { \"FileMapping\" { \"LocalPath\" \"clicker-linux/*\""));
        assert!(!text.contains("482"));
        assert_eq!(text.matches('{').count(), text.matches('}').count());

        // a target without a depot is left out
        config.targets[1].enabled = true;
        let text = vdf(
            &config,
            &SteamConfig {
                depot_linux: 0,
                ..steam()
            },
        );
        assert!(text.contains("clicker-windows/*") && !text.contains("clicker-linux/*"));
    }

    #[test]
    fn the_upload_never_goes_public() {
        let config = BuildConfig::defaults("clicker", false);
        assert_eq!(upload_problem(&config, &steam()), None);
        let public = SteamConfig {
            branch: "public".to_owned(),
            ..steam()
        };
        assert!(upload_problem(&config, &public).is_some());
        let nobody = SteamConfig {
            user: String::new(),
            ..steam()
        };
        assert!(upload_problem(&config, &nobody).is_some());
        let quoted = SteamConfig {
            user: "a\" +quit".to_owned(),
            ..steam()
        };
        assert!(upload_problem(&config, &quoted).is_some());

        let dir = scratch("upload");
        let script = write_upload(&dir, &config, &steam()).unwrap();
        let text = fs::read_to_string(script).unwrap();
        assert!(text.contains("+login \"builder\" +run_app_build"));
        assert!(dir.join("steam/app_build.vdf").is_file());
        assert_eq!(
            fs::read_to_string(dir.join(".gitignore")).unwrap(),
            "/steam/output\n"
        );
    }

    #[test]
    fn the_app_id_file_never_enters_a_build() {
        let dir = scratch("app_id");
        fs::create_dir_all(dir.join("build/assets/deep")).unwrap();
        fs::write(dir.join("build/assets/hud.ron"), "").unwrap();
        assert!(!has_app_id_file(&dir.join("build")));
        fs::write(dir.join("build/assets/deep").join(APP_ID_FILE), "480").unwrap();
        assert!(has_app_id_file(&dir.join("build")));
        assert!(has_app_id_file(
            &dir.join("build/assets/deep").join(APP_ID_FILE)
        ));

        // only a crate gets one, and only with an id
        write_app_id(&dir, 480).unwrap();
        assert!(!dir.join(APP_ID_FILE).exists());
        fs::write(dir.join("Cargo.toml"), "").unwrap();
        write_app_id(&dir, 0).unwrap();
        assert!(!dir.join(APP_ID_FILE).exists());
        write_app_id(&dir, 480).unwrap();
        assert_eq!(fs::read_to_string(dir.join(APP_ID_FILE)).unwrap(), "480");
    }

    #[test]
    fn the_steam_library_is_found_in_the_target_folder() {
        let dir = scratch("library");
        let release = dir.join("target/release");
        let binary = release.join("clicker");
        assert_eq!(find_library(&binary, "libsteam_api.so"), None);
        for build in ["steamworks-sys-1a/out", "steamworks-sys-2b", "other-3c/out"] {
            fs::create_dir_all(release.join("build").join(build)).unwrap();
        }
        fs::write(release.join("build/other-3c/out/libsteam_api.so"), "").unwrap();
        assert_eq!(find_library(&binary, "libsteam_api.so"), None);
        let library = release.join("build/steamworks-sys-1a/out/libsteam_api.so");
        fs::write(&library, "").unwrap();
        assert_eq!(find_library(&binary, "libsteam_api.so"), Some(library));

        // the layout of newer cargo versions
        let binary = dir.join("target/steamrt/release/clicker");
        let out = dir.join("target/steamrt/release/build/steamworks-sys/0f77/out");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("libsteam_api.so"), "").unwrap();
        assert_eq!(
            find_library(&binary, "libsteam_api.so"),
            Some(out.join("libsteam_api.so"))
        );

        let target = |binary: &str| BuildTarget {
            binary: binary.to_owned(),
            ..BuildTarget::default()
        };
        assert_eq!(
            library_name(&target("target/release/clicker")),
            "libsteam_api.so"
        );
        assert_eq!(
            library_name(&target("target/x/release/clicker.exe")),
            "steam_api64.dll"
        );
    }

    #[test]
    fn steam_builds_are_told_by_their_command() {
        let parts = |command: &str| crate::game_config::split(command);
        assert!(wants_steam(&parts(
            "cargo build --release --features steam"
        )));
        assert!(wants_steam(&parts("cargo build --features=audio,steam")));
        assert!(wants_steam(&parts("sh tools/build-linux-steam.sh")));
        assert!(!wants_steam(&parts("cargo build --release")));
        assert!(!wants_steam(&parts("cargo build --features steamed")));

        assert!(uses_steam("mge_steam = { path = \"x\", optional = true }"));
        assert!(has_feature(
            "[features]\ndev = []\nsteam = [\"dep:mge_steam\"]\n[dependencies]\n",
            "steam"
        ));
        assert!(!has_feature(
            "[features]\ndev = []\n[dependencies]\nsteam = \"1\"\n",
            "steam"
        ));
    }

    #[test]
    fn the_container_sees_what_the_game_builds_from() {
        let dir = scratch("container");
        let (game, engine) = (dir.join("game"), dir.join("engine/crates/runtime"));
        fs::create_dir_all(game.join("local")).unwrap();
        fs::create_dir_all(&engine).unwrap();
        fs::write(dir.join("engine/Cargo.toml"), "[workspace]").unwrap();
        fs::write(engine.join("Cargo.toml"), "").unwrap();
        let manifest = "[dependencies]\nruntime = { path = \"../engine/crates/runtime\" }\n\
                        local = { path = \"local\" }\ngone = { path = \"../gone\" }\n\
                        [features]\ndefault = [\"dev\"]\ndev = []\nsteam = []\n";
        fs::write(game.join("Cargo.toml"), manifest).unwrap();
        let sources = outside_sources(&game, manifest);
        assert_eq!(sources, [dir.join("engine").canonicalize().unwrap()]);

        let mut config = BuildConfig::defaults("clicker", true);
        steam_targets(&mut config, &game).unwrap();
        assert_eq!(config.targets[0].command, "sh tools/build-linux-steam.sh");
        assert_eq!(config.targets[0].binary, "target/steamrt/release/clicker");
        assert!(config.targets[1].command.ends_with("--features steam"));
        let script = fs::read_to_string(game.join(CONTAINER_SCRIPT)).unwrap();
        let engine = dir.join("engine").canonicalize().unwrap();
        assert!(script.contains(&format!("-v \"{0}:{0}\"", engine.display())));
        assert!(script.contains("cargo build --release --no-default-features --features steam"));
        // a script that was changed by hand stays
        fs::write(game.join(CONTAINER_SCRIPT), "mine").unwrap();
        steam_targets(&mut BuildConfig::defaults("clicker", true), &game).unwrap();
        assert_eq!(
            fs::read_to_string(game.join(CONTAINER_SCRIPT)).unwrap(),
            "mine"
        );
    }
}
