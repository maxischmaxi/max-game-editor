//! What differs between a desktop and a browser: where saves are kept, what
//! time it is and whether work can leave the main thread.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::file::{self, BACKUPS, Document, SaveError, SlotInfo};

/// Unix seconds of this moment.
pub fn unix_now() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs())
    }
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0) as u64
    }
}

/// Where the saves of a game are kept. Entries have the names of the files
/// on a desktop: `<slot>.json`, its backups `<slot>.bak1` and `<slot>.bak2`,
/// and copies with a dot in their name.
pub trait Storage: Send + Sync + 'static {
    /// One entry as it was written, `None` when there is none.
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SaveError>;
    /// Writes a slot. After a crash either the old or the new content is
    /// there, and what was there before becomes a backup.
    fn write(&self, slot: &str, content: &[u8]) -> Result<(), SaveError>;
    /// Writes a copy that is not a slot.
    fn keep(&self, name: &str, content: &[u8]) -> Result<(), SaveError>;
    /// The names of all entries.
    fn names(&self) -> Vec<String>;
    /// Removes a slot with its backups.
    fn delete(&self, slot: &str) -> Result<(), SaveError>;
    /// The folder of the saves, or "browser storage".
    fn describe(&self) -> String;
}

/// The entries a slot is read from, the newest first.
fn entries(slot: &str) -> Vec<String> {
    let mut names = vec![format!("{slot}.json")];
    names.extend(BACKUPS.map(|backup| format!("{slot}.{backup}")));
    names
}

/// A save that was read, and where it came from.
#[derive(Debug)]
pub struct Loaded {
    pub document: Document,
    pub from_backup: bool,
    /// The entry the document was read from.
    pub source: String,
}

/// Reads a slot, falling back to its backups when the save is gone or damaged.
pub fn load(
    storage: &dyn Storage,
    slot: &str,
    game: &str,
    supported: u32,
) -> Result<Loaded, SaveError> {
    let mut first = None;
    for (at, name) in entries(slot).into_iter().enumerate() {
        let read = match storage.read(&name) {
            Ok(Some(bytes)) => Document::from_bytes(&bytes, game, supported),
            Ok(None) => Err(SaveError::Missing),
            Err(error) => Err(error),
        };
        match read {
            Ok(document) => {
                return Ok(Loaded {
                    document,
                    from_backup: at > 0,
                    source: name,
                });
            }
            // an older entry would not help with these
            Err(error @ (SaveError::Newer { .. } | SaveError::Foreign)) => return Err(error),
            Err(SaveError::Missing) => {}
            Err(error) => {
                first.get_or_insert(error);
            }
        }
    }
    Err(first.unwrap_or(SaveError::Missing))
}

/// The slots of a storage, the one saved last first.
pub fn slots(storage: &dyn Storage, game: &str) -> Vec<SlotInfo> {
    let mut found = Vec::new();
    for entry in storage.names() {
        let Some(name) = entry.strip_suffix(".json") else {
            continue;
        };
        // copies kept before a migration have a dot in their name
        if file::check_slot(name).is_err() {
            continue;
        }
        let read = (storage.read(&entry))
            .and_then(|bytes| bytes.ok_or(SaveError::Missing))
            .and_then(|bytes| Document::from_bytes(&bytes, game, u32::MAX));
        found.push(match read {
            Ok(document) => SlotInfo {
                name: name.to_owned(),
                saved_at: document.saved_at,
                play_time: document.play_time,
                version: document.version,
                damaged: false,
            },
            Err(SaveError::Foreign) => continue,
            Err(_) => SlotInfo {
                name: name.to_owned(),
                saved_at: 0,
                play_time: 0.0,
                version: 0,
                damaged: true,
            },
        });
    }
    found.sort_by(|a, b| {
        b.saved_at
            .cmp(&a.saved_at)
            .then_with(|| a.name.cmp(&b.name))
    });
    found
}

/// Saves as files in a folder.
#[derive(Debug, Clone)]
pub struct FileStorage {
    pub folder: PathBuf,
}

impl FileStorage {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }
}

