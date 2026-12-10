//! Brushes that shape the terrain of the open map, and heightmap files.

use std::{
    f32::consts::TAU,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
};

use bevy::{input::mouse::AccumulatedMouseScroll, prelude::*, window::PrimaryWindow};
use mge_format::{AssetRef, TerrainDef};
use mge_runtime::terrain::{
    Brush, BrushEdit, GenerateSettings, Rng, TerrainDraft, TerrainField,
    brush::{apply, ramp},
    generate,
};

use crate::{
    camera::{ViewportCamera, wheel_steps},
    jobs::Job,
    state::Editor,
    workspace::Workspace,
};

/// How far away the ground can be reached.
const REACH: f32 = 8000.0;
/// Keeps the cursor from sinking into the ground.
const CURSOR_LIFT: f32 = 0.12;
const CURSOR_SEGMENTS: usize = 64;
const CURSOR_COLOR: Color = Color::srgb(1.0, 0.75, 0.2);
const CORE_COLOR: Color = Color::srgba(1.0, 0.75, 0.2, 0.35);
pub const MIN_RADIUS: f32 = 0.5;
pub const MAX_RADIUS: f32 = 256.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tool {
    #[default]
    Raise,
    Lower,
    Smooth,
    Flatten,
    Ramp,
    Noise,
    Erode,
    Paint,
    Hole,
    Fill,
    Scatter,
    Erase,
}

impl Tool {
    pub const ALL: [Tool; 12] = [
        Tool::Raise,
        Tool::Lower,
        Tool::Smooth,
        Tool::Flatten,
        Tool::Ramp,
        Tool::Noise,
        Tool::Erode,
        Tool::Paint,
        Tool::Hole,
        Tool::Fill,
        Tool::Scatter,
        Tool::Erase,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Raise => "Raise",
            Tool::Lower => "Lower",
            Tool::Smooth => "Smooth",
            Tool::Flatten => "Flatten",
            Tool::Ramp => "Ramp",
            Tool::Noise => "Noise",
            Tool::Erode => "Erode",
            Tool::Paint => "Paint",
            Tool::Hole => "Hole",
            Tool::Fill => "Fill hole",
            Tool::Scatter => "Scatter",
            Tool::Erase => "Erase",
        }
    }

    /// What a stroke does, and what it does while control is held.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Raise => "Drag to raise the ground. Ctrl lowers it.",
            Tool::Lower => "Drag to lower the ground. Ctrl raises it.",
            Tool::Smooth => "Drag to even out bumps.",
            Tool::Flatten => "Drag to pull the ground to the height where the stroke began.",
            Tool::Ramp => "Drag from one point to another to connect them with a slope.",
            Tool::Noise => "Drag to roughen the ground. Ctrl digs instead.",
            Tool::Erode => "Drag to let steep slopes slide down.",
            Tool::Paint => "Drag to paint the selected layer. Ctrl removes it.",
            Tool::Hole => "Drag to cut holes. Ctrl closes them.",
            Tool::Fill => "Drag to close holes. Ctrl cuts them.",
            Tool::Scatter => "Drag to place the selected object. Ctrl removes it.",
            Tool::Erase => "Drag to remove placed objects of every kind.",
        }
    }

    pub fn icon(self) -> &'static str {
        use crate::theme::icon;
        match self {
            Tool::Raise => icon::ARROW_FAT_UP,
            Tool::Lower => icon::ARROW_FAT_DOWN,
            Tool::Smooth => icon::WAVES,
            Tool::Flatten => icon::EQUALS,
            Tool::Ramp => icon::STAIRS,
            Tool::Noise => icon::GRAINS,
            Tool::Erode => icon::WIND,
            Tool::Paint => icon::PAINT_BRUSH,
            Tool::Hole => icon::CIRCLE_DASHED,
            Tool::Fill => icon::PAINT_BUCKET,
            Tool::Scatter => icon::TREE_EVERGREEN,
            Tool::Erase => icon::ERASER,
        }
    }

    /// Tools of one group sit together in the tool strip.
    pub fn group(self) -> u8 {
        match self {
            Tool::Paint | Tool::Hole | Tool::Fill => 1,
            Tool::Scatter | Tool::Erase => 2,
            _ => 0,
        }
    }

    /// Whether strokes outside the terrain add tiles to it.
    fn grows(self) -> bool {
        matches!(
            self,
            Tool::Raise | Tool::Lower | Tool::Flatten | Tool::Ramp | Tool::Noise
        )
    }
}

