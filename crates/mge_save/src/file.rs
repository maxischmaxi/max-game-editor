//! The save file: what it holds, how it is written and how it is read back.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MAGIC: &str = "mge-save";

/// Backups kept next to a save, newest first.
pub const BACKUPS: [&str; 2] = ["bak1", "bak2"];

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("no save")]
    Missing,
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the save is damaged")]
    Damaged,
    #[error("the save is of version {found}, this game reads up to {supported}")]
    Newer { found: u32, supported: u32 },
    #[error("the save belongs to another game")]
    Foreign,
    #[error("{0}")]
    Format(String),
    #[error("the storage for saves is full")]
    Full,
}

/// A save as it stands in its file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub magic: String,
    pub game: String,
    pub version: u32,
    /// Unix seconds.
    pub saved_at: u64,
    /// The latest time any save of this game has seen. A clock behind it was set back.
    #[serde(default)]
    pub highest_seen: u64,
    pub play_time: f64,
    pub sections: Map<String, Value>,
    pub checksum: String,
}

impl Document {
    pub fn new(game: &str, version: u32, play_time: f64, sections: Map<String, Value>) -> Self {
        Self {
            magic: MAGIC.to_owned(),
            game: game.to_owned(),
            version,
            saved_at: now(),
            highest_seen: 0,
            play_time,
            checksum: checksum(&sections),
            sections,
        }
    }

    /// The checksum follows the sections again, after they were changed.
    pub fn seal(&mut self) {
        self.checksum = checksum(&self.sections);
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    /// Reads a document and refuses what is not a sound save of `game`.
    pub fn from_bytes(bytes: &[u8], game: &str, supported: u32) -> Result<Self, SaveError> {
        let document: Document = serde_json::from_slice(bytes).map_err(|_| SaveError::Damaged)?;
        if document.magic != MAGIC {
            return Err(SaveError::Damaged);
        }
        if document.game != game {
            return Err(SaveError::Foreign);
        }
        if document.checksum != checksum(&document.sections) {
            return Err(SaveError::Damaged);
        }
        if document.version > supported {
            return Err(SaveError::Newer {
                found: document.version,
                supported,
            });
        }
        Ok(document)
    }
}

/// Unix seconds of this moment.
pub fn now() -> u64 {
    crate::platform::unix_now()
}

/// Hex FNV-1a 64 of the compact json of the sections. Finds cut off and
/// broken files, not cheating.
pub fn checksum(sections: &Map<String, Value>) -> String {
    let text = serde_json::to_string(sections).unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Whether a name can be a slot: `[a-z0-9_-]{1,32}`.
pub fn check_slot(slot: &str) -> Result<(), SaveError> {
    let fine = (1..=32).contains(&slot.len())
        && slot.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
        });
    if fine {
        Ok(())
    } else {
        Err(SaveError::Format(format!(
            "\"{slot}\" is no slot name, use a-z, 0-9, _ and -"
        )))
    }
}

/// The file of a slot in the folder of the saves.
pub fn slot_file(folder: &Path, slot: &str) -> PathBuf {
    folder.join(format!("{slot}.json"))
}

/// Writes a file so that a crash at any moment leaves a loadable save: the
/// bytes go to a file next to it first, the files before become backups.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder)?;
    // same folder: a rename is only atomic within one volume
    let temp = path.with_extension("tmp");
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    if path.exists() {
        let [first, second] = BACKUPS.map(|backup| path.with_extension(backup));
        if first.exists() {
            fs::rename(&first, &second)?;
        }
        fs::rename(path, &first)?;
    }
    fs::rename(&temp, path)?;
    #[cfg(unix)]
    File::open(folder)?.sync_all()?;
    Ok(())
}

/// A save that was read, and where it came from.
#[derive(Debug)]
pub struct Read {
    pub document: Document,
    pub from_backup: bool,
    /// The file the document was read from.
    pub source: PathBuf,
}

/// Reads a save, falling back to its backups when the file is gone or damaged.
pub fn read_with_backups(path: &Path, game: &str, supported: u32) -> Result<Read, SaveError> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let slot = path.file_stem().and_then(|name| name.to_str());
    let slot = slot.ok_or(SaveError::Missing)?;
    let storage = crate::platform::FileStorage::new(folder);
    let loaded = crate::platform::load(&storage, slot, game, supported)?;
    Ok(Read {
        document: loaded.document,
        from_backup: loaded.from_backup,
        source: folder.join(loaded.source),
    })
}

/// Upgrades the sections of an old save.
pub type Migration = fn(&mut Map<String, Value>);

/// Brings a document to `version` with the migrations, each one upgrading
/// from its index by one. Gives the version it came from when it was older.
pub fn migrate(
    document: &mut Document,
    migrations: &std::collections::BTreeMap<u32, Migration>,
    version: u32,
) -> Result<Option<u32>, SaveError> {
    let from = document.version;
    if from >= version {
        return Ok(None);
    }
    for step in from..version {
        let Some(migration) = migrations.get(&step) else {
            return Err(SaveError::Format(format!(
                "saves of version {step} can no longer be read"
            )));
        };
        migration(&mut document.sections);
    }
    document.version = version;
    document.seal();
    Ok(Some(from))
}

/// What a slot holds, without loading it.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotInfo {
    pub name: String,
    pub saved_at: u64,
    pub play_time: f64,
    pub version: u32,
    /// The file can not be read, a backup may still load.
    pub damaged: bool,
}

/// The slots in a folder, the one saved last first.
pub fn slots(folder: &Path, game: &str) -> Vec<SlotInfo> {
    crate::platform::slots(&crate::platform::FileStorage::new(folder), game)
}

/// Removes a slot with its backups.
pub fn delete(folder: &Path, slot: &str) -> io::Result<()> {
    let path = slot_file(folder, slot);
    let mut files = vec![path.clone(), path.with_extension("tmp")];
    files.extend(BACKUPS.map(|backup| path.with_extension(backup)));
    for file in files {
        match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// The folder a game keeps its data in, a place steam can sync.
pub fn data_dir(organisation: &str, game: &str) -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(target_arch = "wasm32") {
        // a page has no folders, the name keeps the entries of games apart
        Some(PathBuf::from(game))
    } else if cfg!(windows) {
        let mut folder = var("APPDATA")?;
        if !organisation.is_empty() {
            folder.push(organisation);
        }
        Some(folder.join(game).join("data"))
    } else if cfg!(target_os = "macos") {
        let name = if organisation.is_empty() {
            game.to_owned()
        } else {
            format!("{organisation}.{game}")
        };
        Some(var("HOME")?.join("Library/Application Support").join(name))
    } else {
        let base = var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))?;
        Some(base.join(game))
    }
}