impl Storage for FileStorage {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SaveError> {
        match std::fs::read(self.folder.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(SaveError::Io(error)),
        }
    }

    fn write(&self, slot: &str, content: &[u8]) -> Result<(), SaveError> {
        Ok(file::write_atomic(
            &file::slot_file(&self.folder, slot),
            content,
        )?)
    }

    fn keep(&self, name: &str, content: &[u8]) -> Result<(), SaveError> {
        std::fs::create_dir_all(&self.folder)?;
        Ok(std::fs::write(self.folder.join(name), content)?)
    }

    fn names(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        (entries.flatten())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    }

    fn delete(&self, slot: &str) -> Result<(), SaveError> {
        Ok(file::delete(&self.folder, slot)?)
    }

    fn describe(&self) -> String {
        self.folder.display().to_string()
    }
}

/// Moves what a slot holds to its backups and writes the new content, for
/// storages that set one entry at a time.
fn rotate(
    slot: &str,
    content: &[u8],
    get: impl Fn(&str) -> Result<Option<Vec<u8>>, SaveError>,
    mut set: impl FnMut(&str, &[u8]) -> Result<(), SaveError>,
) -> Result<(), SaveError> {
    let [current, first, second] = [
        format!("{slot}.json"),
        format!("{slot}.{}", BACKUPS[0]),
        format!("{slot}.{}", BACKUPS[1]),
    ];
    if let Some(before) = get(&current)? {
        // the backups are written first: a full storage leaves the save as it was
        if let Some(older) = get(&first)? {
            set(&second, &older)?;
        }
        set(&first, &before)?;
    }
    set(&current, content)
}

/// Saves in memory, gone with the process. For tests and games that only try
/// things out.
#[derive(Default)]
pub struct MemoryStorage {
    entries: Mutex<BTreeMap<String, Vec<u8>>>,
    /// Bytes all entries may have together, 0 for no limit.
    pub capacity: usize,
}

impl MemoryStorage {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Mutex::default(),
            capacity,
        }
    }

    fn set(&self, name: &str, content: &[u8]) -> Result<(), SaveError> {
        let mut entries = self.entries.lock().unwrap_or_else(|lock| lock.into_inner());
        let others: usize = (entries.iter())
            .filter(|(other, _)| other.as_str() != name)
            .map(|(_, bytes)| bytes.len())
            .sum();
        if self.capacity > 0 && others + content.len() > self.capacity {
            return Err(SaveError::Full);
        }
        entries.insert(name.to_owned(), content.to_vec());
        Ok(())
    }
}

impl Storage for MemoryStorage {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SaveError> {
        let entries = self.entries.lock().unwrap_or_else(|lock| lock.into_inner());
        Ok(entries.get(name).cloned())
    }

    fn write(&self, slot: &str, content: &[u8]) -> Result<(), SaveError> {
        rotate(
            slot,
            content,
            |name| self.read(name),
            |name, bytes| self.set(name, bytes),
        )
    }

    fn keep(&self, name: &str, content: &[u8]) -> Result<(), SaveError> {
        self.set(name, content)
    }

    fn names(&self) -> Vec<String> {
        let entries = self.entries.lock().unwrap_or_else(|lock| lock.into_inner());
        entries.keys().cloned().collect()
    }

    fn delete(&self, slot: &str) -> Result<(), SaveError> {
        let mut entries = self.entries.lock().unwrap_or_else(|lock| lock.into_inner());
        for name in self::entries(slot) {
            entries.remove(&name);
        }
        Ok(())
    }

    fn describe(&self) -> String {
        "memory".to_owned()
    }
}

/// Saves in the `localStorage` of the page, one key per entry.
#[cfg(target_arch = "wasm32")]
pub struct LocalStorage {
    /// What every key starts with.
    prefix: String,
}

#[cfg(target_arch = "wasm32")]
impl LocalStorage {
    pub fn new(game: &str) -> Self {
        Self {
            prefix: format!("{game}/saves/"),
        }
    }

    fn storage() -> Result<web_sys::Storage, SaveError> {
        (web_sys::window())
            .and_then(|window| window.local_storage().ok().flatten())
            .ok_or_else(|| SaveError::Format("the browser gives this page no storage".to_owned()))
    }

