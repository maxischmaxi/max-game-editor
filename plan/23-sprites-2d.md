# 23 – 2D sprites: sheets and animation

## Goal

2D games (and 2D elements in 3D games: icons, flipbook effects) can use sprite sheets:
slice an image into frames, define named animations, play them from game code, and
draw scalable panels with nine-slice sprites.

## Scope

- Document kind `SpriteSheet` (`sprites/<name>.sheet.ron`): frames + animations.
- `SpriteDef` extended: frame from a sheet, anchor, nine-slice, tiling; new
  `ComponentDef::SpriteAnimator`.
- Runtime module `sprite_anim`.
- Editor: sheet editor (workspace "Sprites") with slicing, animation list, preview.

Not in scope: skeletal 2D animation, texture packing (building atlases from loose
images), Aseprite import (note under "Later"), tile animation in tilemaps, normal-mapped
2D lighting, a 2D state machine graph (the 3D animator graph is not reused; code picks
the animation).

## Current state

- `SpriteDef { image, color, size: Option<Vec2>, flip_x, flip_y, material }`
  (`crates/mge_format/src/entity.rs:107`); the spawner inserts a plain `Sprite` with
  `custom_size` (`crates/mge_runtime/src/spawn.rs:237`). No atlas, no anchor.
- Tilemaps slice a tileset by `tile_size` themselves (`TilemapLayerDef`).
- Inspector: `sprite_ui` at `crates/mge_editor/src/ui/inspector.rs:638`.
- Bevy 0.20: `Sprite { image, texture_atlas: Option<TextureAtlas>, rect, image_mode,
  custom_size, .. }`, `TextureAtlas { layout: Handle<TextureAtlasLayout>, index }`,
  `TextureAtlasLayout::from_grid(tile_size, columns, rows, padding, offset)` and
  `add_texture(URect)`, `SpriteImageMode::{Auto, Scale(..), Sliced(TextureSlicer),
  Tiled { .. }}`, `Anchor(Vec2)` as its own component. No animation built in.
- The custom 2D material path (`SpriteDef::material`) renders through a mesh, not
  `Sprite` – find it in `spawn.rs`/`render.rs` before touching sprites.

## Decisions

1. **A sheet is a document** referencing one image, with frames as pixel rectangles and
   animations as frame lists with per-frame durations. Entities reference
   sheet + frame name/index, so re-slicing does not touch maps.
2. **Own animation player** (~200 lines): a timer stepping `TextureAtlas::index`.
   No third-party crate.
3. **Grid slicing first, free rectangles second**: both stored as rectangles
   (grid slicing just generates them), so the runtime has one code path
   (`TextureAtlasLayout::add_texture`).
4. Sprites with a custom material (`material: Some`) support sheets by passing the
   frame's UV rect to the material – only if the existing 2D material path makes that
   easy (one uniform); otherwise sheets + custom materials are documented as
   unsupported in this version and the inspector says so.

## Data format