/// A heightmap file to read or write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightmapIo {
    Import,
    Export,
}

/// Everything the terraform workspace remembers while the editor runs.
#[derive(Debug, Clone)]
pub struct Terraform {
    pub tool: Tool,
    pub brush: Brush,
    /// Layer the paint tool uses.
    pub layer: u8,
    /// Object kind the scatter tool uses.
    pub scatter_kind: u16,
    /// Ground cover shown in the layers panel.
    pub cover: u16,
    /// Objects per 100 square units.
    pub density: f32,
    /// Size of the bumps of the noise tool.
    pub noise_scale: f32,
    /// Steepest slope in degrees the erode tool leaves alone.
    pub talus: f32,
    pub generate: GenerateSettings,
    /// Sizes a new terrain is created with.
    pub new_terrain: TerrainDef,
    /// Heights black and white of a heightmap stand for.
    pub height_low: f32,
    pub height_high: f32,
    pub heightmap_requested: Option<HeightmapIo>,
    /// Where the brush touches the ground.
    pub cursor: Option<Vec3>,
}

impl Default for Terraform {
    fn default() -> Self {
        Self {
            tool: Tool::default(),
            brush: Brush::default(),
            layer: 0,
            scatter_kind: 0,
            cover: 0,
            density: 4.0,
            noise_scale: 12.0,
            talus: 35.0,
            generate: GenerateSettings::default(),
            new_terrain: TerrainDef::default(),
            height_low: 0.0,
            height_high: 100.0,
            heightmap_requested: None,
            cursor: None,
        }
    }
}

impl Terraform {
    /// The change a stroke of the current tool makes.
    fn edit(&self, terrain: &TerrainDef, invert: bool, stroke: &Stroke) -> Option<BrushEdit> {
        let sign = if invert { -1.0 } else { 1.0 };
        Some(match self.tool {
            Tool::Raise => BrushEdit::Raise { direction: sign },
            Tool::Lower => BrushEdit::Raise { direction: -sign },
            Tool::Smooth => BrushEdit::Smooth,
            Tool::Flatten => BrushEdit::Flatten {
                height: stroke.height,
            },
            Tool::Noise if invert => BrushEdit::Raise { direction: -1.0 },
            Tool::Noise => BrushEdit::Noise {
                scale: self.noise_scale,
                seed: stroke.seed,
            },
            Tool::Erode => BrushEdit::Erode {
                talus: self.talus.to_radians(),
            },
            Tool::Paint => {
                let layers = terrain.layers.len().max(1);
                if usize::from(self.layer) >= layers {
                    return None;
                }
                BrushEdit::Paint {
                    layer: self.layer,
                    erase: invert,
                }
            }
            Tool::Hole => BrushEdit::Hole { open: !invert },
            Tool::Fill => BrushEdit::Hole { open: invert },
            Tool::Scatter if invert => BrushEdit::Unscatter {
                kind: Some(self.scatter_kind),
            },
            Tool::Scatter => {
                let kind = terrain.scatter.get(usize::from(self.scatter_kind))?;
                BrushEdit::Scatter {
                    kind: self.scatter_kind,
                    density: self.density,
                    scale: (kind.scale_min, kind.scale_max),
                    random_yaw: kind.random_yaw,
                }
            }
            Tool::Erase => BrushEdit::Unscatter { kind: None },
            Tool::Ramp => return None,
        })
    }
}

/// The stroke that is being drawn.
struct Stroke {
    active: bool,
    /// Where it began.
    from: Vec3,
    /// Last point on the ground.
    last: Vec3,
    /// Ground height where it began.
    height: f32,
    seed: u32,
    rng: u64,
    /// Height the cursor falls back to next to the terrain.
    ground: f32,
    /// Time the brush has not been applied for yet.
    pending: f32,
}

