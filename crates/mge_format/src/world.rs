use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// Physics engines usually support at most 32 collision layers.
pub const MAX_COLLISION_LAYERS: usize = 32;

/// Named reference to another document of the world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedRef {
    pub name: String,
    pub path: AssetRef,
}

/// Manifest of a world, the entry point the runtime loads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldDef {
    pub name: String,
    pub maps: Vec<NamedRef>,
    pub prefabs: Vec<NamedRef>,
    pub materials: Vec<NamedRef>,
    /// Name of the map to open first.
    pub default_map: Option<String>,
    /// Names of the collision layers, the index is the bit of the layer.
    pub collision_layers: Vec<String>,
    /// Tables and other documents no map refers to.
    pub documents: Vec<NamedRef>,
    /// Codes of the languages of the game. Texts are written in the first
    /// one, it is what a missing translation falls back to.
    pub languages: Vec<String>,
    /// Fonts tried in order for what the font of a text cannot show.
    pub fallback_fonts: Vec<AssetRef>,
    /// An export packs the textures of materials into blocks the gpu reads.
    pub compress_textures: bool,
    /// The buses the sound is mixed on.
    pub audio: crate::AudioDef,
}

impl Default for WorldDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            maps: Vec::new(),
            prefabs: Vec::new(),
            materials: Vec::new(),
            default_map: None,
            collision_layers: Vec::new(),
            documents: Vec::new(),
            languages: vec![crate::DEFAULT_LANGUAGE.to_owned()],
            fallback_fonts: Vec::new(),
            compress_textures: true,
            audio: crate::AudioDef::default(),
        }
    }
}

impl WorldDef {
    /// The language texts are written in.
    pub fn source_language(&self) -> &str {
        self.languages.first().map_or(crate::DEFAULT_LANGUAGE, String::as_str)
    }

    pub fn map(&self, name: &str) -> Option<&AssetRef> {
        find(&self.maps, name)
    }

    pub fn prefab(&self, name: &str) -> Option<&AssetRef> {
        find(&self.prefabs, name)
    }

    pub fn material(&self, name: &str) -> Option<&AssetRef> {
        find(&self.materials, name)
    }

    /// A loose document by name and kind: `document("prices", "table")`.
    pub fn document(&self, name: &str, kind: &str) -> Option<&AssetRef> {
        (self.documents.iter())
            .find(|document| document.name == name && document.path.document_kind() == Some(kind))
            .map(|document| &document.path)
    }
}

fn find<'a>(refs: &'a [NamedRef], name: &str) -> Option<&'a AssetRef> {
    refs.iter().find(|r| r.name == name).map(|r| &r.path)
}

impl Document for WorldDef {
    const KIND: DocumentKind = DocumentKind::World;
    const OLDEST_BINARY: u32 = 12;
}
