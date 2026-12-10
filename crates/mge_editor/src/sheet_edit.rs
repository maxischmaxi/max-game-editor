//! What the sprites workspace shows, and the edits of its panels.

use std::{path::Path, sync::Arc};

use bevy::math::{UVec2, Vec2};
use bevy_egui::egui;
use mge_format::{FrameDef, GridDef, SpriteAnimDef, SpriteSheetDef};
use mge_runtime::sprite_anim::PlayState;

/// What a drag on the canvas does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Picks and moves frames.
    #[default]
    Select,
    /// Draws a new frame.
    Draw,
    /// Sets the pivot of the frame.
    Pivot,
    /// Pulls the borders of the nine-slice.
    Border,
}

/// The image of a sheet as the canvas draws it.
pub struct Picture {
    pub path: String,
    pub texture: egui::TextureHandle,
    pub size: UVec2,
    /// Its pixels as rgba, slicing looks for empty cells in them.
    pub pixels: Arc<Vec<u8>>,
}

/// What the grid popup is set to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slice {
    pub grid: GridDef,
    /// Cells without a visible pixel make no frame.
    pub skip_empty: bool,
}

/// A drag on the canvas, in pixels of the image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    /// A new frame from where the drag began.
    Draw {
        from: Vec2,
    },
    /// The picked frames follow the pointer.
    Move {
        from: Vec2,
    },
    /// A side of the nine-slice: 0 left, 1 right, 2 top, 3 bottom.
    Border {
        side: usize,
    },
    Pivot,
}

pub struct SheetEdit {
    /// Name of the sheet that is shown.
    pub doc: Option<String>,
    /// The picked frames, in the order they were picked.
    pub frames: Vec<usize>,
    pub animation: Option<usize>,
    /// The picked place in the strip of the animation.
    pub place: Option<usize>,
    pub tool: Tool,
    /// Screen points per pixel of the image.
    pub zoom: f32,
    /// The pixel of the image in the middle of the canvas.
    pub centre: Vec2,
    /// The canvas still has to fit the image.
    pub fit: bool,
    pub drag: Option<Drag>,
    pub slice: Option<Slice>,
    pub picture: Option<Picture>,
    pub playing: bool,
    pub play: PlayState,
    pub speed: f32,
    /// Size the preview stretches a sliced frame to, in pixels of the image.
    pub stretch: Vec2,
    pub renaming: Option<(Renamed, String, bool)>,
}

/// What a name is typed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renamed {
    Frame(usize),
    Animation(usize),
}

impl Default for SheetEdit {
    fn default() -> Self {
        Self {
            doc: None,
            frames: Vec::new(),
            animation: None,
            place: None,
            tool: Tool::Select,
            zoom: 1.0,
            centre: Vec2::ZERO,
            fit: true,
            drag: None,
            slice: None,
            picture: None,
            playing: true,
            play: PlayState::default(),
            speed: 1.0,
            stretch: Vec2::new(96.0, 64.0),
            renaming: None,
        }
    }
}

impl SheetEdit {
    /// Forgets the sheet, the options of the canvas stay.
    pub fn close(&mut self) {
        *self = Self {
            tool: self.tool,
            speed: self.speed,
            stretch: self.stretch,
            ..Self::default()
        };
    }

    /// Picks one frame, or adds it to the picked ones.
    pub fn pick(&mut self, frame: usize, add: bool) {
        if !add {
            self.frames = vec![frame];
        } else if let Some(at) = self.frames.iter().position(|picked| *picked == frame) {
            self.frames.remove(at);
        } else {
            self.frames.push(frame);
        }
    }

    /// Drops what points past the end of the sheet.
    pub fn settle(&mut self, def: &SpriteSheetDef) {
        self.frames.retain(|frame| *frame < def.frames.len());
        if self.animation.is_some_and(|at| at >= def.animations.len()) {
            self.animation = None;
        }
        let places = (self.animation).map_or(0, |at| def.animations[at].frames.len());
        if self.place.is_some_and(|place| place >= places) {
            self.place = None;
        }
    }
}

/// Reads an image for the canvas.
pub fn read_picture(ctx: &egui::Context, root: &Path, path: &str) -> Option<Picture> {
    let file = root.join(path);
    let image = image::open(&file).ok()?.into_rgba8();
    let size = UVec2::new(image.width(), image.height());
    let pixels = image.into_raw();
    let shown =
        egui::ColorImage::from_rgba_unmultiplied([size.x as usize, size.y as usize], &pixels);
    let texture = ctx.load_texture(
        format!("sheet:{path}"),
        shown,
        egui::TextureOptions::NEAREST,
    );
    Some(Picture {
        path: path.to_owned(),
        texture,
        size,
        pixels: Arc::new(pixels),
    })
}

