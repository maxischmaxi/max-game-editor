//! Copies of the unsaved documents outside the project, so a crash or a kill costs seconds
//! of work and not all of it since the last save. Every editor writes into a folder of its
//! own, one that is left behind by a process that is gone is offered back on the next start.

use std::{
    fs,
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    mcp::discovery,
    project::{FileStamp, Project, stamp_of, write_file},
    save::{self, Kind, Unit},
    state::Editor,
};

/// A copy is made once the documents were left alone this long.
const QUIET: Duration = Duration::from_secs(2);
/// Edits that never pause are still copied this often.
const LONGEST: Duration = Duration::from_secs(10);
const MANIFEST: &str = "manifest.ron";

/// What one copy holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub project: PathBuf,
    pub pid: u32,
    /// Seconds since 1970 when the copy was made.
    pub written: u64,
    /// The folder of the copy, beside the manifest.
    pub folder: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub kind: Kind,
    pub path: String,
    /// The file in the project when the copy was made, seconds and length.
    pub disk: Option<(u64, u64)>,
}

/// Copies a process that is gone left behind.
#[derive(Debug, Clone)]
pub struct Found {
    pub folder: PathBuf,
    pub manifest: Manifest,
    /// Per entry, whether the file in the project changed after the copy was made.
    pub newer: Vec<bool>,
}

fn base() -> Option<PathBuf> {
    Some(discovery::config()?.join("recovery"))
}

/// The folder of all copies of one project.
fn project_folder(base: &Path, root: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut hash);
    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    base.join(format!("{name}-{:016x}", hash.finish()))
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

fn disk(stamp: Option<FileStamp>) -> Option<(u64, u64)> {
    stamp.map(|(time, length)| (seconds(time), length))
}

/// The copies of `root` whose process is gone, the newest first.
pub fn find(root: &Path) -> Vec<Found> {
    base()
        .map(|base| find_in(&base, root, &|pid| discovery::alive(pid)))
        .unwrap_or_default()
}

