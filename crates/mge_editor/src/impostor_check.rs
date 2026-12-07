//! `mge_editor --check-impostors <folder>`: bakes impostors of models made in
//! code, draws each model and its impostor from the same views and writes
//! the pictures with what differs between them. Nothing opens a window.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use bevy::{
    app::{AppExit, ScheduleRunnerPlugin},
    asset::RenderAssetUsages,
    camera::{
        ImageRenderTarget, RenderTarget, ScalingMode,
        visibility::{NoFrustumCulling, RenderLayers},
    },
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    gltf::GltfAssetLabel,
    pbr::{ExtendedMaterial, MaterialPlugin},
    prelude::*,
    render::{
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    shader::Shader,
    window::ExitCondition,
    winit::WinitPlugin,
    world_serialization::{WorldAssetRoot, WorldInstanceReady},
};
use image::{Rgba, RgbaImage};
use mge_format::MaterialDef;
use mge_lod::impostor::Recipe;
use mge_runtime::{MgeMaterial, MgeShaderExt, MgeShaderMaterial};

use crate::impostor::{Bake, Baked, Shape, bake_plugin, even_light};

/// Side of the pictures of a view.
const SHOT: u32 = 256;
/// Side of one card of the baked impostors.
const CARD: u32 = 256;
/// Layer of the models and of their impostors.
const MODEL_LAYER: usize = 1;
const IMPOSTOR_LAYER: usize = 2;
/// Frames and seconds both have to pass before the pictures are taken:
/// shaders compile while frames go by.
const SETTLE_FRAMES: u32 = 30;
const SETTLE: Duration = Duration::from_millis(1500);
/// A case that takes longer than this has failed.
const PATIENCE: Duration = Duration::from_secs(90);

/// Mean error per channel a pair may have, of 255.
pub const MEAN_LIMIT: f32 = 12.0;
/// How much the covered area may differ, as a share of the model's.
pub const COVERAGE_LIMIT: f32 = 0.06;
/// How far a colour may be from the expected one, of 255.
const COLOR_LIMIT: i32 = 6;

/// What two pictures of the same size differ by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Mean absolute error of red, green and blue, of 255.
    pub mean: [f32; 3],
    /// Share of the pixels with an error above 32 in a channel.
    pub far_off: f32,
    /// Share of the pixels each picture covers.
    pub coverage: [f32; 2],
}

impl Metrics {
    /// The difference of the covered areas, as a share of the first one's.
    pub fn coverage_gap(&self) -> f32 {
        let [a, b] = self.coverage;
        (a - b).abs() / a.max(1e-6)
    }

    pub fn passes(&self) -> bool {
        self.mean.iter().all(|mean| *mean <= MEAN_LIMIT) && self.coverage_gap() <= COVERAGE_LIMIT
    }
}

/// A pixel over black, what is not covered counts as black.
fn over_black(pixel: &Rgba<u8>) -> [f32; 3] {
    let alpha = f32::from(pixel[3]) / 255.0;
    [0, 1, 2].map(|channel| f32::from(pixel[channel]) * alpha)
}

/// Share of the pixels that are covered.
pub fn coverage(image: &RgbaImage) -> f32 {
    let covered = image.pixels().filter(|pixel| pixel[3] > 127).count();
    covered as f32 / image.pixels().len().max(1) as f32
}

/// Compares two pictures of the same size.
pub fn compare(a: &RgbaImage, b: &RgbaImage) -> Metrics {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut sum = [0.0f64; 3];
    let mut far_off = 0usize;
    for (a, b) in a.pixels().zip(b.pixels()) {
        let (a, b) = (over_black(a), over_black(b));
        let mut far = false;
        for channel in 0..3 {
            let error = (a[channel] - b[channel]).abs();
            sum[channel] += f64::from(error);
            far |= error > 32.0;
        }
        far_off += usize::from(far);
    }
    let count = a.pixels().len().max(1) as f64;
    Metrics {
        mean: sum.map(|sum| (sum / count) as f32),
        far_off: (far_off as f64 / count) as f32,
        coverage: [coverage(a), coverage(b)],
    }
}

/// The difference of two pictures, four times as bright.
pub fn difference(a: &RgbaImage, b: &RgbaImage) -> RgbaImage {
    RgbaImage::from_fn(a.width(), a.height(), |x, y| {
        let (a, b) = (over_black(a.get_pixel(x, y)), over_black(b.get_pixel(x, y)));
        let error = |channel: usize| ((a[channel] - b[channel]).abs() * 4.0).min(255.0) as u8;
        Rgba([error(0), error(1), error(2), 255])
    })
}

/// From where a pair of pictures is taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Front,
    Diagonal,
    Side,
    Top,
}

impl View {
    const ALL: [View; 4] = [View::Front, View::Diagonal, View::Side, View::Top];

