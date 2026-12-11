//! How a client finds the editor that has a project open: one small file per process.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};

use crate::recent::Recent;

/// What a process with a project open says about itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub pid: u32,
    pub project_root: PathBuf,
    /// Where the server answers over http, none without one.
    pub http_url: Option<String>,
    /// Port of the pipe on this machine, zero while the server is off.
    pub pipe_port: u16,
    pub token: String,
    /// Without a window.
    pub headless: bool,
    pub version: String,
}

impl Instance {
    /// This process on `root`, with no server yet.
    pub fn here(root: &Path, headless: bool) -> Self {
        Self {
            pid: std::process::id(),
            project_root: same(root),
            http_url: None,
            pipe_port: 0,
            token: String::new(),
            headless,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    /// Whether clients can reach it.
    pub fn serves(&self) -> bool {
        self.pipe_port != 0
    }
}

/// The folder the editor keeps its own files in.
pub fn config() -> Option<PathBuf> {
    Recent::file()?.parent().map(Path::to_path_buf)
}

fn folder() -> Option<PathBuf> {
    Some(config()?.join("instances"))
}

/// A path the way every process writes it.
fn same(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// Writes a file only its owner reads, whole or not at all.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let scratch = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&scratch)
        .and_then(|mut out| out.write_all(text.as_bytes()));
    let moved = written.and_then(|()| std::fs::rename(&scratch, file));
    if moved.is_err() {
        let _ = std::fs::remove_file(&scratch);
    }
    moved
}

pub fn write(instance: &Instance) -> std::io::Result<()> {
    let folder =
        folder().ok_or_else(|| std::io::Error::other("there is no folder for settings"))?;
    write_in(&folder, instance)
}

fn write_in(folder: &Path, instance: &Instance) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(instance).map_err(std::io::Error::other)?;
    write_private(&folder.join(format!("{}.json", instance.pid)), &text)
}

/// Takes the file of this process away.
pub fn remove_own() {
    if let Some(folder) = folder() {
        let _ = std::fs::remove_file(folder.join(format!("{}.json", std::process::id())));
    }
}

/// Takes the file of a process away that turned out to be gone.
pub fn forget(instance: &Instance) {
    if let Some(folder) = folder() {
        let _ = std::fs::remove_file(folder.join(format!("{}.json", instance.pid)));
    }
}

/// Whether a process with this id runs, as far as that can be told.
pub(crate) fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        return Path::new("/proc").join(pid.to_string()).exists();
    }
    true
}

/// Whether something listens where the instance says it does.
fn listens(instance: &Instance) -> bool {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], instance.pipe_port));
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok()
}

/// The processes that have `root` open, the newest first. Files of processes that are gone
/// are taken away on the way.
pub fn on(root: &Path) -> Vec<Instance> {
    folder()
        .map(|folder| on_in(&folder, root))
        .unwrap_or_default()
}

fn on_in(folder: &Path, root: &Path) -> Vec<Instance> {
    let root = same(root);
    let mut found: Vec<(SystemTime, Instance)> = Vec::new();
    let Ok(files) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    for file in files.flatten() {
        let path = file.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let read = std::fs::read_to_string(&path).ok();
        let instance = read.and_then(|text| serde_json::from_str::<Instance>(&text).ok());
        let kept = instance
            .filter(|instance| alive(instance.pid) && (!instance.serves() || listens(instance)));
        let Some(instance) = kept else {
            // left behind by a process that crashed
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if instance.project_root == root && instance.pid != std::process::id() {
            let written = file
                .metadata()
                .and_then(|about| about.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            found.push((written, instance));
        }
    }
    found.sort_by_key(|found| std::cmp::Reverse(found.0));
    found.into_iter().map(|(_, instance)| instance).collect()
}

/// The token of this machine, as it was last read or made.
static TOKEN: Mutex<Option<String>> = Mutex::new(None);

fn token_file() -> Option<PathBuf> {
    // not in the settings, so resetting those keeps clients connected
    Some(config()?.join("mcp_token"))
}

fn fresh() -> String {
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // no source of chance: still different every time and for every process
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let seed = now.as_nanos() ^ u128::from(std::process::id()) << 64;
        bytes[..16].copy_from_slice(&seed.to_le_bytes());
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The secret clients show, made the first time it is asked for.
pub fn token() -> String {
    let mut known = TOKEN.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(token) = known.as_ref() {
        return token.clone();
    }
    let file = token_file();
    let read = file
        .as_deref()
        .and_then(|file| std::fs::read_to_string(file).ok());
    let token = match read
        .map(|text| text.trim().to_owned())
        .filter(|text| text.len() >= 32)
    {
        Some(token) => token,
        None => {
            let token = fresh();
            if let Some(file) = &file {
                let _ = write_private(file, &token);
            }
            token
        }
    };
    *known = Some(token.clone());
    token
}

/// Makes a new secret. Clients that know the old one are locked out.
pub fn renew_token() -> String {
    let token = fresh();
    if let Some(file) = token_file() {
        let _ = write_private(&file, &token);
    }
    *TOKEN.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(token.clone());
    token
}

/// Compares two secrets in a time that does not tell where they differ.
pub fn same_secret(given: &[u8], wanted: &[u8]) -> bool {
    let mut differs = given.len() ^ wanted.len();
    for (index, byte) in wanted.iter().enumerate() {
        differs |= usize::from(byte ^ given.get(index).unwrap_or(&0));
    }
    differs == 0 && !wanted.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    // only there it is known which processes run
    #[cfg(target_os = "linux")]
    #[test]
    fn files_of_dead_processes_are_taken_away() {
        let folder = std::env::temp_dir().join(format!("mge_instances_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let root = folder.join("project");
        std::fs::create_dir_all(&root).unwrap();

        // a process that is surely there: the parent of the tests
        let parent = std::os::unix::process::parent_id();
        let living = Instance {
            pid: parent,
            ..Instance::here(&root, false)
        };
        write_in(&folder, &living).unwrap();
        // no process has this id
        let dead = Instance {
            pid: u32::MAX - 7,
            ..Instance::here(&root, true)
        };
        write_in(&folder, &dead).unwrap();
        // says it listens, but nothing does
        let closed = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let deaf = Instance {
            pid: std::process::id(),
            pipe_port: closed,
            ..Instance::here(&root, false)
        };
        write_in(&folder, &deaf).unwrap();
        std::fs::write(folder.join("broken.json"), "{").unwrap();

        assert_eq!(on_in(&folder, &root), vec![living.clone()]);
        let left: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .filter(|file| {
                file.path()
                    .extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        assert_eq!(left.len(), 1);
        assert!(on_in(&folder, &folder.join("another")).is_empty());

        use std::os::unix::fs::PermissionsExt;
        let mode = left[0].metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn secrets_are_long_and_compared_whole() {
        let (one, other) = (fresh(), fresh());
        assert_eq!(one.len(), 64);
        assert_ne!(one, other);
        assert!(same_secret(one.as_bytes(), one.as_bytes()));
        assert!(!same_secret(other.as_bytes(), one.as_bytes()));
        assert!(!same_secret(&one.as_bytes()[..10], one.as_bytes()));
        assert!(!same_secret(format!("{one}x").as_bytes(), one.as_bytes()));
        assert!(!same_secret(b"", b""));
    }
}
