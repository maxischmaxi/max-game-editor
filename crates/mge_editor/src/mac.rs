//! Builds for macOS: the program becomes an application bundle,
//! `<Name>.app` with the data of the game among its resources.

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
};

use crate::game_config::BuildConfig;

/// Where the program lies inside a bundle.
pub const PROGRAM_FOLDER: &str = "Contents/MacOS";
/// Where the data and the icon lie inside a bundle.
pub const RESOURCES: &str = "Contents/Resources";
/// The icon a bundle points at.
const ICON_FILE: &str = "icon.icns";
/// The oldest macOS the bundle says it runs on, the first one of Apple chips.
const MINIMUM_SYSTEM: &str = "11.0";

/// A bundle that was put together.
pub struct Bundle {
    /// Folder of the program, libraries the program loads go there too.
    pub programs: PathBuf,
    pub warnings: Vec<String>,
}

/// Name of the bundle of a game, what Finder shows.
pub fn app_name(config: &BuildConfig) -> String {
    let name = config.name.trim();
    format!("{}.app", if name.is_empty() { "Game" } else { name })
}

/// The id of the bundle: the configured one, else one made from the name.
pub fn bundle_id(config: &BuildConfig) -> String {
    let id = config.bundle_id.trim();
    if !id.is_empty() {
        return id.to_owned();
    }
    let name: String = (config.name.chars())
        .filter(|letter| letter.is_ascii_alphanumeric() || *letter == '-')
        .collect();
    format!("org.mge.{}", if name.is_empty() { "game" } else { &name })
}

/// Lays out the bundle in `folder` around `program`, the data goes in by
/// `fill` which gets the folder of the resources.
pub fn bundle(
    folder: &Path,
    program: &Path,
    config: &BuildConfig,
    icon: Option<&Path>,
    fill: impl FnOnce(&Path) -> Result<Vec<String>, String>,
) -> Result<Bundle, String> {
    let failed = |error: std::io::Error| error.to_string();
    let Some(executable) = program.file_name() else {
        return Err("the target names no program".to_owned());
    };
    let executable = executable.to_string_lossy().into_owned();
    let app = folder.join(app_name(config));
    let programs = app.join(PROGRAM_FOLDER);
    let resources = app.join(RESOURCES);
    fs::create_dir_all(&programs).map_err(failed)?;
    fs::create_dir_all(&resources).map_err(failed)?;
    let inside = programs.join(&executable);
    fs::copy(program, &inside).map_err(|error| format!("{}: {error}", program.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&inside, fs::Permissions::from_mode(0o755)).map_err(failed)?;
    }
    let mut warnings = fill(&resources)?;
    let with_icon = match icon {
        Some(icon)
            if icon
                .extension()
                .is_some_and(|extension| extension == "icns") =>
        {
            fs::copy(icon, resources.join(ICON_FILE)).map_err(failed)?;
            true
        }
        Some(icon) => match icns_of(icon) {
            Ok(bytes) => {
                fs::write(resources.join(ICON_FILE), bytes).map_err(failed)?;
                true
            }
            Err(error) => {
                warnings.push(format!("the bundle has no icon: {error}"));
                false
            }
        },
        None => false,
    };
    fs::write(
        app.join("Contents/Info.plist"),
        info_plist(config, &executable, with_icon),
    )
    .map_err(failed)?;
    fs::write(app.join("Contents/PkgInfo"), "APPL????").map_err(failed)?;
    warnings.extend(sign(&app));
    Ok(Bundle { programs, warnings })
}

