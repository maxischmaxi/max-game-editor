use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{FORMAT_VERSION, OLDEST_RON_VERSION};

/// First bytes of every binary document.
pub const MAGIC: [u8; 4] = *b"MGE\0";
const HEADER_LEN: usize = MAGIC.len() + 1 + 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DocumentKind {
    World = 1,
    Map = 2,
    Prefab = 3,
    Material = 4,
    TerrainTile = 5,
    Collider = 6,
    Lod = 7,
    LodMeshes = 8,
    Anim = 9,
    Animator = 10,
    Rig = 11,
    Table = 12,
    Ui = 13,
    Cue = 14,
    Effect = 15,
    Text = 16,
    Lang = 17,
    NavMesh = 18,
    SpriteSheet = 19,
    Behavior = 20,
    LightBake = 21,
}

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("unsupported format version {found}, expected {expected}")]
    Version { found: u32, expected: u32 },
    #[error("binary document is truncated")]
    Truncated,
    #[error("binary document has kind {found}, expected {expected:?}")]
    Kind { found: u8, expected: DocumentKind },
    #[error("invalid ron: {0}")]
    Ron(#[from] ron::error::SpannedError),
    #[error("failed to write ron: {0}")]
    RonWrite(#[from] ron::Error),
    #[error("invalid binary document: {0}")]
    Binary(#[from] postcard::Error),
}

#[derive(Serialize)]
struct VersionedRef<'a, T> {
    version: u32,
    data: &'a T,
}

#[derive(Deserialize)]
struct Versioned<T> {
    version: u32,
    data: T,
}

/// A top level file of the format.
pub trait Document: Serialize + DeserializeOwned + Sized {
    const KIND: DocumentKind;
    /// Oldest binary version whose layout this document still reads.
    const OLDEST_BINARY: u32 = FORMAT_VERSION;

    fn to_ron(&self) -> Result<String, FormatError> {
        to_ron_with_depth(self, usize::MAX)
    }

    fn from_ron(text: &str) -> Result<Self, FormatError> {
        let doc: Versioned<Self> = ron::from_str(text)?;
        check_version(doc.version, OLDEST_RON_VERSION)?;
        Ok(doc.data)
    }

    fn to_bytes(&self) -> Result<Vec<u8>, FormatError> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(&MAGIC);
        out.push(Self::KIND as u8);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        Ok(postcard::to_extend(self, out)?)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, FormatError> {
        if bytes.len() < HEADER_LEN || bytes[..MAGIC.len()] != MAGIC {
            return Err(FormatError::Truncated);
        }
        let kind = bytes[MAGIC.len()];
        if kind != Self::KIND as u8 {
            return Err(FormatError::Kind {
                found: kind,
                expected: Self::KIND,
            });
        }
        let version = u32::from_le_bytes(bytes[MAGIC.len() + 1..HEADER_LEN].try_into().unwrap());
        check_version(version, Self::OLDEST_BINARY)?;
        Ok(postcard::from_bytes(&bytes[HEADER_LEN..])?)
    }

    /// Reads either encoding, detected by the magic bytes.
    fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        if is_binary(bytes) {
            Self::from_bytes(bytes)
        } else {
            let text = std::str::from_utf8(bytes).map_err(|_| FormatError::Truncated)?;
            Self::from_ron(text)
        }
    }
}

/// Writes a document as RON, everything nested deeper than `depth` stays on one line.
pub(crate) fn to_ron_with_depth<T: Serialize>(
    data: &T,
    depth: usize,
) -> Result<String, FormatError> {
    let config = ron::ser::PrettyConfig::new()
        .struct_names(false)
        .depth_limit(depth);
    let doc = VersionedRef {
        version: FORMAT_VERSION,
        data,
    };
    Ok(ron::ser::to_string_pretty(&doc, config)?)
}

pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(&MAGIC)
}

fn check_version(found: u32, oldest: u32) -> Result<(), FormatError> {
    if (oldest..=FORMAT_VERSION).contains(&found) {
        Ok(())
    } else {
        Err(FormatError::Version {
            found,
            expected: FORMAT_VERSION,
        })
    }
}
