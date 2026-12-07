//! Sprite sheets: the frames of an image and the animations made of them.

use bevy_math::{UVec2, Vec2};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// An image cut into frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteSheetDef {
    pub image: AssetRef,
    /// Pixels of the image, written by the editor.
    pub image_size: UVec2,
    pub frames: Vec<FrameDef>,
    pub animations: Vec<SpriteAnimDef>,
    /// The grid the frames were cut with, to cut them again.
    pub grid: Option<GridDef>,
    /// Pixels that make one unit of the world.
    pub pixels_per_unit: f32,
    /// Pixel art: the image is not smoothed.
    pub pixelated: bool,
}

impl Default for SpriteSheetDef {
    fn default() -> Self {
        Self {
            image: AssetRef::new(""),
            image_size: UVec2::ZERO,
            frames: Vec::new(),
            animations: Vec::new(),
            grid: None,
            pixels_per_unit: 100.0,
            pixelated: false,
        }
    }
}

impl Document for SpriteSheetDef {
    const KIND: DocumentKind = DocumentKind::SpriteSheet;
}

impl SpriteSheetDef {
    /// The number of the frame of a name.
    pub fn frame(&self, name: &str) -> Option<usize> {
        self.frames.iter().position(|frame| frame.name == name)
    }

    pub fn animation(&self, name: &str) -> Option<&SpriteAnimDef> {
        self.animations
            .iter()
            .find(|animation| animation.name == name)
    }

    /// A frame name the sheet does not have yet.
    pub fn free_frame_name(&self) -> String {
        let mut number = self.frames.len();
        loop {
            let name = format!("frame_{number}");
            if self.frame(&name).is_none() {
                return name;
            }
            number += 1;
        }
    }

    /// Takes a frame out, animations keep showing the frames they showed.
    pub fn remove_frame(&mut self, index: usize) -> bool {
        if index >= self.frames.len() {
            return false;
        }
        self.frames.remove(index);
        let index = index as u32;
        for animation in &mut self.animations {
            let mut slot = 0;
            let mut kept = Vec::with_capacity(animation.frames.len());
            // holds and events follow the frames that stay
            let mut holds = Vec::new();
            let mut moved = Vec::new();
            for (at, frame) in animation.frames.iter().enumerate() {
                if *frame == index {
                    continue;
                }
                kept.push(if *frame > index { *frame - 1 } else { *frame });
                if let Some(hold) = animation.holds.get(at) {
                    holds.push(*hold);
                }
                let events = animation
                    .events
                    .iter()
                    .filter(|event| event.0 as usize == at);
                moved.extend(events.map(|event| (slot, event.1.clone())));
                slot += 1;
            }
            animation.frames = kept;
            animation.holds = holds;
            animation.events = moved;
        }
        true
    }
}

/// One rectangle of a sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameDef {
    /// Unique in its sheet.
    pub name: String,
    /// x, y, width and height in pixels, from the top left.
    pub rect: [u32; 4],
    /// Where the frame is held, 0 to 1 from its bottom left.
    pub pivot: Vec2,
    /// Pixels at the left, right, top and bottom that are not stretched.
    pub border: [u32; 4],
}

impl Default for FrameDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            rect: [0; 4],
            pivot: Vec2::splat(0.5),
            border: [0; 4],
        }
    }
}

impl FrameDef {
    pub fn size(&self) -> UVec2 {
        UVec2::new(self.rect[2], self.rect[3])
    }

    /// Whether the frame has borders to keep.
    pub fn sliced(&self) -> bool {
        self.border != [0; 4]
    }
}

/// A grid frames are cut by, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GridDef {
    pub cell: UVec2,
    pub padding: UVec2,
    pub offset: UVec2,
}

/// What an animation does at its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SpriteAnimMode {
    #[default]
    Loop,
    Once,
    PingPong,
}

/// Frames of a sheet shown one after the other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteAnimDef {
    pub name: String,
    /// Numbers of the frames in the sheet.
    pub frames: Vec<u32>,
    /// Frames a second.
    pub fps: f32,
    /// How many times longer each frame stays, empty for all the same.
    pub holds: Vec<f32>,
    pub mode: SpriteAnimMode,
    /// Names sent when a frame starts, by its place in `frames`.
    pub events: Vec<(u32, String)>,
}

impl Default for SpriteAnimDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            frames: Vec::new(),
            fps: 12.0,
            holds: Vec::new(),
            mode: SpriteAnimMode::Loop,
            events: Vec::new(),
        }
    }
}

impl SpriteAnimDef {
    /// Seconds the frame at a place of `frames` stays.
    pub fn frame_seconds(&self, at: usize) -> f32 {
        let hold = self.holds.get(at).copied().unwrap_or(1.0).max(0.01);
        hold / self.fps.max(0.01)
    }
}

/// How a sprite fills a size other than that of its frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SpriteDraw {
    /// Stretched.
    #[default]
    Normal,
    /// The borders of the frame keep their size.
    Sliced,
    /// Repeated along the named axes.
    Tiled { x: bool, y: bool },
}

/// Plays the animations of the sheet of a sprite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteAnimatorDef {
    pub animation: String,
    pub autoplay: bool,
    pub speed: f32,
    /// Starts somewhere in the animation so a crowd does not move as one.
    pub random_start: bool,
}

impl Default for SpriteAnimatorDef {
    fn default() -> Self {
        Self {
            animation: String::new(),
            autoplay: true,
            speed: 1.0,
            random_start: false,
        }
    }
}