    fn name(self) -> &'static str {
        match self {
            View::Front => "front",
            View::Diagonal => "45",
            View::Side => "side",
            View::Top => "top",
        }
    }

    /// From the model to the camera, and what is up in the picture.
    fn axes(self) -> (Vec3, Vec3) {
        match self {
            View::Front => (Vec3::Z, Vec3::Y),
            View::Diagonal => (Vec3::new(1.0, 0.0, 1.0).normalize(), Vec3::Y),
            View::Side => (Vec3::X, Vec3::Y),
            View::Top => (Vec3::Y, Vec3::NEG_Z),
        }
    }
}

/// What a part is drawn with.
enum Paint {
    Plain(StandardMaterial),
    /// A shader of the given file on top of a material, with its first parameter.
    Shader(&'static str, StandardMaterial, Vec4),
}

/// A colour expected in the middle of a card of the colour atlas.
struct Expect {
    card: u32,
    what: &'static str,
    color: [u8; 3],
}

/// One model with what its impostor has to show.
struct Case {
    name: &'static str,
    parts: Vec<(Mesh, Paint, Transform)>,
    /// Whether the impostor has a card lying flat.
    top: bool,
    /// Whether a light from the upper left shines on both.
    lit: bool,
    /// Views whose pair has to pass. The others are in the report only: two
    /// crossed cards cannot look like the model from in between.
    judged: Vec<View>,
    expect: Vec<Expect>,
    /// Checks the normal atlas of a ball: middle, right of it and above it.
    ball_normals: bool,
}

/// A picture of `size` pixels made by a function of the place, x and y from
/// 0 to 1, y down.
fn picture(size: u32, paint: impl Fn(f32, f32) -> [u8; 4]) -> Image {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let place = |at: u32| (at as f32 + 0.5) / size as f32;
            data.extend(paint(place(x), place(y)));
        }
    }
    Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

/// A material that shows its colour and nothing of its surroundings.
fn matte(color: Color) -> StandardMaterial {
    StandardMaterial {
        base_color: color,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.0,
        ..default()
    }
}

/// A square of side 2 that looks along `facing`, pushed out by 1.
fn face(facing: Vec3, color: [u8; 3]) -> (Mesh, Paint, Transform) {
    let [r, g, b] = color;
    (
        Plane3d::new(Vec3::Z, Vec2::ONE).mesh().build(),
        Paint::Plain(matte(Color::srgb_u8(r, g, b))),
        Transform::from_translation(facing).looking_to(-facing, facing.any_orthonormal_vector()),
    )
}

const RED: [u8; 3] = [230, 30, 30];
const GREEN: [u8; 3] = [30, 200, 30];
const BLUE: [u8; 3] = [30, 30, 230];
const YELLOW: [u8; 3] = [230, 230, 30];
const MAGENTA: [u8; 3] = [230, 30, 230];
const GREY: [u8; 3] = [128, 128, 128];
/// What the shader of the `shader` case is tinted with.
const TINT: Vec4 = Vec4::new(0.25, 0.5, 1.0, 1.0);

const TINT_SHADER: &str = "tint.wesl";
const REST_SHADER: &str = "rest.wesl";

/// The template with a line that paints the model red while it is not baked.
fn rest_shader() -> String {
    let template = mge_runtime::TEMPLATE_SHADER;
    let tint = "    pbr_input.material.base_color *= vec4<f32>(params.values[0].rgb, 1.0);\n";
    assert!(template.contains(tint), "the template has no tint line");
    template.replace(
        tint,
        "@if(!MGE_BAKE) {\n    pbr_input.material.base_color = vec4<f32>(1.0, 0.0, 0.0, 1.0);\n}\n",
    )
}