    fn set(&self, name: &str, content: &[u8]) -> Result<(), SaveError> {
        let text = String::from_utf8_lossy(content);
        let key = format!("{}{name}", self.prefix);
        Self::storage()?
            .set_item(&key, &text)
            .map_err(|error| refused(&error))
    }
}

/// Why the browser did not take a value.
#[cfg(target_arch = "wasm32")]
fn refused(error: &wasm_bindgen::JsValue) -> SaveError {
    let name = js_sys::Reflect::get(error, &"name".into())
        .ok()
        .and_then(|name| name.as_string())
        .unwrap_or_default();
    if name == "QuotaExceededError" || name == "NS_ERROR_DOM_QUOTA_REACHED" {
        SaveError::Full
    } else {
        SaveError::Format(format!("the browser refused the save ({name})"))
    }
}

#[cfg(target_arch = "wasm32")]
impl Storage for LocalStorage {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, SaveError> {
        let key = format!("{}{name}", self.prefix);
        let text = Self::storage()?
            .get_item(&key)
            .map_err(|error| refused(&error))?;
        Ok(text.map(String::into_bytes))
    }

    fn write(&self, slot: &str, content: &[u8]) -> Result<(), SaveError> {
        rotate(
            slot,
            content,
            |name| self.read(name),
            |name, bytes| self.set(name, bytes),
        )
    }

    fn keep(&self, name: &str, content: &[u8]) -> Result<(), SaveError> {
        self.set(name, content)
    }

    fn names(&self) -> Vec<String> {
        let Ok(storage) = Self::storage() else {
            return Vec::new();
        };
        let count = storage.length().unwrap_or(0);
        (0..count)
            .filter_map(|at| storage.key(at).ok().flatten())
            .filter_map(|key| key.strip_prefix(&self.prefix).map(str::to_owned))
            .collect()
    }

    fn delete(&self, slot: &str) -> Result<(), SaveError> {
        let storage = Self::storage()?;
        for name in entries(slot) {
            let _ = storage.remove_item(&format!("{}{name}", self.prefix));
        }
        Ok(())
    }

    fn describe(&self) -> String {
        "browser storage".to_owned()
    }
}

/// Where a game keeps its saves when it does not say so: the folder on a
/// desktop, the storage of the page in a browser.
pub fn default_storage(game: &str, folder: PathBuf) -> Arc<dyn Storage> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = folder;
        Arc::new(LocalStorage::new(game))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = game;
        Arc::new(FileStorage::new(folder))
    }
}

/// Work that does not hold up a frame where threads exist. A browser has
/// none, there it is done at once.
pub(crate) struct Job<T> {
    #[cfg(not(target_arch = "wasm32"))]
    thread: std::thread::JoinHandle<T>,
    #[cfg(target_arch = "wasm32")]
    done: T,
}

impl<T: Send + 'static> Job<T> {
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self {
                thread: std::thread::spawn(work),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self { done: work() }
        }
    }

    pub fn is_finished(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.thread.is_finished()
        }
        #[cfg(target_arch = "wasm32")]
        {
            true
        }
    }

    /// Waits for the work. `None` when it panicked.
    pub fn finish(self) -> Option<T> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.thread.join().ok()
        }
        #[cfg(target_arch = "wasm32")]
        {
            Some(self.done)
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod tab {
    use std::sync::atomic::{AtomicU64, Ordering};

    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    /// Unix seconds the tab was hidden at, 0 while it shows.
    static HIDDEN: AtomicU64 = AtomicU64::new(0);
    /// Unix seconds the tab was hidden at before it came back, 0 when read.
    static RETURNED: AtomicU64 = AtomicU64::new(0);

    pub fn watch() {
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            return;
        };
        let page = document.clone();
        let changed = Closure::<dyn FnMut()>::new(move || {
            if page.hidden() {
                HIDDEN.store(super::unix_now(), Ordering::Relaxed);
            } else {
                let hidden = HIDDEN.swap(0, Ordering::Relaxed);
                if hidden != 0 {
                    RETURNED.store(hidden, Ordering::Relaxed);
                }
            }
        });
        let _ = document
            .add_event_listener_with_callback("visibilitychange", changed.as_ref().unchecked_ref());
        // lives as long as the page
        changed.forget();
    }

    pub fn returned() -> Option<u64> {
        Some(RETURNED.swap(0, Ordering::Relaxed)).filter(|hidden| *hidden != 0)
    }
}