impl Default for Stroke {
    fn default() -> Self {
        Self {
            active: false,
            from: Vec3::ZERO,
            last: Vec3::ZERO,
            height: 0.0,
            seed: 0,
            rng: 0x5eed,
            ground: 0.0,
            pending: 0.0,
        }
    }
}

/// Result of the file dialog that is currently open.
#[derive(Resource, Default)]
struct HeightmapDialog(Option<(HeightmapIo, Mutex<Receiver<Option<PathBuf>>>)>);

pub fn plugin(app: &mut App) {
    app.init_resource::<HeightmapDialog>().add_systems(
        Update,
        (
            brush_wheel,
            stroke,
            heightmap_dialog,
            heightmap_work,
            generating,
        ),
    );
}

/// A landscape a thread is working out.
pub struct Generating {
    /// The heights, `None` when it was stopped.
    job: Job<Option<Vec<f32>>>,
    settings: GenerateSettings,
    /// The map it was started on.
    map: AssetRef,
}

impl Generating {
    pub fn start(editor: &Editor) -> Option<Self> {
        let terrain = editor.terrain()?;
        let settings = editor.terraform.generate;
        let cells = terrain.cells;
        let cell = terrain.tile_size / cells.max(1) as f32;
        let soon = crate::jobs::Priority::Soon;
        let job = Job::pooled("Generating the terrain", soon, move |context| {
            let progress = |share: f32| context.progress().set(share);
            let heights = generate::heights(&settings, cells, cell, &progress, context.cancel());
            Ok(heights)
        })
        .stoppable();
        Some(Self {
            job,
            settings,
            map: editor.map().path.clone(),
        })
    }

    pub fn fraction(&self) -> f32 {
        self.job.progress().fraction()
    }

    pub fn cancel(&self) {
        self.job.cancel();
    }
}

/// Puts a generated landscape on the terrain once it is worked out.
fn generating(mut editor: ResMut<Editor>) {
    let Some(result) = editor.generating.as_ref().and_then(|made| made.job.poll()) else {
        return;
    };
    let Some(made) = editor.generating.take() else {
        return;
    };
    let heights = match result {
        Ok(Some(heights)) => heights,
        Ok(None) => {
            editor.status = "Stopped generating the terrain".to_owned();
            return;
        }
        Err(error) => {
            editor.status = format!("could not generate the terrain: {error}");
            return;
        }
    };
    if editor.map().path != made.map || editor.terrain().is_none() {
        editor.status = "The terrain is gone, nothing was generated".to_owned();
        return;
    }
    let mut fits = false;
    editor.edit_terrain(|field| fits = generate::apply(field, &made.settings, &heights));
    editor.status = if fits {
        "Generated the terrain".to_owned()
    } else {
        "The terrain changed its size, nothing was generated".to_owned()
    };
    editor.terraform.cursor = None;
    editor.focus_requested = true;
}

/// Ctrl, shift or alt with the wheel change radius, strength or hardness.
fn brush_wheel(
    mut editor: ResMut<Editor>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    scroll: Res<AccumulatedMouseScroll>,
) {
    let steps = wheel_steps(&scroll);
    if steps == 0.0
        || !editor.terraforming()
        || !editor.viewport_hovered
        || mouse.pressed(MouseButton::Right)
        || editor.terrain().is_none()
    {
        return;
    }
    let brush = editor.terraform.brush;
    if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        let radius = (brush.radius * 1.1f32.powf(steps)).clamp(MIN_RADIUS, MAX_RADIUS);
        editor.terraform.brush.radius = radius;
        let fraction = (radius / MIN_RADIUS).ln() / (MAX_RADIUS / MIN_RADIUS).ln();
        editor.show_hud("Radius", format!("{radius:.1}"), fraction);
    } else if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        let strength = (brush.strength + steps * 0.05).clamp(0.01, 1.0);
        editor.terraform.brush.strength = strength;
        editor.show_hud("Strength", format!("{:.0} %", strength * 100.0), strength);
    } else if keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]) {
        let hardness = (brush.hardness + steps * 0.05).clamp(0.0, 1.0);
        editor.terraform.brush.hardness = hardness;
        editor.show_hud("Hardness", format!("{:.0} %", hardness * 100.0), hardness);
    }
}