fn cases(images: &mut Assets<Image>) -> Vec<Case> {
    let ball = || Sphere::new(1.0).mesh().uv(48, 24);
    // four fields of their own colour and a white bar along one edge, so a
    // turned or mirrored card shows
    let floor = images.add(picture(128, |x, y| match (x < 0.5, y < 0.5) {
        _ if y < 0.12 => [255, 255, 255, 255],
        (true, true) => [RED[0], RED[1], RED[2], 255],
        (false, true) => [GREEN[0], GREEN[1], GREEN[2], 255],
        (true, false) => [BLUE[0], BLUE[1], BLUE[2], 255],
        (false, false) => [YELLOW[0], YELLOW[1], YELLOW[2], 255],
    }));
    // a leaf: an ellipse with a stalk, cut out of the square
    let leaf = images.add(picture(128, |x, y| {
        let (x, y) = (x * 2.0 - 1.0, y * 2.0 - 1.0);
        let blade = (x / 0.55).powi(2) + ((y + 0.15) / 0.75).powi(2) < 1.0;
        let stalk = x.abs() < 0.06 && y > 0.5;
        let shade = (150.0 + 80.0 * x) as u8;
        [40, shade, 50, if blade || stalk { 255 } else { 0 }]
    }));
    vec![
        Case {
            name: "colors",
            parts: vec![
                face(Vec3::Z, RED),
                face(Vec3::X, GREEN),
                face(Vec3::Y, GREY),
                face(Vec3::NEG_Z, BLUE),
                face(Vec3::NEG_X, YELLOW),
                face(Vec3::NEG_Y, MAGENTA),
            ],
            top: true,
            lit: false,
            judged: vec![View::Front, View::Side, View::Top],
            expect: vec![
                Expect {
                    card: 0,
                    what: "the front is red",
                    color: RED,
                },
                Expect {
                    card: 1,
                    what: "the right side is green",
                    color: GREEN,
                },
                Expect {
                    card: 2,
                    what: "the top is mid grey",
                    color: GREY,
                },
            ],
            ball_normals: false,
        },
        Case {
            name: "normals",
            parts: vec![(
                ball(),
                Paint::Plain(matte(Color::srgb_u8(200, 200, 200))),
                Transform::IDENTITY,
            )],
            top: false,
            lit: false,
            judged: vec![View::Front, View::Side],
            expect: Vec::new(),
            ball_normals: true,
        },
        Case {
            name: "lit",
            parts: vec![(
                ball(),
                Paint::Plain(matte(Color::srgb_u8(200, 200, 200))),
                Transform::IDENTITY,
            )],
            top: false,
            lit: true,
            judged: vec![View::Front, View::Side],
            expect: Vec::new(),
            ball_normals: false,
        },
        Case {
            name: "flat",
            parts: vec![(
                Cuboid::new(4.0, 0.2, 4.0).into(),
                Paint::Plain(StandardMaterial {
                    base_color_texture: Some(floor),
                    ..matte(Color::WHITE)
                }),
                Transform::IDENTITY,
            )],
            top: true,
            lit: false,
            judged: vec![View::Top],
            expect: Vec::new(),
            ball_normals: false,
        },
        Case {
            name: "alpha",
            parts: vec![(
                Plane3d::new(Vec3::Z, Vec2::ONE).mesh().build(),
                Paint::Plain(StandardMaterial {
                    base_color_texture: Some(leaf),
                    alpha_mode: AlphaMode::Mask(0.5),
                    cull_mode: None,
                    double_sided: true,
                    ..matte(Color::WHITE)
                }),
                Transform::IDENTITY,
            )],
            top: false,
            lit: false,
            judged: vec![View::Front],
            expect: Vec::new(),
            ball_normals: false,
        },
        Case {
            name: "shader",
            parts: vec![(
                Cuboid::new(2.0, 2.0, 2.0).into(),
                Paint::Shader(TINT_SHADER, matte(Color::WHITE), TINT),
                Transform::IDENTITY,
            )],
            top: false,
            lit: false,
            judged: vec![View::Front, View::Side],
            expect: vec![Expect {
                card: 0,
                what: "the shader tints the front",
                color: [137, 188, 255],
            }],
            ball_normals: false,
        },
        Case {
            // custom shaders are fragment shaders, they cannot move a vertex;
            // what they can do is change with time, and a bake leaves that out
            name: "rest",
            parts: vec![(
                Cuboid::new(2.0, 2.0, 2.0).into(),
                Paint::Shader(
                    REST_SHADER,
                    matte(Color::srgb_u8(GREEN[0], GREEN[1], GREEN[2])),
                    Vec4::ONE,
                ),
                Transform::IDENTITY,
            )],
            top: false,
            lit: false,
            // the model is red while it runs, the impostor shows it at rest
            judged: Vec::new(),
            expect: vec![Expect {
                card: 0,
                what: "the bake draws the shader at rest",
                color: GREEN,
            }],
            ball_normals: false,
        },
        Case {
            name: "prefab",
            parts: vec![
                (
                    Cuboid::new(1.0, 2.0, 1.0).into(),
                    Paint::Plain(matte(Color::srgb_u8(RED[0], RED[1], RED[2]))),
                    Transform::from_xyz(-1.0, 1.0, 0.0).with_rotation(Quat::from_rotation_y(0.5)),
                ),
                (
                    Sphere::new(0.5).mesh().uv(32, 16),
                    Paint::Plain(matte(Color::srgb_u8(BLUE[0], BLUE[1], BLUE[2]))),
                    Transform::from_xyz(1.0, 0.5, 0.5).with_scale(Vec3::new(1.0, 1.5, 1.0)),
                ),
            ],
            top: false,
            lit: false,
            judged: vec![View::Front, View::Side],
            expect: Vec::new(),
            ball_normals: false,
        },
    ]
}

/// Part of the case that is drawn right now, gone with it.
#[derive(Component)]
struct OfCase;

/// The impostor of the case, while its scene loads.
#[derive(Component)]
struct Impostor;

enum Stage {
    Start,
    Baking,
    /// The impostor is written and loads.
    Loading,
    /// Everything stands, frames go by.
    Settling {
        frames: u32,
        since: std::time::Instant,
    },
    Shooting,
}

type Shots = Arc<Mutex<Vec<(String, RgbaImage)>>>;