### `crates/mge_format/src/sprite_sheet.rs` (new), `DocumentKind::SpriteSheet = 18`

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteSheetDef {
    pub image: AssetRef,
    pub frames: Vec<FrameDef>,
    pub animations: Vec<SpriteAnimDef>,
    /// Remembered grid settings for re-slicing in the editor (kept in exports, tiny).
    pub grid: Option<GridDef>,
    /// Pixels per world unit for sprites using this sheet. Default 100 (Bevy 2D default is 1).
    pub pixels_per_unit: f32,
    /// Nearest-neighbour sampling (pixel art).
    pub pixelated: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameDef {
    pub name: String,               // unique in the sheet, default "frame_<index>"
    pub rect: [u32; 4],             // x, y, width, height in pixels, origin top left
    /// Pivot inside the frame, 0..1 from the bottom left; default (0.5, 0.5).
    pub pivot: Vec2,
    /// Nine-slice borders in pixels: left, right, top, bottom. All 0 = not sliced.
    pub border: [u32; 4],
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GridDef { pub cell: UVec2, pub padding: UVec2, pub offset: UVec2 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteAnimDef {
    pub name: String,
    /// Indices into `frames`.
    pub frames: Vec<u32>,
    /// Frames per second, default 12.
    pub fps: f32,
    /// Per-frame duration multipliers, same length as `frames` or empty (= all 1).
    pub holds: Vec<f32>,
    pub mode: SpriteAnimMode,       // Loop (default) | Once | PingPong
    /// Names fired when a frame starts: (index into `frames`, event name).
    pub events: Vec<(u32, String)>,
}
```

### `SpriteDef` additions (all `#[serde(default)]`, version bump, conventions §3)

```rust
/// Sheet this sprite takes its frame from; `image` is ignored when set.
pub sheet: Option<AssetRef>,
/// Frame name in the sheet.
pub frame: String,
/// Overrides the frame's pivot.
pub anchor: Option<Vec2>,
pub draw: SpriteDraw,          // Normal (default) | Sliced | Tiled { x: bool, y: bool }
```

`size: Option<Vec2>` keeps its meaning; `None` = frame size / `pixels_per_unit`.
`References` for `SpriteDef` reports `sheet`; for `SpriteSheetDef` reports `image`.

### `ComponentDef::SpriteAnimator(SpriteAnimatorDef)` (appended)

```rust
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpriteAnimatorDef { pub animation: String, pub autoplay: bool /* true */, pub speed: f32 /* 1 */, pub random_start: bool }
```

Requires a `Sprite` component with a sheet on the same entity (inspector error row
otherwise).

Sheets are found through references from maps/prefabs (like materials are), and are
additionally listed in `world.documents` so code can use them by name.

## Runtime: `crates/mge_runtime/src/sprite_anim.rs` (new, always compiled)

```rust
/// A loaded sheet.
#[derive(Asset, TypePath, Debug)]
pub struct MgeSpriteSheet { pub def: SpriteSheetDef, pub image: Handle<Image>, pub layout: Handle<TextureAtlasLayout> }
impl MgeSpriteSheet {
    pub fn frame(&self, name: &str) -> Option<usize>;
    pub fn animation(&self, name: &str) -> Option<&SpriteAnimDef>;
}

#[derive(Component, Debug, Clone)]
pub struct SpriteSheet(pub Handle<MgeSpriteSheet>);

/// Plays animations of the entity's sheet.
#[derive(Component, Debug, Clone)]
pub struct SpriteAnimator { pub speed: f32, pub playing: bool, /* current anim, frame, time */ }
impl SpriteAnimator {
    /// Switches animation; does nothing when it already plays (no restart).
    pub fn play(&mut self, animation: &str);
    pub fn replay(&mut self, animation: &str);
    pub fn stop(&mut self);
    pub fn current(&self) -> Option<&str>;
    pub fn frame(&self) -> usize;
    pub fn finished(&self) -> bool;
}

#[derive(EntityEvent, Debug, Clone)] pub struct SpriteAnimFinished { pub entity: Entity, pub animation: String }
#[derive(EntityEvent, Debug, Clone)] pub struct SpriteAnimEvent { pub entity: Entity, pub name: String }

/// Spawns a one-shot flipbook that despawns itself (2D effects).
pub trait SpriteCommands { fn spawn_flipbook(&mut self, sheet: &str, animation: &str, position: Vec3) -> EntityCommands<'_>; }
```

- Loader for `.sheet.ron`/binary: loads the image as a dependency (sampler nearest
  when `pixelated` – via loader settings on the image load; if the same image is also
  loaded elsewhere with other settings, the first load wins: document "pixel art
  sheets own their image"), builds the layout with `TextureAtlasLayout::new_empty(size)`
  + `add_texture(URect)` per frame once the image size is known (the layout needs the
  image size: read it in a system when the image finishes loading, or store the image
  size in `SpriteSheetDef` at save time – **store it**: add `image_size: UVec2`
  written by the editor; simpler and deterministic).
- Spawner (`ComponentDef::Sprite` with `sheet`): `Sprite::from_atlas_image(image,
  TextureAtlas { layout, index })`, `custom_size` = `size` or frame size /
  `pixels_per_unit`, `Anchor` from `anchor` or the frame pivot (convert 0..1 to Bevy's
  −0.5..0.5 range), `image_mode`: `Sliced(TextureSlicer { border: BorderRect from the
  frame's border, .. })` or `Tiled`. Without a sheet the old path stays byte-identical.
- System `animate` (`Update`): advance time by `dt * speed * fps`; frame duration
  = `holds[i] / fps`; on frame change write `sprite.texture_atlas.index`, update
  `custom_size`/`Anchor` when frames differ in size/pivot (only when the sprite's `size`
  is `None`), trigger `SpriteAnimEvent` for events on entered frames (catch up over
  skipped frames, at most one loop per tick), `SpriteAnimFinished` for `Once`.
  Large `dt` must not loop forever: `time %= total` for looping modes.
- Core stepping is a pure function
  `fn advance(anim: &SpriteAnimDef, state: &mut PlayState, dt: f32) -> Stepped { entered: SmallVec<u32>, finished: bool }`
  (use `Vec`, no new dependency) for unit tests.
- `random_start`: start at a pseudo-random time (hash of the `EntityId`) so a field of
  identical sprites does not blink in sync.
- Interfaces (plan 08): `UiWidgetDef::Image` accepts a sheet frame through two
  optional fields `sheet: Option<AssetRef>`, `frame: String` → `ImageNode` with
  `texture_atlas` and `NodeImageMode::Sliced` from the frame's border. This is how
  nine-slice panels and icon sheets reach the UI; add the fields there and in plan
  09's inspector (frame `choice` with thumbnails).
- Tilemaps are untouched.

## Editor

### Plumbing (conventions §5)

`SHEET_EXTENSION = ".sheet.ron"`, `SheetDoc` + undo, browser kind `SpriteSheet` (icon
`theme::icon::GRID_FOUR`, thumbnail = first frame), "New Sprite Sheet" (enabled with
one image selected: creates `sprites/<image name>.sheet.ron` referencing it; one frame
covering the whole image), context menu on an image "Create Sprite Sheet", export
(sheets referenced by maps/prefabs/interfaces + those in `world.documents`), save unit.

### Workspace "Sprites" (`Workspace::Sprites`, conventions §7)

```
+------------------+--------------------------------+------------------+
| Frames           | Sheet (image canvas)           | Frame / Anim     |
| (thumbnails)     |                                | properties       |
+------------------+                                +------------------+
| Animations       |                                | Preview          |
+------------------+--------------------------------+------------------+
      18 %                      57 %                       25 %
```

Tabs: `SpriteFrames`, `SpriteAnims`, `SpriteCanvas`, `SpriteProps`, `SpritePreview`.
`staging()` true (no scene). The canvas is pure egui painting of the image texture
(register the image with egui the way thumbnails are shown in the asset browser), so
this workspace needs no 3D viewport.

- **Canvas**: zoom (wheel, towards the cursor) and pan (middle drag / Space+drag –
  match the camera settings used elsewhere), checker background, nearest filtering
  when zoom > 2×. Frame rectangles drawn as 1 px `theme::BORDER` outlines, selected in
  `theme::ACCENT` with name label; pivot as a small cross; nine-slice borders as dashed
  lines when any border ≠ 0. Toolbar: `segmented` tool Select / Draw frame / Pivot /
  Borders; zoom readout; `icon_button` fit; button "Slice grid…".
  - Select: click selects a frame (Shift adds), drag inside moves, drag on edge/corner
    handles resizes; arrow keys nudge 1 px; Delete removes (animations referencing it
    drop the entry – confirm when used).
  - Draw frame: drag a rectangle → new frame. Snapped to whole pixels always.
  - Pivot: click sets the selected frames' pivot; Shift snaps to the 9 anchor
    positions.
  - Borders: drag the four dashed lines.
  - **Slice grid…** opens a popup anchored to the button (not a window): cell size,
    padding, offset, "skip empty cells" (cells whose alpha is 0 everywhere – needs the
    decoded image; the `image` crate is already an editor dependency), preview of the
    grid over the canvas while the popup is open, buttons "Slice" / "Cancel". Slicing
    replaces all frames after a confirm when frames exist, keeping names/pivots/borders
    of frames whose rect is unchanged.
- **Frames panel**: thumbnail grid (48 px, pixelated per sheet setting) with names
  below; click selects (synced with the canvas); F2 renames; drag frames onto the
  animation strip.
- **Animations panel**: `theme::list_row` per animation (name, frame count, fps); plus
  button; context menu Rename / Duplicate / Delete. Below the list, for the selected
  animation, the **frame strip**: horizontal row of thumbnails in order; drag to
  reorder; drop from the frames panel to insert; Delete removes; a small number under
  each = hold multiplier (drag to change); an event marker (flag icon) on frames with
  events (context menu "Add event…" asks for the name).
  Button "From selection" creates an animation from the frames selected in the canvas
  (reading order: top to bottom, left to right).
- **Properties** (`SpriteProps`): sheet section (image `pick`, pixels per unit,
  pixelated switch); frame section for the selection (name, rect four int drags, pivot
  `vec2` + 3×3 anchor button grid, borders four int drags); animation section (name,
  fps, mode `segmented`, events list).
- **Preview**: plays the selected animation at real speed on a checker background,
  with play/pause, frame step buttons, speed `segmented` 0.25× 0.5× 1×, a pivot cross,
  and for sliced frames a resizable preview rect (drag its corner) showing the
  nine-slice result. Pure egui painting using frame UVs (nine-slice preview: draw the
  9 quads by hand).

### Inspector changes

`sprite_ui`: a `segmented` source Image / Sheet; Sheet shows sheet `pick` + frame
`choice` (thumbnails in the popup rows), anchor override (toggle + `vec2`), draw mode
`segmented` Normal / Sliced / Tiled (+ x/y switches), "Edit sheet" button
(`Wish::OpenSheet`). `sprite_animator_ui`: animation `choice` (from the sheet),
autoplay, speed, random start, and a play toggle that previews in the viewport.
Dropping a sheet from the asset browser into a 2D viewport creates a sprite entity
using its first frame (and an animator when the sheet has animations).

## Steps

1. Format (`SpriteSheetDef`, `SpriteDef` fields, animator) + version bump + tests.
2. Runtime loader + layout + spawner path; example
   `crates/mge_runtime/examples/sprites.rs` with a generated sheet image.
3. `advance` + animator system + events + tests. 4. Anchor, nine-slice, tiled.
5. Editor plumbing + inspector. 6. Workspace: canvas with select/draw/move/resize.
7. Grid slicing popup. 8. Animations panel + strip + preview. 9. Pivot and border
   tools, nine-slice preview. 10. Interface image frames (plan 08/09 fields).
11. 2D template `Sample2d` gets an animated sprite.

## Tests

- format: `sheets_round_trip`, `old_sprites_still_load` (RON without the new fields),
  `sprites_report_their_sheet`.
- runtime pure: `frames_advance_with_time`, `holds_stretch_a_frame`,
  `once_stops_on_the_last_frame`, `ping_pong_does_not_repeat_the_ends`,
  `a_long_step_does_not_spin`, `events_fire_for_skipped_frames`,
  `pivots_convert_to_anchors`; headless: `a_sheet_sprite_gets_an_atlas`,
  `play_does_not_restart_the_same_animation`, `finished_is_reported_once`.
- editor pure: `grid_slicing_makes_rows_and_columns`, `padding_and_offset_are_respected`,
  `empty_cells_are_skipped`, `reslicing_keeps_matching_frames`,
  `removing_a_frame_fixes_animation_indices`, `selection_order_is_reading_order`,
  id tests for the five panels.

## Done when

- A 4×4 character sheet is sliced in two clicks, gets "idle" and "walk" animations,
  and plays on a sprite in a 2D map; game code switches with `animator.play("walk")`.
- A nine-slice frame scales as a panel in a map sprite and in an interface.
- Existing projects with plain sprites load and look unchanged.

## Later

Aseprite JSON import (frames + tags → animations); atlas packing of loose images;
animated tiles; per-frame collision boxes.

## Pitfalls

- Texture bleeding between frames at non-integer zoom: recommend 1–2 px padding in
  sheets; nearest sampling for pixel art.
- Frame rects use a top-left origin (image space), pivots a bottom-left origin
  (world space is Y-up). Convert in exactly one function with a test.
- `TextureAtlasLayout` is built from the stored `image_size`; when the image file is
  replaced by one of another size the rects are wrong – the editor compares on load
  and shows a warning row with "re-slice".
- Changing `custom_size` every frame for sheets with equal frame sizes is wasted work;
  compare before writing (change detection triggers sprite re-extraction).
- Appending fields to `SpriteDef` changes the binary layout: bump `FORMAT_VERSION` and
  the oldest-binary constant of the documents that embed entities (maps, prefabs).