/// The cells of a grid over an image, row by row.
pub fn grid_cells(image: UVec2, grid: GridDef) -> Vec<[u32; 4]> {
    let mut cells = Vec::new();
    if grid.cell.x == 0 || grid.cell.y == 0 {
        return cells;
    }
    // any number can be typed, a sum past u32 ends the grid
    let fits = |at: u32, cell: u32, size: u32| at.checked_add(cell).is_some_and(|end| end <= size);
    let mut y = grid.offset.y;
    while fits(y, grid.cell.y, image.y) {
        let mut x = grid.offset.x;
        while fits(x, grid.cell.x, image.x) {
            cells.push([x, y, grid.cell.x, grid.cell.y]);
            let Some(next) = x
                .checked_add(grid.cell.x)
                .and_then(|x| x.checked_add(grid.padding.x))
            else {
                break;
            };
            x = next;
        }
        let Some(next) = y
            .checked_add(grid.cell.y)
            .and_then(|y| y.checked_add(grid.padding.y))
        else {
            break;
        };
        y = next;
    }
    cells
}

/// Whether no pixel of a rectangle of an rgba image can be seen.
pub fn is_empty(pixels: &[u8], image: UVec2, rect: [u32; 4]) -> bool {
    let [x, y, width, height] = rect;
    (y..(y + height).min(image.y)).all(|row| {
        (x..(x + width).min(image.x)).all(|column| {
            let at = ((row * image.x + column) * 4 + 3) as usize;
            pixels.get(at).is_none_or(|alpha| *alpha == 0)
        })
    })
}

/// The cells of a grid that become frames.
pub fn sliced(image: UVec2, pixels: Option<&[u8]>, slice: Slice) -> Vec<[u32; 4]> {
    let mut cells = grid_cells(image, slice.grid);
    if let Some(pixels) = pixels.filter(|_| slice.skip_empty) {
        cells.retain(|cell| !is_empty(pixels, image, *cell));
    }
    cells
}

/// Replaces the frames of a sheet by `rects`. A frame whose rectangle stays
/// keeps its name, pivot and border, and the animations keep pointing at it.
pub fn reslice(def: &mut SpriteSheetDef, rects: &[[u32; 4]], grid: GridDef) {
    let old = std::mem::take(&mut def.frames);
    // where every old frame went
    let mut moved: Vec<Option<u32>> = vec![None; old.len()];
    let mut fresh = Vec::new();
    for rect in rects {
        match old.iter().position(|frame| frame.rect == *rect) {
            Some(before) if moved[before].is_none() => {
                moved[before] = Some(def.frames.len() as u32);
                def.frames.push(old[before].clone());
            }
            _ => {
                fresh.push(def.frames.len());
                def.frames.push(FrameDef {
                    rect: *rect,
                    ..Default::default()
                });
            }
        }
    }
    for at in fresh {
        def.frames[at].name = def.free_frame_name();
    }
    for animation in &mut def.animations {
        retarget(animation, &moved);
    }
    def.grid = Some(grid);
}

/// Points an animation at where its frames went, places whose frame is gone leave it.
fn retarget(animation: &mut SpriteAnimDef, moved: &[Option<u32>]) {
    let target = |frame: u32| moved.get(frame as usize).copied().flatten();
    let kept: Vec<bool> = (animation.frames.iter())
        .map(|frame| target(*frame).is_some())
        .collect();
    // where every place of the strip went
    let mut next = 0;
    let places: Vec<Option<u32>> = kept
        .iter()
        .map(|kept| {
            kept.then(|| {
                next += 1;
                next - 1
            })
        })
        .collect();
    let holds = std::mem::take(&mut animation.holds);
    animation.holds = (holds.into_iter().enumerate())
        .filter(|(place, _)| kept.get(*place).copied().unwrap_or(false))
        .map(|(_, hold)| hold)
        .collect();
    animation.events = std::mem::take(&mut animation.events)
        .into_iter()
        .filter_map(|(place, name)| Some((places.get(place as usize).copied()??, name)))
        .collect();
    animation.frames = (animation.frames.iter())
        .filter_map(|frame| target(*frame))
        .collect();
}

/// Frames in the order they are read: row by row, left to right.
pub fn reading_order(def: &SpriteSheetDef, frames: &[usize]) -> Vec<usize> {
    let mut frames: Vec<usize> = (frames.iter().copied())
        .filter(|frame| *frame < def.frames.len())
        .collect();
    frames.sort_by_key(|frame| {
        let [x, y, ..] = def.frames[*frame].rect;
        (y, x)
    });
    frames.dedup();
    frames
}

/// The frame under a pixel of the image, the last drawn first.
pub fn frame_at(def: &SpriteSheetDef, pixel: Vec2) -> Option<usize> {
    def.frames.iter().rposition(|frame| {
        let [x, y, width, height] = frame.rect.map(|side| side as f32);
        pixel.x >= x && pixel.x < x + width && pixel.y >= y && pixel.y < y + height
    })
}