#[derive(Resource)]
struct Run {
    out: PathBuf,
    cases: Vec<Case>,
    at: usize,
    stage: Stage,
    started: std::time::Instant,
    /// What the bake said, taken by `advance`.
    baked: Arc<Mutex<Option<(f32, Result<Vec<u8>, String>)>>>,
    ready: Arc<Mutex<bool>>,
    radius: f32,
    /// Middle of the model, the cameras look at it.
    center: Vec3,
    shots: Shots,
    report: String,
    failed: bool,
}

impl Run {
    fn line(&mut self, pass: Option<bool>, text: &str) {
        let mark = match pass {
            Some(true) => "PASS",
            Some(false) => "FAIL",
            None => "info",
        };
        self.failed |= pass == Some(false);
        let _ = writeln!(self.report, "{mark}  {text}");
    }
}

/// The pictures of a baked file: colour and, when there are any, normals.
fn atlases(glb: &[u8]) -> Result<Vec<RgbaImage>, String> {
    let (_, _, images) = gltf::import_slice(glb).map_err(|error| error.to_string())?;
    images
        .into_iter()
        .map(|image| {
            let (width, height) = (image.width, image.height);
            match image.format {
                gltf::image::Format::R8G8B8A8 => RgbaImage::from_raw(width, height, image.pixels),
                gltf::image::Format::R8G8B8 => {
                    image::RgbImage::from_raw(width, height, image.pixels)
                        .map(|rgb| image::DynamicImage::ImageRgb8(rgb).into_rgba8())
                }
                _ => None,
            }
            .ok_or_else(|| "a picture of the impostor has an unknown format".to_owned())
        })
        .collect()
}

fn near(found: [u8; 3], wanted: [u8; 3], limit: i32) -> bool {
    (found.iter().zip(wanted))
        .all(|(found, wanted)| (i32::from(*found) - i32::from(wanted)).abs() <= limit)
}

/// The pixel in the middle of a card, moved by a share of the card.
fn card_pixel(atlas: &RgbaImage, card: u32, right: f32, up: f32) -> [u8; 4] {
    let size = atlas.height();
    let x = card * size + ((0.5 + right * 0.5) * size as f32) as u32;
    let y = ((0.5 - up * 0.5) * size as f32) as u32;
    atlas.get_pixel(x.min(atlas.width() - 1), y.min(size - 1)).0
}

/// Checks the atlases of the case and writes them out.
fn check_atlases(run: &mut Run, glb: &[u8]) {
    let name = run.cases[run.at].name;
    let pictures = match atlases(glb) {
        Ok(pictures) => pictures,
        Err(error) => return run.line(Some(false), &format!("{name}: {error}")),
    };
    for (picture, kind) in pictures.iter().zip(["color", "normal"]) {
        let file = run.out.join(format!("atlas_{name}_{kind}.png"));
        if let Err(error) = picture.save(&file) {
            run.line(
                Some(false),
                &format!("{name}: {} was not written: {error}", file.display()),
            );
        }
    }
    let Some(color) = pictures.first() else {
        return run.line(Some(false), &format!("{name}: the impostor has no picture"));
    };
    let expected: Vec<_> = (run.cases[run.at].expect.iter())
        .map(|expect| (expect.card, expect.what, expect.color))
        .collect();
    for (card, what, wanted) in expected {
        let [r, g, b, a] = card_pixel(color, card, 0.0, 0.0);
        let pass = a > 127 && near([r, g, b], wanted, COLOR_LIMIT);
        run.line(
            Some(pass),
            &format!("{name}: {what}: card {card} is {r} {g} {b} (alpha {a}), wanted {wanted:?} +-{COLOR_LIMIT}"),
        );
    }
    if run.cases[run.at].ball_normals {
        let Some(normal) = pictures.get(1) else {
            return run.line(
                Some(false),
                &format!("{name}: the impostor has no normal map"),
            );
        };
        // a ball seen from the front: its middle looks at the viewer, right
        // of it the normal leans right (red), above it up (green)
        let middle = card_pixel(normal, 0, 0.0, 0.0);
        let right = card_pixel(normal, 0, 0.6, 0.0);
        let above = card_pixel(normal, 0, 0.0, 0.6);
        let left = card_pixel(normal, 0, -0.6, 0.0);
        let checks = [
            (
                "the middle looks at the viewer",
                near([middle[0], middle[1], middle[2]], [128, 128, 255], 10),
                middle,
            ),
            (
                "right of the middle the normal leans right",
                right[0] > 180 && near([right[1], 0, 0], [128, 0, 0], 12),
                right,
            ),
            (
                "above the middle the normal leans up",
                above[1] > 180 && near([above[0], 0, 0], [128, 0, 0], 12),
                above,
            ),
            (
                "left of the middle the normal leans left",
                left[0] < 76,
                left,
            ),
        ];
        for (what, pass, found) in checks {
            run.line(
                Some(pass),
                &format!("{name}: {what}: {} {} {}", found[0], found[1], found[2]),
            );
        }
    }
}

