//! Takes the pictures out of a binary glTF, so that an export can write them
//! as textures the gpu reads. The model then names them as files beside it.

use serde_json::{Value, json};

/// What a picture of a model holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Color,
    Data,
}

/// A model without the pictures that were taken out of it.
pub struct Split {
    pub glb: Vec<u8>,
    /// Name beside the model and contents of every file that was taken out.
    pub files: Vec<(String, Vec<u8>)>,
}

const MAGIC: u32 = 0x4654_6c67;
const JSON: u32 = 0x4e4f_534a;
const BIN: u32 = 0x004e_4942;

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The json and the binary part of a glb.
fn parts(glb: &[u8]) -> Option<(Value, &[u8])> {
    if word(glb, 0)? != MAGIC || word(glb, 4)? != 2 {
        return None;
    }
    let (mut at, mut json, mut bin) = (12, None, None);
    while at + 8 <= glb.len() {
        let len = word(glb, at)? as usize;
        let data = glb.get(at + 8..at + 8 + len)?;
        match word(glb, at + 4)? {
            JSON if json.is_none() => json = Some(data),
            BIN if bin.is_none() => bin = Some(data),
            _ => {}
        }
        at += 8 + len.next_multiple_of(4);
    }
    Some((serde_json::from_slice(json?).ok()?, bin.unwrap_or(&[])))
}

fn glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    let mut text = serde_json::to_vec(json).unwrap_or_default();
    text.resize(text.len().next_multiple_of(4), b' ');
    let bin_len = bin.len().next_multiple_of(4);
    let mut out = Vec::with_capacity(28 + text.len() + bin_len);
    let total = 12 + 8 + text.len() + if bin.is_empty() { 0 } else { 8 + bin_len };
    for value in [MAGIC, 2, total as u32, text.len() as u32, JSON] {
        out.extend(value.to_le_bytes());
    }
    out.extend(text);
    if !bin.is_empty() {
        out.extend((bin_len as u32).to_le_bytes());
        out.extend(BIN.to_le_bytes());
        out.extend(bin);
        out.resize(out.len() + bin_len - bin.len(), 0);
    }
    out
}

/// What every image is used as. `None` for one that is color here and data
/// there, or used where nothing is known about it.
fn uses(json: &Value) -> Vec<Option<Use>> {
    let images = json["images"].as_array().map_or(0, Vec::len);
    let source = |texture: u64| json["textures"][texture as usize]["source"].as_u64();
    let mut found: Vec<Vec<Option<Use>>> = vec![Vec::new(); images];
    fn walk(value: &Value, visit: &mut dyn FnMut(&str, u64)) {
        match value {
            Value::Object(fields) => {
                for (key, field) in fields {
                    if let Some(index) = field.get("index").and_then(Value::as_u64)
                        && key.to_ascii_lowercase().ends_with("texture")
                    {
                        visit(key, index);
                    }
                    walk(field, visit);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, visit)),
            _ => {}
        }
    }
    walk(&json["materials"], &mut |key, texture| {
        let what = match key {
            "baseColorTexture" | "emissiveTexture" => Some(Use::Color),
            "normalTexture" | "occlusionTexture" | "metallicRoughnessTexture" => Some(Use::Data),
            _ => None,
        };
        if let Some(image) = source(texture).filter(|image| (*image as usize) < images) {
            found[image as usize].push(what);
        }
    });
    (found.into_iter())
        .map(|found| {
            let first = found.first().copied().flatten()?;
            found
                .iter()
                .all(|what| *what == Some(first))
                .then_some(first)
        })
        .collect()
}