/// A rectangle of whole pixels between two points, kept inside the image.
pub fn rect_between(from: Vec2, to: Vec2, image: UVec2) -> Option<[u32; 4]> {
    let limit = image.as_vec2();
    let min = from.min(to).floor().clamp(Vec2::ZERO, limit);
    let max = from.max(to).ceil().clamp(Vec2::ZERO, limit);
    let size = max - min;
    (size.x >= 1.0 && size.y >= 1.0).then_some([
        min.x as u32,
        min.y as u32,
        size.x as u32,
        size.y as u32,
    ])
}

/// A name no animation of the sheet has.
pub fn free_animation_name(def: &SpriteSheetDef, base: &str) -> String {
    std::iter::once(base.to_owned())
        .chain((2..).map(|n| format!("{base}_{n}")))
        .find(|name| def.animation(name).is_none())
        .expect("a free animation name always exists")
}

/// Adds an animation that goes through `frames` and returns its place.
pub fn add_animation(def: &mut SpriteSheetDef, frames: &[usize]) -> usize {
    def.animations.push(SpriteAnimDef {
        name: free_animation_name(def, "animation"),
        frames: frames.iter().map(|frame| *frame as u32).collect(),
        ..Default::default()
    });
    def.animations.len() - 1
}

/// Takes a place out of the strip of an animation.
pub fn remove_place(animation: &mut SpriteAnimDef, place: usize) {
    if place >= animation.frames.len() {
        return;
    }
    animation.frames.remove(place);
    if place < animation.holds.len() {
        animation.holds.remove(place);
    }
    animation.events.retain(|event| event.0 as usize != place);
    for event in &mut animation.events {
        if event.0 as usize > place {
            event.0 -= 1;
        }
    }
}

/// Swaps two places of the strip, holds and events go along.
pub fn swap_places(animation: &mut SpriteAnimDef, a: usize, b: usize) {
    let count = animation.frames.len();
    if a >= count || b >= count || a == b {
        return;
    }
    animation.frames.swap(a, b);
    if animation.holds.len() <= a.max(b) && animation.holds.iter().any(|hold| *hold != 1.0) {
        animation.holds.resize(count, 1.0);
    }
    if animation.holds.len() > a.max(b) {
        animation.holds.swap(a, b);
    }
    for event in &mut animation.events {
        let place = event.0 as usize;
        if place == a {
            event.0 = b as u32;
        } else if place == b {
            event.0 = a as u32;
        }
    }
}

/// How long a place of the strip stays, in frames.
pub fn hold(animation: &SpriteAnimDef, place: usize) -> f32 {
    animation.holds.get(place).copied().unwrap_or(1.0)
}

pub fn set_hold(animation: &mut SpriteAnimDef, place: usize, hold: f32) {
    if place >= animation.frames.len() {
        return;
    }
    if animation.holds.len() <= place {
        animation.holds.resize(place + 1, 1.0);
    }
    animation.holds[place] = hold.max(0.1);
    // nothing is stored for an animation without holds
    while animation.holds.last() == Some(&1.0) {
        animation.holds.pop();
    }
}

/// The event a place of the strip sends, empty for none.
pub fn event(animation: &SpriteAnimDef, place: usize) -> &str {
    (animation.events.iter())
        .find(|event| event.0 as usize == place)
        .map_or("", |event| event.1.as_str())
}