/// Spawns the cameras of one layer, one per view, and gives their targets.
fn cameras(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    layer: usize,
    center: Vec3,
    radius: f32,
) -> Vec<Handle<Image>> {
    let span = radius * 2.2;
    (View::ALL.iter().enumerate())
        .map(|(index, view)| {
            let mut target =
                Image::new_target_texture(SHOT, SHOT, TextureFormat::Rgba8UnormSrgb, None);
            target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
            let target = images.add(target);
            let (facing, up) = view.axes();
            let distance = radius * 4.0 + 1.0;
            commands.spawn((
                OfCase,
                Camera3d::default(),
                Camera {
                    order: (layer * 10 + index) as isize,
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    ..default()
                },
                RenderTarget::Image(ImageRenderTarget {
                    handle: target.clone(),
                    scale_factor: 1.0,
                }),
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::Fixed {
                        width: span,
                        height: span,
                    },
                    near: 0.0,
                    far: distance * 2.0,
                    ..OrthographicProjection::default_3d()
                }),
                Transform::from_translation(center + facing * distance).looking_at(center, up),
                // the light the bake uses, so a matte colour comes out as it is
                even_light(),
                Tonemapping::None,
                DebandDither::Disabled,
                Msaa::Off,
                RenderLayers::layer(layer),
            ));
            target
        })
        .collect()
}

#[derive(Resource, Default)]
struct Targets(Vec<(String, Handle<Image>)>);

