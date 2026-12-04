//! Recently opened projects and the dialogs that pick a project folder.
//!
//! The project folder is mounted as an asset source before the app starts, so
//! another project is opened by starting the editor again.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

use bevy::prelude::*;

use mge_format::MapKind;

use crate::project::Project;

/// Entries kept in the list.
const MAX_RECENT: usize = 12;

/// Project folders, the most recent first. Stored as one path per line.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Recent {
    pub projects: Vec<PathBuf>,
}

impl Recent {
    /// File of the list in the config folder of the user.
    pub fn file() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(config.join("mge_editor").join("recent"))
    }

    pub fn load() -> Self {
        Self::file()
            .map(|file| Self::read(&file))
            .unwrap_or_default()
    }

    pub fn read(file: &Path) -> Self {
        let text = fs::read_to_string(file).unwrap_or_default();
        Self {
            projects: text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(PathBuf::from)
                .collect(),
        }
    }

    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let text: String = self
            .projects
            .iter()
            .map(|path| format!("{}\n", path.display()))
            .collect();
        fs::write(file, text)
    }

    /// Moves `path` to the front of the list.
    pub fn add(&mut self, path: &Path) {
        self.projects.retain(|other| other != path);
        self.projects.insert(0, path.to_path_buf());
        self.projects.truncate(MAX_RECENT);
    }

    pub fn remove(&mut self, path: &Path) {
        self.projects.retain(|other| other != path);
    }

    /// Writes the list to the config folder, failing silently: the list is a
    /// convenience and must never get in the way of the work.
    pub fn save(&self) {
        if let Some(file) = Self::file() {
            let _ = self.write(&file);
        }
    }
}

/// What the start window shows of a project without opening it.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub name: String,
    pub kind: MapKind,
    pub maps: usize,
    /// Seconds since the unix epoch.
    pub opened: u64,
}

/// Info of the projects, one `opened<tab>kind<tab>maps<tab>name<tab>path` per line.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Infos {
    entries: Vec<(PathBuf, Info)>,
}

impl Infos {
    fn file() -> Option<PathBuf> {
        Some(Recent::file()?.with_file_name("recent_info"))
    }

    pub fn load() -> Self {
        Self::file()
            .map(|file| Self::parse(&fs::read_to_string(file).unwrap_or_default()))
            .unwrap_or_default()
    }

    pub fn parse(text: &str) -> Self {
        let entries = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(5, '\t');
                let opened = parts.next()?.parse().ok()?;
                let kind = match parts.next()? {
                    "2d" => MapKind::D2,
                    "3d" => MapKind::D3,
                    _ => return None,
                };
                let maps = parts.next()?.parse().ok()?;
                let name = parts.next()?.to_owned();
                let path = PathBuf::from(parts.next()?);
                Some((
                    path,
                    Info {
                        name,
                        kind,
                        maps,
                        opened,
                    },
                ))
            })
            .collect();
        Self { entries }
    }

    pub fn text(&self) -> String {
        self.entries
            .iter()
            .map(|(path, info)| {
                let kind = match info.kind {
                    MapKind::D2 => "2d",
                    MapKind::D3 => "3d",
                };
                let name = info.name.replace(['\t', '\n'], " ");
                format!(
                    "{}\t{kind}\t{}\t{name}\t{}\n",
                    info.opened,
                    info.maps,
                    path.display()
                )
            })
            .collect()
    }

    pub fn get(&self, path: &Path) -> Option<&Info> {
        self.entries
            .iter()
            .find(|(other, _)| other == path)
            .map(|(_, info)| info)
    }

    pub fn set(&mut self, path: &Path, info: Info) {
        self.entries.retain(|(other, _)| other != path);
        self.entries.insert(0, (path.to_path_buf(), info));
    }

    /// Drops what is no longer in the list.
    fn keep(&mut self, recent: &Recent) {
        self.entries
            .retain(|(path, _)| recent.projects.contains(path));
    }

    fn save(&self) {
        if let Some(file) = Self::file() {
            let _ = fs::write(file, self.text());
        }
    }
}

/// Seconds since the unix epoch.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// How long ago `then` was, in words.
pub fn ago(then: u64, now: u64) -> String {
    let seconds = now.saturating_sub(then);
    let count = |value: u64, unit: &str| match value {
        1 => format!("1 {unit} ago"),
        value => format!("{value} {unit}s ago"),
    };
    match seconds {
        0..60 => "just now".into(),
        60..3600 => count(seconds / 60, "minute"),
        3600..86_400 => count(seconds / 3600, "hour"),
        86_400..172_800 => "yesterday".into(),
        172_800..2_592_000 => count(seconds / 86_400, "day"),
        2_592_000..31_536_000 => count(seconds / 2_592_000, "month"),
        _ => count(seconds / 31_536_000, "year"),
    }
}

/// Remembers `project` as the one opened last.
pub fn remember(project: &Project) {
    let mut recent = Recent::load();
    recent.add(&project.root);
    recent.save();
    let mut infos = Infos::load();
    let kind = project
        .maps
        .first()
        .map_or(MapKind::D3, |map| map.def.kind);
    infos.set(
        &project.root,
        Info {
            name: project.world.name.clone(),
            kind,
            maps: project.maps.len(),
            opened: now(),
        },
    );
    infos.keep(&recent);
    infos.save();
}

/// Name shown for a project folder.
pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Editor that was started to take over from this one.
static SUCCESSOR: Mutex<Option<Child>> = Mutex::new(None);

