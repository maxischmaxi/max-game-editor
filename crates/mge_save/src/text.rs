//! A save as one line of text, to share or to carry to another machine.

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use miniz_oxide::deflate::compress_to_vec_zlib;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;

use crate::file::{Document, SaveError};

/// The most a text may unpack to.
const LIMIT: usize = 64 * 1024 * 1024;

pub fn export(document: &Document) -> String {
    let json = serde_json::to_vec(document).unwrap_or_default();
    STANDARD_NO_PAD.encode(compress_to_vec_zlib(&json, 8))
}

pub fn import(text: &str, game: &str, supported: u32) -> Result<Document, SaveError> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let packed = STANDARD_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| SaveError::Format("this is no save text".to_owned()))?;
    let json = decompress_to_vec_zlib_with_limit(&packed, LIMIT).map_err(|_| SaveError::Damaged)?;
    Document::from_bytes(&json, game, supported)
}