/// Starts to notice when the tab of the game is hidden. A hidden tab gets no
/// frames, so nothing runs until it shows again.
pub(crate) fn watch_tab() {
    #[cfg(target_arch = "wasm32")]
    tab::watch();
}

/// The unix seconds the tab was hidden at, once after it shows again.
pub(crate) fn tab_returned() -> Option<u64> {
    #[cfg(target_arch = "wasm32")]
    {
        tab::returned()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    const GAME: &str = "test-game";

    fn document(gold: u32) -> Document {
        let mut sections = Map::new();
        sections.insert("gold".to_owned(), json!(gold));
        Document::new(GAME, 1, 0.0, sections)
    }

    fn gold(storage: &dyn Storage) -> u64 {
        let loaded = load(storage, "main", GAME, 1).unwrap();
        loaded.document.sections["gold"].as_u64().unwrap()
    }

    #[test]
    fn writes_are_read_back() {
        let storage = MemoryStorage::default();
        assert!(matches!(
            load(&storage, "main", GAME, 1),
            Err(SaveError::Missing)
        ));
        storage.write("main", &document(7).to_bytes()).unwrap();
        assert_eq!(gold(&storage), 7);
        assert_eq!(slots(&storage, GAME).len(), 1);
        storage.delete("main").unwrap();
        assert!(storage.names().is_empty());
    }

    #[test]
    fn a_backup_exists_after_the_second_write() {
        let storage = MemoryStorage::default();
        storage.write("main", &document(1).to_bytes()).unwrap();
        assert_eq!(storage.names(), ["main.json"]);
        storage.write("main", &document(2).to_bytes()).unwrap();
        storage.write("main", &document(3).to_bytes()).unwrap();
        assert_eq!(storage.names(), ["main.bak1", "main.bak2", "main.json"]);
        // a damaged save falls back to the one before
        storage.keep("main.json", b"{").unwrap();
        let loaded = load(&storage, "main", GAME, 1).unwrap();
        assert!(loaded.from_backup);
        assert_eq!(loaded.source, "main.bak1");
        assert_eq!(loaded.document.sections["gold"], json!(2));
    }

    #[test]
    fn export_text_round_trips() {
        let written = document(42);
        let text = crate::text::export(&written);
        assert!(!text.contains('\n'));
        let read = crate::text::import(&text, GAME, 1).unwrap();
        assert_eq!(read, written);
    }

    #[test]
    fn a_full_store_is_reported() {
        let bytes = document(1).to_bytes();
        let storage = MemoryStorage::with_capacity(bytes.len() + bytes.len() / 2);
        storage.write("main", &bytes).unwrap();
        // the backup does not fit, the save stays as it was
        let second = storage.write("main", &document(2).to_bytes());
        assert!(matches!(second, Err(SaveError::Full)));
        assert_eq!(gold(&storage), 1);
    }

    #[test]
    fn files_and_memory_agree() {
        let folder = std::env::temp_dir().join(format!("mge_storage_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let storage = FileStorage::new(&folder);
        assert!(storage.read("main.json").unwrap().is_none());
        storage.write("main", &document(1).to_bytes()).unwrap();
        storage.write("main", &document(2).to_bytes()).unwrap();
        storage.keep("main.v1.json", b"old").unwrap();
        let mut names = storage.names();
        names.sort();
        assert_eq!(names, ["main.bak1", "main.json", "main.v1.json"]);
        assert_eq!(gold(&storage), 2);
        assert_eq!(slots(&storage, GAME).len(), 1);
        storage.delete("main").unwrap();
        assert_eq!(storage.names(), ["main.v1.json"]);
        let _ = std::fs::remove_dir_all(folder);
    }
}