fn find_in(base: &Path, root: &Path, alive: &dyn Fn(u32) -> bool) -> Vec<Found> {
    let Ok(sessions) = fs::read_dir(project_folder(base, root)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for session in sessions.flatten() {
        let folder = session.path();
        let Some(pid) = folder
            .file_name()
            .and_then(|name| name.to_str()?.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == std::process::id() || alive(pid) {
            continue;
        }
        let manifest = fs::read(folder.join(MANIFEST))
            .ok()
            .and_then(|bytes| ron::de::from_bytes::<Manifest>(&bytes).ok());
        let Some(manifest) = manifest.filter(|manifest| !manifest.entries.is_empty()) else {
            // nothing unsaved was left
            let _ = fs::remove_dir_all(&folder);
            continue;
        };
        let newer = manifest
            .entries
            .iter()
            .map(|entry| disk(stamp_of(&root.join(&entry.path))) != entry.disk)
            .collect();
        found.push(Found {
            folder,
            manifest,
            newer,
        });
    }
    found.sort_by_key(|found| std::cmp::Reverse(found.manifest.written));
    found
}

impl Found {
    fn copy(&self) -> PathBuf {
        self.folder.join(&self.manifest.folder)
    }

    /// Takes the documents back into `project`, they count as unsaved.
    /// Gives back what could not be taken back.
    pub fn restore(&self, project: &mut Project) -> Vec<String> {
        let copy = self.copy();
        let mut failed = Vec::new();
        for entry in &self.manifest.entries {
            if let Err(error) = project.restore(entry.kind, &entry.path, &copy) {
                failed.push(format!("{}: {error}", entry.path));
            }
        }
        failed
    }

    pub fn discard(&self) {
        let _ = fs::remove_dir_all(&self.folder);
        if let Some(project) = self.folder.parent() {
            let _ = fs::remove_dir(project);
        }
    }

    /// One line per document, for a dialog or an agent.
    pub fn lines(&self) -> Vec<String> {
        (self.manifest.entries.iter().zip(&self.newer))
            .map(|(entry, newer)| {
                let note = if *newer {
                    " (the file changed since)"
                } else {
                    ""
                };
                format!("{} {}{note}", entry.kind.label(), entry.path)
            })
            .collect()
    }
}

/// Seconds ago, for people.
pub fn ago(written: u64) -> String {
    let now = seconds(SystemTime::now());
    let ago = now.saturating_sub(written);
    match ago {
        0..60 => format!("{ago} s ago"),
        60..3600 => format!("{} min ago", ago / 60),
        3600..86400 => format!("{} h ago", ago / 3600),
        _ => format!("{} days ago", ago / 86400),
    }
}

/// Writes one copy into `session` and takes the older copies away.
fn write_copy(session: &Path, root: &Path, number: u64, units: Vec<Unit>) -> std::io::Result<()> {
    let folder = format!("copy-{number}");
    let copy = session.join(&folder);
    let _ = fs::remove_dir_all(&copy);
    let mut entries = Vec::new();
    let mut saved = save::Saved::default();
    for unit in units {
        let (kind, path) = unit.about();
        let stamp = disk(stamp_of(&root.join(&path)));
        save::write_unit(&copy, unit, &mut saved).map_err(std::io::Error::other)?;
        entries.push(Entry {
            kind,
            path,
            disk: stamp,
        });
    }
    let manifest = Manifest {
        project: root.to_path_buf(),
        pid: std::process::id(),
        written: seconds(SystemTime::now()),
        folder: folder.clone(),
        entries,
    };
    let text =
        ron::ser::to_string_pretty(&manifest, Default::default()).map_err(std::io::Error::other)?;
    write_file(&session.join(MANIFEST), text.as_bytes())?;
    // the manifest names the new copy, the old ones are not needed any more
    for old in fs::read_dir(session)?.flatten() {
        let name = old.file_name();
        if name.to_string_lossy().starts_with("copy-") && name != folder.as_str() {
            let _ = fs::remove_dir_all(old.path());
        }
    }
    Ok(())
}

/// Keeps the copy of this editor up to date.
#[derive(Resource, Default)]
pub struct Recovery {
    /// The folder of this process, `None` when there is no config folder.
    session: Option<PathBuf>,
    mark: Option<u64>,
    /// The last change that is not in the copy yet.
    changed: Option<Instant>,
    /// The first change that is not in the copy yet.
    pending: Option<Instant>,
    writing: Option<JoinHandle<std::io::Result<()>>>,
    /// The folder holds copies of documents that are unsaved.
    holds: bool,
    copies: u64,
    warned: bool,
}

impl Recovery {
    fn new(root: &Path) -> Self {
        let session =
            base().map(|base| project_folder(&base, root).join(std::process::id().to_string()));
        Self {
            session,
            ..default()
        }
    }

    /// Writes the copy now and waits for it.
    pub fn write_now(&mut self, project: &mut Project) {
        self.wait();
        if let Some(session) = self.session.clone() {
            let units = project.snapshot();
            self.copies += 1;
            self.holds = !units.is_empty();
            let result = write_copy(&session, &project.root, self.copies, units);
            self.report(result);
            self.mark = Some(project.change_mark());
            self.changed = None;
            self.pending = None;
        }
    }

    fn wait(&mut self) {
        if let Some(writing) = self.writing.take() {
            let result = writing
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("the copy for recovery crashed")));
            self.report(result);
        }
    }

    fn report(&mut self, result: std::io::Result<()>) {
        match result {
            Ok(()) => self.warned = false,
            Err(error) if !self.warned => {
                self.warned = true;
                warn!("could not write the copy for recovery: {error}");
            }
            Err(_) => {}
        }
    }

    /// Takes the folder of this process away, when the editor ends or nothing is unsaved.
    pub fn clear(&mut self) {
        self.wait();
        if let Some(session) = &self.session {
            let _ = fs::remove_dir_all(session);
            // the folder of the project goes when no other copy is in it
            if let Some(project) = session.parent() {
                let _ = fs::remove_dir(project);
            }
        }
        self.holds = false;
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, start)
        .add_systems(Update, watch_disk)
        .add_systems(Last, keep);
}

fn start(mut commands: Commands, mut editor: ResMut<Editor>) {
    let root = editor.project.root.clone();
    commands.insert_resource(Recovery::new(&root));
    let found = find(&root);
    if let Some(first) = found.first() {
        info!(
            "{} document(s) of {} were not saved before the editor ended",
            first.manifest.entries.len(),
            root.display()
        );
    }
    editor.recovered = found;
}

/// How often the files of the documents are compared with what the editor holds.
const WATCH: Duration = Duration::from_secs(2);