/// Seconds between two steps of a held brush.
const BRUSH_STEP: f32 = 1.0 / 30.0;

fn stroke(
    mut editor: ResMut<Editor>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform), With<ViewportCamera>>,
    mut state: Local<Stroke>,
    mut draft: ResMut<TerrainDraft>,
    mut gizmos: Gizmos,
) {
    let editor = &mut *editor;
    let Some(terrain) = editor
        .terrain()
        .filter(|_| editor.workspace == Workspace::Terraform && editor.terrain_allowed())
        // the brush rests while a landscape is worked out, it would be written over
        .filter(|_| editor.generating.is_none() && editor.heightmap.is_none())
        .cloned()
    else {
        if state.active {
            state.active = false;
            draft.0 = false;
            editor.end_stroke();
        }
        editor.terraform.cursor = None;
        return;
    };
    let (camera, camera_transform) = *camera;
    let ray = window
        .cursor_position()
        .filter(|_| editor.viewport_hovered || state.active)
        .and_then(|cursor| camera.viewport_to_world(camera_transform, cursor).ok());
    let on_ground = ray.and_then(|ray| editor.field().raycast(ray.origin, *ray.direction, REACH));
    if let Some(point) = on_ground {
        state.ground = point.y;
    }
    // next to the terrain the brush slides on a level plane
    let hit = on_ground.or_else(|| {
        let ray = ray?;
        let plane = InfinitePlane3d::new(Vec3::Y);
        let distance = ray.intersect_plane(Vec3::Y * state.ground, plane)?;
        (distance < REACH).then(|| ray.get_point(distance))
    });
    editor.terraform.cursor = hit;
    let tool = editor.terraform.tool;
    let brush = editor.terraform.brush;

    if mouse.just_pressed(MouseButton::Left)
        && editor.viewport_hovered
        && let Some(point) = hit
    {
        state.active = true;
        draft.0 = true;
        state.from = point;
        state.last = point;
        state.height = point.y;
        state.seed = state.seed.wrapping_add(1);
        state.pending = BRUSH_STEP;
        editor.begin_stroke();
    }
    if state.active {
        if let Some(point) = hit {
            state.last = point;
        }
        if !mouse.pressed(MouseButton::Left) {
            if tool == Tool::Ramp && state.from.xz().distance(state.last.xz()) > 0.01 {
                let (from, to) = (state.from, state.last);
                let field = editor.field_mut();
                field.ensure_under(from.xz(), brush.radius);
                field.ensure_under(to.xz(), brush.radius);
                ramp(field, brush, from, to);
            }
            state.active = false;
            draft.0 = false;
            editor.end_stroke();
        } else if let Some(point) = hit
            && {
                // every step rebuilds the touched tiles, so not on every frame
                state.pending += time.delta_secs();
                state.pending >= BRUSH_STEP
            }
        {
            let elapsed = std::mem::take(&mut state.pending).min(0.25);
            let invert = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
            if let Some(edit) = editor.terraform.edit(&terrain, invert, &state) {
                let mut rng = Rng(state.rng);
                let field = editor.field_mut();
                if tool.grows() {
                    field.ensure_under(point.xz(), brush.radius);
                }
                apply(field, edit, brush, point.xz(), elapsed, &mut rng);
                state.rng = rng.0;
            }
        }
    }

    let Some(center) = hit else {
        return;
    };
    let field = editor.field();
    ring(&mut gizmos, field, center, brush.radius, CURSOR_COLOR);
    if brush.hardness > 0.02 && brush.hardness < 0.98 {
        let core = brush.radius * brush.hardness;
        ring(&mut gizmos, field, center, core, CORE_COLOR);
    }
    if state.active && tool == Tool::Ramp {
        let lift = Vec3::Y * CURSOR_LIFT;
        gizmos.line(state.from + lift, center + lift, CURSOR_COLOR);
        ring(&mut gizmos, field, state.from, brush.radius, CORE_COLOR);
    }
}