#[allow(clippy::too_many_arguments)]
fn advance(
    mut commands: Commands,
    mut run: ResMut<Run>,
    mut targets: ResMut<Targets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut shaded: ResMut<Assets<MgeShaderMaterial>>,
    mut materials: ResMut<Assets<MgeMaterial>>,
    mut images: ResMut<Assets<Image>>,
    server: Res<AssetServer>,
    of_case: Query<Entity, With<OfCase>>,
    mut split: ResMut<Split>,
    mut exit: MessageWriter<AppExit>,
) {
    if run.at >= run.cases.len() {
        if !split.done {
            return;
        }
        let lines = std::mem::take(&mut split.lines);
        for (pass, text) in lines {
            run.line(Some(pass), &text);
        }
        let file = run.out.join("report.txt");
        let verdict = if run.failed { "FAILED" } else { "passed" };
        let report = format!("impostor check {verdict}\n\n{}", run.report);
        if let Err(error) = fs::write(&file, &report) {
            eprintln!("{} was not written: {error}", file.display());
            run.failed = true;
        }
        print!("{report}");
        println!("\nreport: {}", file.display());
        exit.write(if run.failed {
            AppExit::error()
        } else {
            AppExit::Success
        });
        return;
    }
    let name = run.cases[run.at].name;
    if !matches!(run.stage, Stage::Start) && run.started.elapsed() > PATIENCE {
        run.line(Some(false), &format!("{name}: took too long"));
        return next(&mut commands, &mut run, &of_case);
    }
    match run.stage {
        Stage::Start => {
            run.started = std::time::Instant::now();
            let case = &run.cases[run.at];
            let mut parts = Vec::new();
            for (mesh, paint, place) in &case.parts {
                let mesh = meshes.add(mesh.clone());
                let (plain, custom) = match paint {
                    Paint::Plain(material) => (standard.add(material.clone()), None),
                    Paint::Shader(file, base, param) => {
                        let shader: Handle<Shader> = server.load(*file);
                        let custom = shaded.add(ExtendedMaterial {
                            base: base.clone(),
                            extension: MgeShaderExt::new(shader, [*param], Vec::new()),
                        });
                        (standard.add(base.clone()), Some(custom))
                    }
                };
                let mut model = commands.spawn((
                    OfCase,
                    Mesh3d(mesh.clone()),
                    *place,
                    RenderLayers::layer(MODEL_LAYER),
                ));
                match &custom {
                    Some(custom) => model.insert(MeshMaterial3d(custom.clone())),
                    None => model.insert(MeshMaterial3d(plain.clone())),
                };
                let material = materials.add(MgeMaterial {
                    def: MaterialDef::default(),
                    standard: plain,
                    custom,
                    textures: Vec::new(),
                });
                parts.push((Shape::Mesh(mesh, Some(material)), *place));
            }
            if case.lit {
                commands.spawn((
                    OfCase,
                    DirectionalLight {
                        illuminance: 3000.0,
                        shadow_maps_enabled: false,
                        ..default()
                    },
                    // from the upper left of the front view
                    Transform::from_xyz(-2.0, 2.0, 1.0).looking_at(Vec3::ZERO, Vec3::Y),
                    RenderLayers::from_layers(&[MODEL_LAYER, IMPOSTOR_LAYER]),
                ));
            }
            let recipe = Recipe {
                cards: 2,
                size: CARD,
                normals: true,
                top: case.top,
                stamp: default(),
            };
            let baked = run.baked.clone();
            commands
                .spawn((
                    OfCase,
                    Bake { parts, recipe },
                    Transform::default(),
                    Visibility::default(),
                ))
                .observe(move |done: On<Baked>| {
                    let file = match &done.file {
                        Ok(file) => Ok(file.clone()),
                        Err(error) => Err(error.clone()),
                    };
                    *baked.lock().unwrap() = Some((done.radius, file));
                });
            run.stage = Stage::Baking;
        }
        Stage::Baking => {
            let Some((radius, file)) = run.baked.lock().unwrap().take() else {
                return;
            };
            let file = match file {
                Ok(file) => file,
                Err(error) => {
                    run.line(Some(false), &format!("{name}: the bake failed: {error}"));
                    return next(&mut commands, &mut run, &of_case);
                }
            };
            check_atlases(&mut run, &file);
            // the file is loaded like the game loads it
            let path = format!("{name}.impostor.glb");
            if let Err(error) = fs::write(run.out.join("assets").join(&path), &file) {
                run.line(
                    Some(false),
                    &format!("{name}: the impostor was not written: {error}"),
                );
                return next(&mut commands, &mut run, &of_case);
            }
            // what was baked stands around the middle of its box
            let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
            for (mesh, _, place) in &run.cases[run.at].parts {
                let Some(positions) = mesh
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .and_then(|positions| positions.as_float3())
                else {
                    continue;
                };
                for position in positions {
                    let position = place.transform_point(Vec3::from(*position));
                    low = low.min(position);
                    high = high.max(position);
                }
            }
            run.center = (low + high) / 2.0;
            run.radius = ((high - low) / 2.0).length().max(0.01);
            let _ = radius;
            *run.ready.lock().unwrap() = false;
            let ready = run.ready.clone();
            commands
                .spawn((
                    OfCase,
                    Impostor,
                    WorldAssetRoot(server.load(GltfAssetLabel::Scene(0).from_asset(path))),
                    Transform::default(),
                    Visibility::default(),
                ))
                .observe(move |_: On<WorldInstanceReady>| {
                    *ready.lock().unwrap() = true;
                });
            run.stage = Stage::Loading;
        }
        Stage::Loading => {
            if !*run.ready.lock().unwrap() {
                return;
            }
            targets.0.clear();
            let (center, radius) = (run.center, run.radius);
            for (kind, layer) in [("ref", MODEL_LAYER), ("imp", IMPOSTOR_LAYER)] {
                let made = cameras(&mut commands, &mut images, layer, center, radius);
                for (view, target) in View::ALL.iter().zip(made) {
                    targets
                        .0
                        .push((format!("{kind}_{name}_{}", view.name()), target));
                }
            }
            run.stage = Stage::Settling {
                frames: 0,
                since: std::time::Instant::now(),
            };
        }
        Stage::Settling { frames, since } => {
            if frames < SETTLE_FRAMES || since.elapsed() < SETTLE {
                run.stage = Stage::Settling {
                    frames: frames + 1,
                    since,
                };
                return;
            }
            run.shots.lock().unwrap().clear();
            for (file, target) in &targets.0 {
                let (file, shots) = (file.clone(), run.shots.clone());
                commands
                    .spawn((OfCase, Screenshot::image(target.clone())))
                    .observe(move |shot: On<ScreenshotCaptured>| {
                        let picture = shot.image.clone().try_into_dynamic();
                        if let Ok(picture) = picture {
                            shots
                                .lock()
                                .unwrap()
                                .push((file.clone(), picture.into_rgba8()));
                        }
                    });
            }
            run.stage = Stage::Shooting;
        }
        Stage::Shooting => {
            let shots = {
                let shots = run.shots.lock().unwrap();
                if shots.len() < targets.0.len() {
                    return;
                }
                shots.clone()
            };
            judge(&mut run, &shots);
            next(&mut commands, &mut run, &of_case);
        }
    }
}

/// Writes the pictures of the case and compares each pair.
fn judge(run: &mut Run, shots: &[(String, RgbaImage)]) {
    let name = run.cases[run.at].name;
    let find = |file: &str| {
        shots
            .iter()
            .find(|(name, _)| name == file)
            .map(|(_, shot)| shot)
    };
    for view in View::ALL {
        let (model, impostor) = (
            find(&format!("ref_{name}_{}", view.name())),
            find(&format!("imp_{name}_{}", view.name())),
        );
        let (Some(model), Some(impostor)) = (model, impostor) else {
            run.line(
                Some(false),
                &format!("{name} {}: a picture is missing", view.name()),
            );
            continue;
        };
        let pictures = [
            ("ref", model.clone()),
            ("imp", impostor.clone()),
            ("diff", difference(model, impostor)),
        ];
        for (kind, picture) in pictures {
            let file = run.out.join(format!("{kind}_{name}_{}.png", view.name()));
            if let Err(error) = picture.save(&file) {
                run.line(
                    Some(false),
                    &format!("{} was not written: {error}", file.display()),
                );
            }
        }
        let metrics = compare(model, impostor);
        let judged = run.cases[run.at].judged.contains(&view);
        let [r, g, b] = metrics.mean;
        let [covered, stands_in] = metrics.coverage;
        run.line(
            judged.then(|| metrics.passes() && covered > 0.01),
            &format!(
                "{name} {}: mean error {r:.1} {g:.1} {b:.1}, {:.1} % far off, covers {:.1} % for {:.1} % ({:.1} % apart)",
                view.name(),
                metrics.far_off * 100.0,
                stands_in * 100.0,
                covered * 100.0,
                metrics.coverage_gap() * 100.0,
            ),
        );
    }
}