/// A file name as a uri.
fn uri(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The model with every picture `bake` makes a texture of taken out. `bake`
/// gets the file of a picture and what it holds, and answers with the
/// extension and the contents of its texture. `None` when nothing was taken.
pub fn split(
    model: &[u8],
    name: &str,
    bake: &(dyn Fn(&[u8], Use) -> Option<(String, Vec<u8>)> + Sync),
) -> Option<Split> {
    use rayon::prelude::*;

    let (mut json, bin) = parts(model)?;
    // the binary part is the first buffer, when that one names no file
    if json["buffers"][0].get("uri").is_some() {
        return None;
    }
    let range = |view: &Value| {
        let start = view["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = view["byteLength"].as_u64()? as usize;
        (view["buffer"].as_u64() == Some(0)).then_some(())?;
        bin.get(start..start + len)
    };
    let views = json["bufferViews"].as_array()?.clone();
    let wanted: Vec<(usize, usize, Use)> = (uses(&json).into_iter().enumerate())
        .filter_map(|(image, what)| {
            let view = json["images"][image]["bufferView"].as_u64()? as usize;
            Some((image, view, what?))
        })
        .collect();
    let baked: Vec<(usize, usize, String, Vec<u8>)> = wanted
        .into_par_iter()
        .filter_map(|(image, view, what)| {
            let (extension, file) = bake(range(views.get(view)?)?, what)?;
            Some((image, view, format!("{name}.{image}.{extension}"), file))
        })
        .collect();
    if baked.is_empty() {
        return None;
    }
    // a view another image or an accessor reads as well stays
    let mut gone: Vec<usize> = baked.iter().map(|(_, view, ..)| *view).collect();
    gone.sort_unstable();
    gone.dedup();
    let taken: Vec<usize> = baked.iter().map(|(image, ..)| *image).collect();
    let read_elsewhere = |view: usize| {
        let by_image =
            (json["images"].as_array().into_iter().flatten().enumerate()).any(|(image, def)| {
                !taken.contains(&image) && def["bufferView"].as_u64() == Some(view as u64)
            });
        let by_accessor = (json["accessors"].as_array().into_iter().flatten())
            .any(|accessor| accessor["bufferView"].as_u64() == Some(view as u64));
        by_image || by_accessor
    };
    gone.retain(|view| !read_elsewhere(*view));

    let mut files = Vec::new();
    for (image, _, file, contents) in baked {
        let def = json["images"][image].as_object_mut()?;
        def.remove("bufferView");
        def.remove("mimeType");
        def.insert("uri".to_owned(), json!(uri(&file)));
        files.push((file, contents));
    }
    // the views keep their numbers, what they read moves together
    let mut packed: Vec<u8> = Vec::new();
    for (index, view) in json["bufferViews"].as_array_mut()?.iter_mut().enumerate() {
        if view["buffer"].as_u64() != Some(0) {
            continue;
        }
        let bytes: &[u8] = match gone.contains(&index) {
            true => &[0],
            false => range(view)?,
        };
        packed.resize(packed.len().next_multiple_of(4), 0);
        view["byteOffset"] = json!(packed.len());
        view["byteLength"] = json!(bytes.len());
        packed.extend(bytes);
    }
    json["buffers"][0]["byteLength"] = json!(packed.len());
    Some(Split {
        glb: glb(&json, &packed),
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Vec<u8> {
        // two pictures and the three bytes of a mesh between them
        let bin = [b"COLOR".as_slice(), b"\0\0\0", b"abc", b"\0", b"ROUGH"].concat();
        let json = json!({
            "asset": {"version": "2.0"},
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 5},
                {"buffer": 0, "byteOffset": 8, "byteLength": 3},
                {"buffer": 0, "byteOffset": 12, "byteLength": 5},
            ],
            "accessors": [{"bufferView": 1, "componentType": 5121, "count": 3, "type": "SCALAR"}],
            "images": [
                {"bufferView": 0, "mimeType": "image/png"},
                {"bufferView": 2, "mimeType": "image/png"},
            ],
            "textures": [{"source": 0}, {"source": 1}],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorTexture": {"index": 0},
                    "metallicRoughnessTexture": {"index": 1},
                },
            }],
        });
        glb(&json, &bin)
    }

    #[test]
    fn pictures_leave_and_the_rest_moves_together() {
        let bake = |file: &[u8], what: Use| {
            let extension = match what {
                Use::Color => "srgb.tex",
                Use::Data => "linear.tex",
            };
            Some((extension.to_owned(), file.to_ascii_lowercase()))
        };
        let split = split(&model(), "my car.glb", &bake).unwrap();
        assert_eq!(
            split.files,
            vec![
                ("my car.glb.0.srgb.tex".to_owned(), b"color".to_vec()),
                ("my car.glb.1.linear.tex".to_owned(), b"rough".to_vec()),
            ]
        );
        let (json, bin) = parts(&split.glb).unwrap();
        assert_eq!(json["images"][0], json!({"uri": "my%20car.glb.0.srgb.tex"}));
        assert_eq!(
            json["images"][1],
            json!({"uri": "my%20car.glb.1.linear.tex"})
        );
        // the mesh is still read through the second view
        let view = &json["bufferViews"][1];
        let start = view["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(&bin[start..start + 3], b"abc");
        assert_eq!(json["bufferViews"].as_array().unwrap().len(), 3);
        // 17 bytes before, the part itself is filled up to whole words
        assert_eq!(json["buffers"][0]["byteLength"], json!(9));
        assert_eq!(bin.len(), 12);
    }

    #[test]
    fn a_picture_nothing_is_known_of_stays() {
        let (mut json, bin) = {
            let model = model();
            let (json, bin) = parts(&model).unwrap();
            (json, bin.to_vec())
        };
        // the same picture as color and as data, and one used by an extension
        json["materials"][0]["occlusionTexture"] = json!({"index": 0});
        json["materials"][0]["extensions"] = json!({"x": {"sheenTexture": {"index": 1}}});
        assert_eq!(uses(&json), vec![None, None]);
        let all = |_: &[u8], _: Use| Some(("t".to_owned(), Vec::new()));
        assert!(split(&glb(&json, &bin), "m.glb", &all).is_none());
        // and nothing is taken when no picture can be baked
        assert!(split(&model(), "m.glb", &|_, _| None).is_none());
    }
}