/// Circle that follows the ground.
fn ring(gizmos: &mut Gizmos, field: &TerrainField, center: Vec3, radius: f32, color: Color) {
    let points = (0..=CURSOR_SEGMENTS).map(|step| {
        let angle = step as f32 / CURSOR_SEGMENTS as f32 * TAU;
        let position = center.xz() + Vec2::from_angle(angle) * radius;
        let height = field.height_at(position).unwrap_or(center.y);
        Vec3::new(position.x, height + CURSOR_LIFT, position.y)
    });
    gizmos.linestrip(points, color);
}

/// Grayscale picture with 16 bits per pixel.
#[derive(Debug, Clone, PartialEq)]
pub struct Heightmap {
    pub width: u32,
    pub height: u32,
    pub values: Vec<u16>,
}

impl Heightmap {
    /// Reads a png, or raw 16 bit values of a square picture.
    pub fn read(path: &Path) -> Result<Self, String> {
        if is_raw(path) {
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            let side = ((bytes.len() / 2) as f64).sqrt() as u32;
            if side < 2 || (side * side * 2) as usize != bytes.len() {
                return Err("raw heightmaps have to be square with 16 bits per pixel".into());
            }
            let values = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            return Ok(Self {
                width: side,
                height: side,
                values,
            });
        }
        let picture = image::open(path)
            .map_err(|error| error.to_string())?
            .into_luma16();
        if picture.width() < 2 || picture.height() < 2 {
            return Err("the heightmap is too small".into());
        }
        Ok(Self {
            width: picture.width(),
            height: picture.height(),
            values: picture.into_raw(),
        })
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        if is_raw(path) {
            let bytes: Vec<u8> = self
                .values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect();
            return std::fs::write(path, bytes).map_err(|error| error.to_string());
        }
        let picture: image::ImageBuffer<image::Luma<u16>, Vec<u16>> =
            image::ImageBuffer::from_raw(self.width, self.height, self.values.clone())
                .ok_or("the heightmap does not match its size")?;
        picture.save(path).map_err(|error| error.to_string())
    }

    /// Value between pixels, with `u` and `v` from 0 to 1.
    fn sample(&self, u: f32, v: f32) -> f32 {
        let x = u.clamp(0.0, 1.0) * (self.width - 1) as f32;
        let y = v.clamp(0.0, 1.0) * (self.height - 1) as f32;
        let (x0, y0) = (x.floor() as u32, y.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |x: u32, y: u32| f32::from(self.values[(x + y * self.width) as usize]);
        let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
        let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
        (top * (1.0 - fy) + bottom * fy) / f32::from(u16::MAX)
    }
}

fn is_raw(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("r16") || extension.eq_ignore_ascii_case("raw")
        })
}

/// First and last sample of the area the tiles cover.
fn sample_bounds(field: &TerrainField) -> Option<(IVec2, IVec2)> {
    let coords = field.coords();
    let min = coords.iter().copied().reduce(IVec2::min)?;
    let max = coords.iter().copied().reduce(IVec2::max)?;
    let cells = field.cells as i32;
    Some((min * cells, (max + 1) * cells))
}

/// Picture of the whole terrain and the heights black and white stand for.
pub fn to_heightmap(field: &TerrainField) -> Option<(Heightmap, f32, f32)> {
    let (min, max) = sample_bounds(field)?;
    picture_of(&field.window(min, max))
}

/// Picture of copied heights, apart from the field so a thread can make it.
fn picture_of(window: &mge_runtime::terrain::field::Window) -> Option<(Heightmap, f32, f32)> {
    let present = || {
        window
            .heights
            .iter()
            .zip(&window.present)
            .filter(|(_, present)| **present)
            .map(|(height, _)| *height)
    };
    let low = present().reduce(f32::min)?;
    let high = present().reduce(f32::max)?;
    let range = (high - low).max(f32::EPSILON);
    let values = window
        .heights
        .iter()
        .zip(&window.present)
        .map(|(height, present)| {
            let level = if *present {
                (height - low) / range
            } else {
                0.0
            };
            (level * f32::from(u16::MAX)).round() as u16
        })
        .collect();
    let map = Heightmap {
        width: window.size.x as u32,
        height: window.size.y as u32,
        values,
    };
    Some((map, low, high))
}