/// Clears the case away and goes on with the one after it.
fn next(commands: &mut Commands, run: &mut Run, of_case: &Query<Entity, With<OfCase>>) {
    for entity in of_case {
        commands.entity(entity).try_despawn();
    }
    run.at += 1;
    run.stage = Stage::Start;
    run.report.push('\n');
}

/// Moves what the scene of an impostor spawns onto its layer. A scene may
/// spawn again when its pictures arrive, so this keeps looking.
fn layer_impostors(
    mut commands: Commands,
    impostors: Query<Entity, With<Impostor>>,
    children: Query<&Children>,
    layered: Query<(), With<RenderLayers>>,
) {
    for impostor in &impostors {
        for entity in children.iter_descendants(impostor) {
            if !layered.contains(entity) {
                commands
                    .entity(entity)
                    .insert((RenderLayers::layer(IMPOSTOR_LAYER), NoFrustumCulling));
            }
        }
    }
}

/// Layer of the two cameras that each draw another level of one model.
const SPLIT_LAYER: usize = 3;

/// Two cameras around a model that stands for a prefab with two levels: the
/// near one has to draw the first, the far one the second.
#[derive(Resource, Default)]
struct Split {
    targets: Vec<(&'static str, [u8; 3], Handle<Image>)>,
    frames: u32,
    since: Option<std::time::Instant>,
    asked: bool,
    shots: Shots,
    lines: Vec<(bool, String)>,
    done: bool,
}

fn split_begin(
    mut commands: Commands,
    mut split: ResMut<Split>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let mesh = meshes.add(Cuboid::new(2.0, 2.0, 2.0));
    for (color, near, far) in [(RED, 0.0, 50.0), (GREEN, 50.0, f32::MAX)] {
        commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(standard.add(matte(Color::srgb_u8(color[0], color[1], color[2])))),
            mge_runtime::LodPerView {
                origin: Vec3::ZERO,
                near,
                far,
            },
            RenderLayers::layer(SPLIT_LAYER),
        ));
    }
    for (index, (name, wanted, distance)) in [("near", RED, 5.0), ("far", GREEN, 200.0)]
        .into_iter()
        .enumerate()
    {
        let mut target = Image::new_target_texture(SHOT, SHOT, TextureFormat::Rgba8UnormSrgb, None);
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = images.add(target);
        commands.spawn((
            Camera3d::default(),
            Camera {
                order: -10 + index as isize,
                clear_color: ClearColorConfig::Custom(Color::NONE),
                ..default()
            },
            RenderTarget::Image(ImageRenderTarget {
                handle: target.clone(),
                scale_factor: 1.0,
            }),
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::Fixed {
                    width: 4.0,
                    height: 4.0,
                },
                near: 0.0,
                far: 400.0,
                ..OrthographicProjection::default_3d()
            }),
            Transform::from_xyz(0.0, 0.0, distance).looking_at(Vec3::ZERO, Vec3::Y),
            crate::impostor::even_light(),
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            RenderLayers::layer(SPLIT_LAYER),
        ));
        split.targets.push((name, wanted, target));
    }
}

fn split_check(mut commands: Commands, mut split: ResMut<Split>, out: Res<Out>) {
    if split.done {
        return;
    }
    let since = *split.since.get_or_insert_with(std::time::Instant::now);
    split.frames += 1;
    if split.frames < SETTLE_FRAMES || since.elapsed() < SETTLE {
        return;
    }
    if !split.asked {
        split.asked = true;
        for (name, _, target) in &split.targets {
            let (name, shots) = (*name, split.shots.clone());
            commands.spawn(Screenshot::image(target.clone())).observe(
                move |shot: On<ScreenshotCaptured>| {
                    if let Ok(picture) = shot.image.clone().try_into_dynamic() {
                        shots
                            .lock()
                            .unwrap()
                            .push((name.to_owned(), picture.into_rgba8()));
                    }
                },
            );
        }
        return;
    }
    let shots = split.shots.lock().unwrap().clone();
    if shots.len() < split.targets.len() && since.elapsed() < PATIENCE {
        return;
    }
    let wanted: Vec<_> = split
        .targets
        .iter()
        .map(|(name, color, _)| (*name, *color))
        .collect();
    for (name, wanted) in wanted {
        let Some((_, shot)) = shots.iter().find(|(shot, _)| shot == name) else {
            split.lines.push((
                false,
                format!("two cameras: the {name} one drew no picture"),
            ));
            continue;
        };
        let _ = shot.save(out.0.join(format!("views_{name}.png")));
        let [r, g, b, a] = shot.get_pixel(SHOT / 2, SHOT / 2).0;
        let pass = a > 127 && near([r, g, b], wanted, COLOR_LIMIT);
        split.lines.push((
            pass,
            format!("two cameras: the {name} one draws {r} {g} {b} (alpha {a}), wanted {wanted:?} +-{COLOR_LIMIT}"),
        ));
    }
    split.done = true;
}

