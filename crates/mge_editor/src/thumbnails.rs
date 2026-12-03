//! Small pictures of image files for the asset browser.
//!
//! The panels ask for a picture by project path, files are decoded off the
//! main thread and the least recently shown ones are dropped again.

use std::{collections::HashMap, path::PathBuf, time::SystemTime};

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    tasks::{AsyncComputeTaskPool, Task, block_on},
};
use bevy_egui::{EguiContexts, EguiTextureHandle, egui};

use crate::state::Editor;

/// Longest side of a picture in pixels.
const SIZE: u32 = 192;
/// Pictures kept, the ones not shown for the longest time go first.
const LIMIT: usize = 800;
/// Files decoded at the same time.
const PARALLEL: usize = 6;

const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

pub fn plugin(app: &mut App) {
    app.add_systems(Update, load);
}

/// Whether a file can be shown as a picture.
pub fn supported(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, end)| {
        EXTENSIONS
            .iter()
            .any(|known| end.eq_ignore_ascii_case(known))
    })
}

#[derive(Clone, Copy, PartialEq)]
pub struct Picture {
    pub texture: egui::TextureId,
    pub size: egui::Vec2,
}

struct Entry {
    /// `None` for a file that could not be read.
    picture: Option<(Picture, Handle<Image>)>,
    modified: Option<SystemTime>,
    seen: u64,
}

struct Pixels {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

#[derive(Default)]
pub struct Thumbnails {
    entries: HashMap<String, Entry>,
    wanted: Vec<(String, Option<SystemTime>)>,
    loading: HashMap<String, (Option<SystemTime>, Task<Option<Pixels>>)>,
    frame: u64,
}

impl Thumbnails {
    /// The picture of a file, asks for it when it is not there yet.
    pub fn get(&mut self, path: &str, modified: Option<SystemTime>) -> Option<Picture> {
        if let Some(entry) = self.entries.get_mut(path) {
            entry.seen = self.frame;
            if entry.modified == modified {
                return entry.picture.as_ref().map(|(picture, _)| *picture);
            }
        }
        if self.wanted.len() < 256 {
            self.wanted.push((path.to_owned(), modified));
        }
        // the old picture stays until the new one is there
        self.entries
            .get(path)
            .and_then(|entry| entry.picture.as_ref().map(|(picture, _)| *picture))
    }
}

fn decode(file: PathBuf) -> Option<Pixels> {
    let image = image::open(file).ok()?.thumbnail(SIZE, SIZE).into_rgba8();
    Some(Pixels {
        width: image.width(),
        height: image.height(),
        data: image.into_raw(),
    })
}

fn load(mut editor: ResMut<Editor>, mut contexts: EguiContexts, mut images: ResMut<Assets<Image>>) {
    // nothing asked and nothing under way, leave the editor untouched
    {
        let thumbs = &editor.bypass_change_detection().thumbnails;
        if thumbs.wanted.is_empty() && thumbs.loading.is_empty() {
            let thumbs = &mut editor.bypass_change_detection().thumbnails;
            thumbs.frame += 1;
            return;
        }
    }
    let root = editor.project.root.clone();
    let thumbs = &mut editor.bypass_change_detection().thumbnails;
    thumbs.frame += 1;

    let wanted = std::mem::take(&mut thumbs.wanted);
    for (path, modified) in wanted {
        if thumbs.loading.len() >= PARALLEL {
            break;
        }
        let known = thumbs
            .entries
            .get(&path)
            .is_some_and(|entry| entry.modified == modified);
        if known || thumbs.loading.contains_key(&path) {
            continue;
        }
        let file = root.join(&path);
        let task = AsyncComputeTaskPool::get().spawn(async move { decode(file) });
        thumbs.loading.insert(path, (modified, task));
    }

    let done: Vec<String> = thumbs
        .loading
        .iter()
        .filter(|(_, (_, task))| task.is_finished())
        .map(|(path, _)| path.clone())
        .collect();
    for path in done {
        let Some((modified, task)) = thumbs.loading.remove(&path) else {
            continue;
        };
        let picture = block_on(task).map(|pixels| {
            let size = egui::vec2(pixels.width as f32, pixels.height as f32);
            let handle = images.add(Image::new(
                Extent3d {
                    width: pixels.width,
                    height: pixels.height,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                pixels.data,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::RENDER_WORLD,
            ));
            let texture = contexts.add_image(EguiTextureHandle::Strong(handle.clone()));
            (Picture { texture, size }, handle)
        });
        let entry = Entry {
            picture,
            modified,
            seen: thumbs.frame,
        };
        if let Some(old) = thumbs.entries.insert(path, entry) {
            release(old, &mut contexts, &mut images);
        }
    }

    if thumbs.entries.len() > LIMIT {
        let mut seen: Vec<u64> = thumbs.entries.values().map(|entry| entry.seen).collect();
        seen.sort_unstable();
        // drop a good share at once so this does not run every frame
        let border = seen[seen.len() - LIMIT * 3 / 4];
        let old: Vec<String> = thumbs
            .entries
            .iter()
            .filter(|(_, entry)| entry.seen < border)
            .map(|(path, _)| path.clone())
            .collect();
        for path in old {
            if let Some(entry) = thumbs.entries.remove(&path) {
                release(entry, &mut contexts, &mut images);
            }
        }
    }
}

fn release(entry: Entry, contexts: &mut EguiContexts, images: &mut Assets<Image>) {
    if let Some((_, handle)) = entry.picture {
        contexts.remove_image(handle.id());
        images.remove(&handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_get_a_thumbnail() {
        assert!(supported("assets/textures/Ground110/color.PNG"));
        assert!(supported("assets/a.webp"));
        assert!(!supported("assets/models/tree.glb"));
        assert!(!supported("assets/png"));
    }
}