/// Stretches a heightmap over all tiles of the terrain.
pub fn apply_heightmap(field: &mut TerrainField, map: &Heightmap, low: f32, high: f32) {
    let Some((min, max)) = sample_bounds(field) else {
        return;
    };
    let heights = stretched(map, max - min + 1, low, high);
    put_heights(field, &heights);
}

/// The heights a heightmap gives an area of `size` samples.
fn stretched(map: &Heightmap, size: IVec2, low: f32, high: f32) -> Vec<f32> {
    let span = (size - 1).max(IVec2::ONE).as_vec2();
    let mut heights = Vec::with_capacity((size.x * size.y).max(0) as usize);
    for z in 0..size.y {
        for x in 0..size.x {
            let level = map.sample(x as f32 / span.x, z as f32 / span.y);
            heights.push(low + level * (high - low));
        }
    }
    heights
}

/// Writes heights over all tiles, `false` when they are for another size.
fn put_heights(field: &mut TerrainField, heights: &[f32]) -> bool {
    let Some((min, max)) = sample_bounds(field) else {
        return false;
    };
    let mut window = field.window(min, max);
    if window.heights.len() != heights.len() {
        return false;
    }
    window.heights.copy_from_slice(heights);
    field.write(&window);
    true
}

/// A heightmap a thread reads or writes.
pub enum HeightmapWork {
    /// The heights for the area the terrain had when the file was picked.
    Import(Job<Vec<f32>>, String),
    /// The heights black and white stand for in the written file.
    Export(Job<(f32, f32)>, String),
}

fn heightmap_dialog(mut editor: ResMut<Editor>, mut dialog: ResMut<HeightmapDialog>) {
    if let Some(io) = editor.terraform.heightmap_requested.take()
        && dialog.0.is_none()
        && editor.heightmap.is_none()
    {
        let (sender, receiver) = channel();
        // the dialog blocks, keep it off the main thread
        std::thread::spawn(move || {
            let files = rfd::FileDialog::new()
                .add_filter("Heightmap", &["png", "r16", "raw"])
                .set_title(match io {
                    HeightmapIo::Import => "Import heightmap",
                    HeightmapIo::Export => "Export heightmap",
                });
            let picked = match io {
                HeightmapIo::Import => files.pick_file(),
                HeightmapIo::Export => files.set_file_name("heightmap.png").save_file(),
            };
            let _ = sender.send(picked);
        });
        dialog.0 = Some((io, Mutex::new(receiver)));
    }
    let Some((io, receiver)) = &dialog.0 else {
        return;
    };
    let result = match receiver.lock() {
        Ok(receiver) => receiver.try_recv(),
        Err(_) => Err(TryRecvError::Disconnected),
    };
    let io = *io;
    let path = match result {
        Err(TryRecvError::Empty) => return,
        Ok(Some(path)) => path,
        _ => {
            dialog.0 = None;
            return;
        }
    };
    dialog.0 = None;
    let editor = &mut *editor;
    if editor.terrain().is_none() {
        return;
    }
    let name = path.display().to_string();
    let Some((min, max)) = sample_bounds(editor.field()) else {
        editor.status = "Error: the terrain has no tiles".to_owned();
        return;
    };
    editor.heightmap = Some(match io {
        HeightmapIo::Import => {
            let (low, high) = (editor.terraform.height_low, editor.terraform.height_high);
            let size = max - min + 1;
            let job = Job::pooled(
                "Importing the heightmap",
                crate::jobs::Priority::Soon,
                move |_| {
                    let map = Heightmap::read(&path)?;
                    Ok(stretched(&map, size, low, high))
                },
            );
            HeightmapWork::Import(job, name)
        }
        HeightmapIo::Export => {
            // without an extension the picture type is unknown
            let path = if path.extension().is_none() {
                path.with_extension("png")
            } else {
                path
            };
            // the heights are copied here, making the picture is what takes long
            let window = editor.field().window(min, max);
            let job = Job::pooled(
                "Exporting the heightmap",
                crate::jobs::Priority::Soon,
                move |_| {
                    let (map, low, high) = picture_of(&window).ok_or("the terrain has no tiles")?;
                    map.write(&path)?;
                    Ok((low, high))
                },
            );
            HeightmapWork::Export(job, name)
        }
    });
}