fn begin(mut commands: Commands, mut images: ResMut<Assets<Image>>, out: Res<Out>) {
    commands.insert_resource(Run {
        out: out.0.clone(),
        cases: cases(&mut images),
        at: 0,
        stage: Stage::Start,
        started: std::time::Instant::now(),
        baked: default(),
        ready: default(),
        radius: 1.0,
        center: Vec3::ZERO,
        shots: default(),
        report: String::new(),
        failed: false,
    });
}

#[derive(Resource)]
struct Out(PathBuf);

/// Runs the check and writes into `out`. `false` when something failed.
pub fn run(out: &Path) -> bool {
    let assets = out.join("assets");
    let written = fs::create_dir_all(&assets)
        .and_then(|()| fs::write(assets.join(TINT_SHADER), mge_runtime::TEMPLATE_SHADER))
        .and_then(|()| fs::write(assets.join(REST_SHADER), rest_shader()));
    if let Err(error) = written {
        eprintln!("{} cannot be written to: {error}", out.display());
        return false;
    }
    let Ok(out) = out.canonicalize() else {
        return false;
    };
    let mut app = App::new();
    app.add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(AssetPlugin {
                file_path: out.join("assets").display().to_string(),
                ..default()
            })
            .disable::<WinitPlugin>(),
        ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(1.0 / 60.0)),
        MaterialPlugin::<MgeShaderMaterial>::default(),
    ))
    .init_asset::<MgeMaterial>()
    .init_resource::<Targets>()
    .insert_resource(Out(out));
    bake_plugin(&mut app);
    mge_runtime::lod_per_view_plugin(&mut app);
    app.init_resource::<Split>()
        .add_systems(Startup, (begin, split_begin))
        .add_systems(
            Update,
            (
                advance.run_if(resource_exists::<Run>),
                layer_impostors,
                split_check,
            ),
        );
    app.run().is_success()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(color: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(16, 16, Rgba(color))
    }

    /// A square in the left half of an empty picture, moved right by `shift`.
    fn square(shift: u32) -> RgbaImage {
        RgbaImage::from_fn(16, 16, |x, y| {
            let inside = (2 + shift..8 + shift).contains(&x) && (4..12).contains(&y);
            Rgba(if inside { [255, 255, 255, 255] } else { [0; 4] })
        })
    }

    #[test]
    fn identical_images_have_no_error() {
        let metrics = compare(&square(0), &square(0));
        assert_eq!(metrics.mean, [0.0; 3]);
        assert_eq!(metrics.far_off, 0.0);
        assert_eq!(metrics.coverage_gap(), 0.0);
        assert!(metrics.passes());
        // what is not covered counts as black, whatever its colour
        let hidden = compare(&filled([255, 0, 0, 0]), &filled([0, 0, 255, 0]));
        assert_eq!(hidden.mean, [0.0; 3]);
    }

    #[test]
    fn a_shifted_image_fails() {
        let metrics = compare(&square(0), &square(6));
        // the same area, at another place
        assert_eq!(metrics.coverage_gap(), 0.0);
        assert!(metrics.mean[0] > MEAN_LIMIT, "{metrics:?}");
        assert!(metrics.far_off > 0.3);
        assert!(!metrics.passes());
        // a slightly other colour passes, another one does not
        assert!(compare(&filled([100, 100, 100, 255]), &filled([108, 100, 95, 255])).passes());
        assert!(!compare(&filled([100, 100, 100, 255]), &filled([130, 100, 100, 255])).passes());
    }

    #[test]
    fn coverage_counts_opaque_pixels() {
        assert_eq!(coverage(&square(0)), 48.0 / 256.0);
        assert_eq!(coverage(&filled([9, 9, 9, 255])), 1.0);
        assert_eq!(coverage(&filled([9, 9, 9, 100])), 0.0);
        let smaller = RgbaImage::from_fn(16, 16, |x, y| {
            let inside = (2..8).contains(&x) && (4..11).contains(&y);
            Rgba(if inside { [255, 255, 255, 255] } else { [0; 4] })
        });
        let metrics = compare(&square(0), &smaller);
        assert!((metrics.coverage_gap() - 0.125).abs() < 1e-6);
        assert!(!metrics.passes());
    }

    #[test]
    fn the_rest_shader_leaves_the_bake_alone() {
        let shader = rest_shader();
        assert!(shader.contains("@if(!MGE_BAKE)"));
        assert!(!shader.contains("params.values[0].rgb"));
    }
}