/// What macOS reads about the bundle.
pub fn info_plist(config: &BuildConfig, executable: &str, icon: bool) -> String {
    let name = config.name.trim();
    let name = if name.is_empty() { "Game" } else { name };
    let mut entries = vec![
        ("CFBundleDevelopmentRegion", "en".to_owned()),
        ("CFBundleDisplayName", name.to_owned()),
        ("CFBundleExecutable", executable.to_owned()),
        ("CFBundleIdentifier", bundle_id(config)),
        ("CFBundleInfoDictionaryVersion", "6.0".to_owned()),
        ("CFBundleName", name.to_owned()),
        ("CFBundlePackageType", "APPL".to_owned()),
        ("CFBundleShortVersionString", config.version.clone()),
        ("CFBundleVersion", config.version.clone()),
        (
            "LSApplicationCategoryType",
            "public.app-category.games".to_owned(),
        ),
        ("LSMinimumSystemVersion", MINIMUM_SYSTEM.to_owned()),
    ];
    if icon {
        entries.push(("CFBundleIconFile", ICON_FILE.to_owned()));
    }
    entries.sort();
    let mut text = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in entries {
        text.push_str(&format!(
            "\t<key>{key}</key>\n\t<string>{}</string>\n",
            escape(&value)
        ));
    }
    text.push_str("\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n");
    text
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The sizes of an icon file and the type each one has in it.
const ICON_SIZES: [(&[u8; 4], u32); 5] = [
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
    (b"ic11", 32),
];

/// An `.icns` file of a picture, its sizes as png.
pub fn icns_of(picture: &Path) -> Result<Vec<u8>, String> {
    let image = image::open(picture).map_err(|error| format!("{}: {error}", picture.display()))?;
    let mut body = Vec::new();
    for (kind, size) in ICON_SIZES {
        // a picture is never made larger than it is, that only blurs it
        if size > image.width().max(image.height()) && size != ICON_SIZES[0].1 {
            continue;
        }
        let scaled = image.resize_exact(size, size, image::imageops::FilterType::Lanczos3);
        let mut png = Vec::new();
        scaled
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        body.extend_from_slice(kind);
        body.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
        body.extend_from_slice(&png);
    }
    let mut file = Vec::with_capacity(body.len() + 8);
    file.extend_from_slice(b"icns");
    file.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    file.extend_from_slice(&body);
    Ok(file)
}

/// Signs the bundle without an identity: a Mac with an Apple chip starts no
/// program without a signature. Gives what could not be done.
fn sign(app: &Path) -> Vec<String> {
    let tools: [(&str, &[&str]); 2] = [
        ("codesign", &["--force", "--deep", "--sign", "-"]),
        ("rcodesign", &["sign"]),
    ];
    let Some((tool, arguments)) = tools
        .into_iter()
        .find(|(tool, _)| crate::build::on_path(tool))
    else {
        return vec![
            "the bundle is not signed, install rcodesign or build on a Mac; players have to \
             open it with a right click the first time"
                .to_owned(),
        ];
    };
    let output = Command::new(tool).args(arguments).arg(app).output();
    match output {
        Ok(output) if output.status.success() => Vec::new(),
        Ok(output) => {
            let text = String::from_utf8_lossy(&output.stderr);
            let last = text.lines().rev().find(|line| !line.trim().is_empty());
            vec![format!(
                "{tool} could not sign the bundle: {}",
                last.unwrap_or("no reason given")
            )]
        }
        Err(error) => vec![format!("{tool}: {error}")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mge-mac-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn config() -> BuildConfig {
        BuildConfig {
            name: "Clicker".to_owned(),
            version: "1.2.0".to_owned(),
            ..BuildConfig::default()
        }
    }

    #[test]
    fn the_bundle_holds_program_data_and_plist() {
        let folder = scratch("bundle");
        let program = folder.join("clicker");
        fs::write(&program, b"program").unwrap();
        let picture = folder.join("icon.png");
        image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 40, 40, 255]))
            .save(&picture)
            .unwrap();
        let out = folder.join("out");
        let bundle = bundle(&out, &program, &config(), Some(&picture), |resources| {
            fs::create_dir_all(resources.join("data")).unwrap();
            fs::write(resources.join("data/game.world.bin"), b"world").unwrap();
            Ok(vec!["kept".to_owned()])
        })
        .unwrap();
        let app = out.join("Clicker.app");
        assert_eq!(bundle.programs, app.join(PROGRAM_FOLDER));
        assert!(bundle.programs.join("clicker").is_file());
        assert!(app.join("Contents/Resources/data/game.world.bin").is_file());
        assert!(bundle.warnings.contains(&"kept".to_owned()));
        let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        assert!(plist.contains("<key>CFBundleExecutable</key>\n\t<string>clicker</string>"));
        assert!(plist.contains("<string>org.mge.Clicker</string>"));
        assert!(plist.contains("<string>1.2.0</string>"));
        assert!(plist.contains("<string>icon.icns</string>"));
        let icns = fs::read(app.join("Contents/Resources/icon.icns")).unwrap();
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
            icns.len()
        );
        // a small picture gives the smallest size and the one of 128
        assert_eq!(&icns[8..12], b"ic07");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_plist_escapes_and_the_id_can_be_set() {
        let mut config = config();
        config.name = "Tom & Jerry".to_owned();
        let plist = info_plist(&config, "game", false);
        assert!(plist.contains("<string>Tom &amp; Jerry</string>"));
        assert!(!plist.contains("CFBundleIconFile"));
        assert!(plist.contains("org.mge.TomJerry"));
        config.bundle_id = "com.example.tj".to_owned();
        assert_eq!(bundle_id(&config), "com.example.tj");
    }
}