/// What a heightmap thread came back with.
enum HeightmapDone {
    Import(Result<Vec<f32>, String>, String),
    Export(Result<(f32, f32), String>, String),
}

/// Picks up a heightmap once its thread is through.
fn heightmap_work(mut editor: ResMut<Editor>) {
    let editor = &mut *editor;
    let done = match &editor.heightmap {
        None => return,
        Some(HeightmapWork::Import(job, name)) => match job.poll() {
            Some(result) => HeightmapDone::Import(result, name.clone()),
            None => return,
        },
        Some(HeightmapWork::Export(job, name)) => match job.poll() {
            Some(result) => HeightmapDone::Export(result, name.clone()),
            None => return,
        },
    };
    editor.heightmap = None;
    editor.status = match done {
        HeightmapDone::Import(Ok(_), _) if editor.terrain().is_none() => {
            "The terrain is gone, nothing was imported".to_owned()
        }
        HeightmapDone::Import(Ok(heights), name) => {
            let mut fits = false;
            editor.edit_terrain(|field| fits = put_heights(field, &heights));
            if fits {
                format!("Imported heightmap {name}")
            } else {
                "The terrain changed its size, nothing was imported".to_owned()
            }
        }
        HeightmapDone::Import(Err(error), name) => {
            format!("Error: could not read {name}: {error}")
        }
        HeightmapDone::Export(Ok((low, high)), name) => {
            // importing the file again gives the same terrain
            editor.terraform.height_low = low;
            editor.terraform.height_high = high;
            format!("Exported heightmap {name}, heights {low:.2} to {high:.2}")
        }
        HeightmapDone::Export(Err(error), name) => {
            format!("Error: could not write {name}: {error}")
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_runtime::terrain::{Landscape, generate::generate};

    fn hills() -> TerrainField {
        let mut field = TerrainField::new(&TerrainDef {
            tile_size: 16.0,
            cells: 8,
            ..default()
        });
        let settings = GenerateSettings {
            landscape: Landscape::Hills,
            tiles: IVec2::new(2, 1),
            erosion: 0,
            ..default()
        };
        generate(&mut field, &settings);
        field
    }

    #[test]
    fn heightmaps_survive_both_file_types() {
        let field = hills();
        let (map, low, high) = to_heightmap(&field).unwrap();
        assert_eq!((map.width, map.height), (17, 9));
        assert!(high > low);
        let folder = std::env::temp_dir();
        let png = folder.join(format!("mge_heightmap_{}.png", std::process::id()));
        map.write(&png).unwrap();
        assert_eq!(Heightmap::read(&png).unwrap(), map);
        let _ = std::fs::remove_file(png);

        // raw files carry no size, so they have to be square
        let square = Heightmap {
            width: 3,
            height: 3,
            values: (0..9).map(|value| value * 7000).collect(),
        };
        let raw = folder.join(format!("mge_heightmap_{}.r16", std::process::id()));
        square.write(&raw).unwrap();
        assert_eq!(Heightmap::read(&raw).unwrap(), square);
        let _ = std::fs::remove_file(raw);
    }

    #[test]
    fn an_exported_heightmap_brings_the_terrain_back() {
        let field = hills();
        let (map, low, high) = to_heightmap(&field).unwrap();
        let mut flat = field.clone();
        let coords = flat.coords();
        for coord in coords {
            flat.tile_mut(coord).unwrap().heights.fill(0.0);
        }
        apply_heightmap(&mut flat, &map, low, high);
        let step = (high - low) / f32::from(u16::MAX);
        let (min, max) = sample_bounds(&field).unwrap();
        for z in min.y..=max.y {
            for x in min.x..=max.x {
                let sample = IVec2::new(x, z);
                let (before, after) = (field.height(sample), flat.height(sample));
                assert!(
                    (before.unwrap() - after.unwrap()).abs() <= step,
                    "{sample}: {before:?} became {after:?}"
                );
            }
        }
    }
}