/// Starts another editor on `path`. The caller closes its app afterwards and
/// calls [`follow`].
pub fn relaunch(path: &Path) -> std::io::Result<()> {
    let child = Command::new(std::env::current_exe()?).arg(path).spawn()?;
    *SUCCESSOR.lock().unwrap() = Some(child);
    Ok(())
}

/// Takes over an editor the start window loaded, for [`follow`] to wait on.
pub fn adopt(child: Child) {
    *SUCCESSOR.lock().unwrap() = Some(child);
}

/// Stays around for the editor started by [`relaunch`], so the terminal keeps
/// it as its foreground job and ctrl+c reaches it.
pub fn follow() {
    let child = SUCCESSOR.lock().unwrap().take();
    if let Some(mut child) = child {
        let code = child.wait().ok().and_then(|status| status.code());
        std::process::exit(code.unwrap_or(1));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// An existing project.
    Open,
    /// An empty folder that becomes a project.
    New,
    /// Any folder, a project folder is created inside it.
    Folder,
}

/// Checks that `path` fits what the user asked for.
pub fn check(pick: Pick, path: &Path) -> Result<(), String> {
    match pick {
        Pick::Open if Project::is_project(path) => Ok(()),
        Pick::Open => Err(format!("{} is not a project", path.display())),
        Pick::New => {
            let empty = fs::read_dir(path).map_or(true, |mut entries| entries.next().is_none());
            if empty {
                Ok(())
            } else {
                Err(format!("{} is not empty", path.display()))
            }
        }
        Pick::Folder => Ok(()),
    }
}

/// Folder dialog that is currently open.
#[derive(Resource, Default)]
pub struct ProjectDialog(Option<(Pick, Mutex<Receiver<Option<PathBuf>>>)>);

impl ProjectDialog {
    pub fn start(&mut self, pick: Pick) {
        if self.0.is_some() {
            return;
        }
        let (sender, receiver) = channel();
        let title = match pick {
            Pick::Open => "open project folder",
            Pick::New => "choose an empty folder for the new project",
            Pick::Folder => "choose where the project folder is created",
        };
        // the dialog blocks, keep it off the main thread
        std::thread::spawn(move || {
            let folder = rfd::FileDialog::new().set_title(title).pick_folder();
            let _ = sender.send(folder);
        });
        self.0 = Some((pick, Mutex::new(receiver)));
    }

    /// What the open dialog picks.
    pub fn pick(&self) -> Option<Pick> {
        self.0.as_ref().map(|(pick, _)| *pick)
    }

    /// The checked folder once the user picked one.
    pub fn poll(&mut self) -> Option<Result<PathBuf, String>> {
        let (pick, receiver) = self.0.as_ref()?;
        let result = match receiver.lock() {
            Ok(receiver) => receiver.try_recv(),
            Err(_) => Err(TryRecvError::Disconnected),
        };
        let pick = *pick;
        match result {
            Err(TryRecvError::Empty) => None,
            Ok(Some(folder)) => {
                self.0 = None;
                Some(check(pick, &folder).map(|()| folder))
            }
            Ok(None) | Err(TryRecvError::Disconnected) => {
                self.0 = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_survives_a_round_trip_and_stays_unique() {
        let dir = std::env::temp_dir().join(format!("mge_recent_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("recent");

        let mut recent = Recent::read(&file);
        assert!(recent.projects.is_empty());
        recent.add(Path::new("/a"));
        recent.add(Path::new("/b"));
        recent.add(Path::new("/a"));
        assert_eq!(recent.projects, [PathBuf::from("/a"), PathBuf::from("/b")]);
        for index in 0..20 {
            recent.add(&PathBuf::from(format!("/p{index}")));
        }
        assert_eq!(recent.projects.len(), MAX_RECENT);

        recent.write(&file).unwrap();
        assert_eq!(Recent::read(&file), recent);
        recent.remove(Path::new("/p19"));
        assert_eq!(recent.projects[0], PathBuf::from("/p18"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn infos_survive_a_round_trip() {
        let mut infos = Infos::default();
        let info = |name: &str, kind| Info {
            name: name.into(),
            kind,
            maps: 2,
            opened: 1_700_000_000,
        };
        infos.set(Path::new("/a b"), info("first game", MapKind::D3));
        infos.set(Path::new("/c"), info("second", MapKind::D2));
        infos.set(Path::new("/a b"), info("renamed", MapKind::D3));
        assert_eq!(Infos::parse(&infos.text()), infos);
        assert_eq!(infos.get(Path::new("/a b")).unwrap().name, "renamed");
        assert!(Infos::parse("broken\n\n1\t4d\t1\tx\t/x\n").entries.is_empty());
    }

    #[test]
    fn times_read_like_words() {
        assert_eq!(ago(100, 130), "just now");
        assert_eq!(ago(0, 60), "1 minute ago");
        assert_eq!(ago(0, 7200), "2 hours ago");
        assert_eq!(ago(0, 90_000), "yesterday");
        assert_eq!(ago(0, 3 * 86_400), "3 days ago");
        assert_eq!(ago(50, 10), "just now");
    }

    #[test]
    fn picked_folders_are_checked() {
        let dir = std::env::temp_dir().join(format!("mge_pick_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(check(Pick::New, &dir).is_ok());
        assert!(check(Pick::Open, &dir).is_err());

        Project::open(&dir).unwrap().save().unwrap();
        assert!(check(Pick::Open, &dir).is_ok());
        assert!(check(Pick::New, &dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