pub fn set_event(animation: &mut SpriteAnimDef, place: usize, name: &str) {
    animation.events.retain(|event| event.0 as usize != place);
    if !name.is_empty() {
        animation.events.push((place as u32, name.to_owned()));
        animation.events.sort_by_key(|event| event.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cell: u32) -> GridDef {
        GridDef {
            cell: UVec2::splat(cell),
            ..Default::default()
        }
    }

    fn sheet() -> SpriteSheetDef {
        let mut def = SpriteSheetDef {
            image_size: UVec2::new(64, 32),
            ..Default::default()
        };
        let cells = grid_cells(def.image_size, grid(16));
        reslice(&mut def, &cells, grid(16));
        def
    }

    #[test]
    fn a_grid_of_huge_numbers_ends_instead_of_overflowing() {
        let image = UVec2::new(64, 32);
        let far = GridDef {
            cell: UVec2::splat(16),
            offset: UVec2::new(u32::MAX, 0),
            ..Default::default()
        };
        assert!(grid_cells(image, far).is_empty());
        let wide = GridDef {
            cell: UVec2::splat(16),
            padding: UVec2::splat(u32::MAX),
            ..Default::default()
        };
        assert_eq!(grid_cells(image, wide), vec![[0, 0, 16, 16]]);
    }

    #[test]
    fn grid_slicing_makes_rows_and_columns() {
        let cells = grid_cells(UVec2::new(64, 32), grid(16));
        assert_eq!(cells.len(), 8);
        assert_eq!(cells[0], [0, 0, 16, 16]);
        assert_eq!(cells[3], [48, 0, 16, 16]);
        assert_eq!(cells[4], [0, 16, 16, 16]);
        // a cell that sticks out of the image is no frame
        assert_eq!(grid_cells(UVec2::new(70, 40), grid(16)).len(), 8);
        assert!(grid_cells(UVec2::new(64, 32), grid(0)).is_empty());
    }

    #[test]
    fn padding_and_offset_are_respected() {
        let grid = GridDef {
            cell: UVec2::new(10, 10),
            padding: UVec2::new(2, 4),
            offset: UVec2::new(1, 3),
        };
        let cells = grid_cells(UVec2::new(40, 32), grid);
        assert_eq!(
            cells,
            [
                [1, 3, 10, 10],
                [13, 3, 10, 10],
                [25, 3, 10, 10],
                [1, 17, 10, 10],
                [13, 17, 10, 10],
                [25, 17, 10, 10],
            ]
        );
    }

    #[test]
    fn empty_cells_are_skipped() {
        let image = UVec2::new(4, 2);
        let mut pixels = vec![0u8; 4 * 2 * 4];
        // one visible pixel in the second cell
        pixels[(3 * 4 + 3) as usize] = 255;
        let slice = Slice {
            grid: grid(2),
            skip_empty: true,
        };
        assert_eq!(sliced(image, Some(&pixels), slice), [[2, 0, 2, 2]]);
        let all = Slice {
            skip_empty: false,
            ..slice
        };
        assert_eq!(sliced(image, Some(&pixels), all).len(), 2);
    }

    #[test]
    fn reslicing_keeps_matching_frames() {
        let mut def = sheet();
        def.frames[5].name = "jump".into();
        def.frames[5].pivot = Vec2::new(0.5, 0.0);
        def.animations.push(SpriteAnimDef {
            name: "hop".into(),
            frames: vec![5, 1, 7],
            holds: vec![1.0, 2.0, 3.0],
            events: vec![(0, "up".into()), (1, "gone".into()), (2, "down".into())],
            ..Default::default()
        });
        // the lower row only: the frames of the upper one are gone
        let rects: Vec<[u32; 4]> = (0..4).map(|at| [at * 16, 16, 16, 16]).collect();
        reslice(&mut def, &rects, grid(16));
        assert_eq!(def.frames.len(), 4);
        assert_eq!(def.frames[1].name, "jump");
        assert_eq!(def.frames[1].pivot, Vec2::new(0.5, 0.0));
        let hop = &def.animations[0];
        assert_eq!(hop.frames, [1, 3]);
        assert_eq!(hop.holds, [1.0, 3.0]);
        assert_eq!(hop.events, [(0, "up".into()), (1, "down".into())]);
        // no name is used twice
        let mut names: Vec<&str> = def.frames.iter().map(|frame| frame.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4);
    }

    #[test]
    fn selection_order_is_reading_order() {
        let def = sheet();
        assert_eq!(reading_order(&def, &[6, 1, 4, 0, 1, 99]), [0, 1, 4, 6]);
    }

    #[test]
    fn the_strip_keeps_holds_and_events_in_place() {
        let mut animation = SpriteAnimDef {
            frames: vec![0, 1, 2],
            ..Default::default()
        };
        set_hold(&mut animation, 1, 3.0);
        assert_eq!(animation.holds, [1.0, 3.0]);
        set_event(&mut animation, 2, "land");
        swap_places(&mut animation, 1, 2);
        assert_eq!(animation.frames, [0, 2, 1]);
        assert_eq!((hold(&animation, 1), hold(&animation, 2)), (1.0, 3.0));
        assert_eq!(event(&animation, 1), "land");
        remove_place(&mut animation, 0);
        assert_eq!(animation.frames, [2, 1]);
        assert_eq!(event(&animation, 0), "land");
        assert_eq!(hold(&animation, 1), 3.0);
        set_hold(&mut animation, 1, 1.0);
        assert!(animation.holds.is_empty());
    }

    #[test]
    fn frames_are_found_and_drawn_in_whole_pixels() {
        let def = sheet();
        assert_eq!(frame_at(&def, Vec2::new(17.5, 3.0)), Some(1));
        assert_eq!(frame_at(&def, Vec2::new(70.0, 3.0)), None);
        let image = UVec2::new(64, 32);
        let rect = rect_between(Vec2::new(10.4, 20.0), Vec2::new(2.2, 40.0), image);
        assert_eq!(rect, Some([2, 20, 9, 12]));
        assert_eq!(rect_between(Vec2::ONE, Vec2::ONE, image), None);
    }
}