/// Reads documents again that something else wrote, and asks about those that have
/// unsaved changes as well.
fn watch_disk(
    mut editor: ResMut<Editor>,
    mut focus: MessageReader<bevy::window::WindowFocused>,
    mut last: Local<Option<Instant>>,
) {
    let focused = focus.read().any(|event| event.focused);
    let now = Instant::now();
    if !focused && last.is_some_and(|last| now - last < WATCH) {
        return;
    }
    *last = Some(now);
    let reloaded = editor.project.check_disk();
    if !reloaded.is_empty() {
        editor.sync = crate::state::Sync::Rebuild;
        editor.status = format!("read again what changed outside: {}", reloaded.join(", "));
    }
}

fn keep(mut editor: ResMut<Editor>, recovery: Option<ResMut<Recovery>>) {
    let Some(mut recovery) = recovery else {
        return;
    };
    if recovery.session.is_none() {
        return;
    }
    if recovery
        .writing
        .as_ref()
        .is_some_and(|writing| writing.is_finished())
    {
        recovery.wait();
    }
    if !editor.project.is_dirty() {
        if recovery.holds {
            recovery.clear();
        }
        recovery.mark = None;
        recovery.changed = None;
        recovery.pending = None;
        return;
    }
    let now = Instant::now();
    let mark = editor.project.change_mark();
    if recovery.mark != Some(mark) {
        recovery.mark = Some(mark);
        recovery.changed = Some(now);
        recovery.pending.get_or_insert(now);
    }
    let (Some(changed), Some(pending)) = (recovery.changed, recovery.pending) else {
        return;
    };
    // edits that never pause are copied all the same
    let due = now - changed >= QUIET || now - pending >= LONGEST;
    if !due || recovery.writing.is_some() {
        return;
    }
    let Some(session) = recovery.session.clone() else {
        return;
    };
    let units = editor.project.snapshot();
    let root = editor.project.root.clone();
    recovery.copies += 1;
    recovery.holds = true;
    recovery.changed = None;
    recovery.pending = None;
    let number = recovery.copies;
    let writing = std::thread::Builder::new()
        .name("recovery copy".into())
        .spawn(move || write_copy(&session, &root, number, units));
    match writing {
        Ok(writing) => recovery.writing = Some(writing),
        Err(error) => warn!("could not start the copy for recovery: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("mge_recovery_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn snapshot_keeps_documents_unsaved() {
        let root = folder("snapshot");
        let mut project = Project::open(&root).unwrap();
        project.save().unwrap();
        project.maps[0].def.entities.clear();
        project.maps[0].dirty = true;
        let units = project.snapshot();
        assert_eq!(units.len(), 1);
        assert!(project.is_dirty());
    }

    #[test]
    fn copy_comes_back_after_a_crash() {
        let root = folder("crash");
        let base = folder("crash_base");
        let mut project = Project::open(&root).unwrap();
        project.save().unwrap();
        let root = project.root.clone();
        let before = project.maps[0].def.entities.len();
        assert!(before > 0);
        project.maps[0].def.entities.pop();
        project.maps[0].dirty = true;
        project.maps[0].touch();
        let mark = project.change_mark();
        // a process that is gone, named by a pid no process has
        let session = project_folder(&base, &root).join("4000000000");
        write_copy(&session, &root, 1, project.snapshot()).unwrap();
        write_copy(&session, &root, 2, project.snapshot()).unwrap();
        assert!(!session.join("copy-1").exists());
        assert_eq!(project.change_mark(), mark);

        let mut reopened = Project::open(&root).unwrap();
        assert_eq!(reopened.maps[0].def.entities.len(), before);
        let found = find_in(&base, &root, &|_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].newer, vec![false]);
        assert!(found[0].restore(&mut reopened).is_empty());
        assert_eq!(reopened.maps[0].def.entities.len(), before - 1);
        assert!(reopened.is_dirty());
        // a process that still runs keeps its copy to itself
        assert!(find_in(&base, &root, &|_| true).is_empty());
        found[0].discard();
        assert!(find_in(&base, &root, &|_| false).is_empty());
    }

    #[test]
    fn empty_copies_are_taken_away() {
        let root = folder("empty");
        let base = folder("empty_base");
        let session = project_folder(&base, &root).join("4000000001");
        write_copy(&session, &root, 1, Vec::new()).unwrap();
        assert!(find_in(&base, &root, &|_| false).is_empty());
        assert!(!session.exists());
    }
}
