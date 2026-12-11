//! Bakes impostors: pictures of a model or prefab from a few sides, saved as a
//! model of flat cards that stands in for it far away.
//!
//! How a bake goes:
//! 1. `start` gathers the meshes of the model or prefab with their places and
//!    spawns a [`Bake`] with them.
//! 2. `begin` puts them on two layers of their own: one with their materials,
//!    one with a material that draws world space normals. Custom shaders are
//!    cloned with `MGE_BAKE` set, so they draw what does not change with time.
//! 3. One orthographic camera per card and layer looks at the model from the
//!    side of the card, each into its own part of one target per layer. The
//!    colour target is sRGB and lit by [`even_light`] alone, so a matte
//!    surface comes out in its own colour; the normal target is linear.
//!    Both are cleared with nothing, also where the camera writes its output.
//! 4. After `WARM_UP` frames, when shaders and textures are there, `step`
//!    reads both targets back. A picture that is still empty is taken again.
//! 5. `build` cuts the padding of the rows, spreads the colours into the
//!    empty pixels around the model (straight alpha, the cards are masked),
//!    turns the world normals into the tangent space of each card (x right,
//!    y up, z to the viewer) and packs cards and pictures into a glb.
//! 6. `store` writes the file next to its source and makes it the last level.
//!
//! `mge_editor --check-impostors <folder>` runs all of this on models made
//! in code and compares what comes out with the models, see `impostor_check`.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use bevy::asset::embedded_asset;
use bevy::camera::{
    CameraOutputMode, ImageRenderTarget, RenderTarget, ScalingMode, Viewport, primitives::Aabb,
    visibility::RenderLayers,
};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::gltf::GltfAssetLabel;
use bevy::light::AmbientLight;
use bevy::mesh::{MeshVertexBufferLayoutRef, skinning::SkinnedMesh};
use bevy::pbr::{ExtendedMaterial, MaterialPipeline, MaterialPipelineKey};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::{
    gpu_readback::{ReadbackComplete, ReadbackOnce},
    render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, TextureFormat,
        TextureUsages,
    },
    view::Msaa,
};
use bevy::shader::ShaderRef;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot, WorldInstanceReady};
use mge_format::{
    AssetRef, ComponentDef, Document, EntityDef, LodAssetDef, LodLevelDef, LodSource, MeshShape,
    SourceStamp,
};
use mge_lod::impostor::{self, Card, Recipe};
use mge_runtime::{MgeMaterial, MgeShaderMaterial, paths::resolve, shape_mesh, with_overrides};

use crate::{lod::LodState, preview::project_root, project::Project, state::Editor};

/// Layers only the cameras of a bake see.
const COLOR_LAYER: usize = 31;
const NORMAL_LAYER: usize = 30;

/// Frames the cameras draw before the pictures are read, so textures are there.
/// What Bevy's ambient light leaves of the colour of a rough surface that
/// is no metal (`EnvBRDFApprox` at roughness 1). The bake light makes up for
/// it, so the pictures hold the colours themselves.
const AMBIENT_SHARE: f32 = 0.452;
/// Light from everywhere under which a rough surface shows its colour.
pub fn even_light() -> AmbientLight {
    let exposure = bevy::camera::Exposure::default().exposure();
    AmbientLight {
        color: Color::WHITE,
        brightness: 1.0 / (exposure * AMBIENT_SHARE),
        ..default()
    }
}

const WARM_UP: u32 = 40;

/// Pixels the colours are spread into the empty parts of a picture.
const BLEED: usize = 8;

/// How long a bake may take before it is given up.
const PATIENCE: Duration = Duration::from_secs(60);

/// How often baked files are compared with what they were made of.
const WATCH: Duration = Duration::from_secs(2);

const SHADER: &str = "embedded://mge_editor/impostor_normal.wesl";

/// File of the impostor of a model or prefab, "models/tree.glb" -> "models/tree.impostor.glb".
pub fn path_for(source: &AssetRef) -> AssetRef {
    let path = source.as_str();
    let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
    let stem = match path[name_start..].rfind('.') {
        Some(dot) if dot > 0 => &path[..name_start + dot],
        _ => path,
    };
    AssetRef(format!("{stem}.impostor.glb"))
}

/// Distance the picture of a prefab takes over at, once the detail level file
/// at `lod` has one.
pub fn stand_in(project: &Project, lod: &AssetRef) -> Option<f32> {
    let doc = project.lods.iter().find(|doc| doc.path == *lod)?;
    match doc.def.levels.last()? {
        level if matches!(level.source, LodSource::Model { .. }) => Some(level.distance),
        _ => None,
    }
}

/// How the impostor of one model or prefab is baked.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Setup {
    /// Cards the impostor is made of.
    pub cards: u32,
    /// Pixels along the edge of the picture on one card.
    pub size: u32,
    /// Whether the impostor is lit like what it shows, with normals baked next to its colours.
    pub normals: bool,
    /// Whether a card lies flat, for cameras that look down.
    pub top: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            cards: 2,
            size: 256,
            normals: true,
            top: false,
        }
    }
}

/// File the settings for the impostor of `source` are kept in.
fn setup_path(source: &AssetRef) -> String {
    let path = path_for(source);
    let path = path.as_str();
    format!("{}.ron", path.strip_suffix(".glb").unwrap_or(path))
}

/// How the impostor of `source` is baked: as it was set, else as its file was baked.
pub fn setup(state: &mut LodState, project: &Project, source: &AssetRef) -> Setup {
    if let Some(setup) = state.impostor_setups.get(source) {
        return *setup;
    }
    let stored = std::fs::read_to_string(project.root.join(setup_path(source)))
        .ok()
        .and_then(|text| ron::from_str(&text).ok());
    let baked = || {
        let recipe =
            impostor::recipe(&std::fs::read(project.root.join(path_for(source).as_str())).ok()?)?;
        Some(Setup {
            cards: recipe.cards,
            size: recipe.size,
            normals: recipe.normals,
            top: recipe.top,
        })
    };
    let setup = stored.or_else(baked).unwrap_or_default();
    state.impostor_setups.insert(source.clone(), setup);
    setup
}

/// Sets how the impostor of `source` is baked and keeps it next to the source.
pub fn set_setup(editor: &mut Editor, source: &AssetRef, setup: Setup) {
    if editor.lod.impostor_setups.insert(source.clone(), setup) == Some(setup) {
        return;
    }
    let file = editor.project.root.join(setup_path(source));
    let written = ron::ser::to_string_pretty(&setup, default())
        .map_err(|error| error.to_string())
        .and_then(|text| std::fs::write(&file, text).map_err(|error| error.to_string()));
    if let Err(error) = written {
        warn!("impostor settings not saved to {}: {error}", file.display());
    }
}

/// Whether an impostor is baked or waits for it.
pub fn busy(editor: &Editor) -> bool {
    editor.lod.impostor_baking || !editor.lod.impostor_queue.is_empty()
}

/// Asks for the impostor of the prefab at `source`.
pub fn request(editor: &mut Editor, source: AssetRef) {
    editor.lod.impostor_error = None;
    let setup = setup(&mut editor.lod, &editor.project, &source);
    editor.lod.impostor_queue.push(Job {
        source,
        scene: 0,
        cards: setup.cards,
        size: setup.size,
        normals: setup.normals,
        top: setup.top,
    });
}

/// Moves where the picture in the detail level file at `lod` takes over.
pub fn set_distance(editor: &mut Editor, lod: &AssetRef, distance: f32) {
    let doc = editor.project.lods.iter_mut().find(|doc| doc.path == *lod);
    if let Some(doc) = doc {
        doc.checkpoint(true);
        if let Some(level) = doc.def.levels.last_mut() {
            level.distance = distance;
        }
        doc.settle();
    }
}

/// Whether `source` is a prefab and not a model.
pub fn is_prefab(source: &AssetRef) -> bool {
    source.as_str().ends_with(".prefab.ron")
}

/// An impostor that waits to be baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// Model or prefab the impostor stands in for.
    pub source: AssetRef,
    pub scene: u32,
    pub cards: u32,
    pub size: u32,
    pub normals: bool,
    /// Whether a card lies flat, for cameras that look down.
    pub top: bool,
}

/// What one part of an impostor is drawn with.
pub enum Shape {
    Scene(Handle<WorldAsset>),
    /// A mesh with its material, without one it is drawn plain.
    Mesh(Handle<Mesh>, Option<Handle<MgeMaterial>>),
}

/// What is drawn into the pictures of one impostor.
#[derive(Component)]
pub struct Bake {
    pub parts: Vec<(Shape, Transform)>,
    pub recipe: Recipe,
}

/// Sent to the entity of a [`Bake`] when it is over, the entity is still there.
#[derive(EntityEvent)]
pub struct Baked {
    pub entity: Entity,
    /// Radius of what was baked around its origin.
    pub radius: f32,
    /// The finished model file.
    pub file: Result<Vec<u8>, String>,
}

#[derive(Component)]
struct Progress {
    ready: usize,
    /// Whether the meshes that are no scenes are in the world.
    placed: bool,
    started: Instant,
    stage: Option<Stage>,
}

struct Stage {
    cards: Vec<Card>,
    size: u32,
    radius: f32,
    /// Picture of the colours, and of the normals.
    images: Vec<Handle<Image>>,
    frames: u32,
    shot: bool,
    pictures: Vec<Option<Vec<u8>>>,
    /// The file a thread is making out of the pictures.
    building: Option<crate::jobs::Job<Result<Vec<u8>, Flaw>>>,
}

/// What a bake of the editor is for.
#[derive(Component)]
struct Target {
    source: AssetRef,
    scene: u32,
}

/// Draws normals in world space as colours.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct NormalMaterial {
    /// Base alpha and alpha cutoff.
    #[uniform(0)]
    params: Vec4,
    #[texture(1)]
    #[sampler(2)]
    mask: Option<Handle<Image>>,
}

impl Material for NormalMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // both sides are in the colours as well when a material has them
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Baking alone, without the editor around it.
pub fn bake_plugin(app: &mut App) {
    embedded_asset!(app, "impostor_normal.wesl");
    app.add_plugins(MaterialPlugin::<NormalMaterial>::default())
        .add_systems(Update, (begin, step).chain());
}

pub fn plugin(app: &mut App) {
    app.add_plugins(bake_plugin)
        .init_resource::<Watch>()
        .add_systems(Update, (watch, start).chain().before(begin))
        .add_observer(store);
}

fn fail(commands: &mut Commands, entity: Entity, error: &str) {
    commands.trigger(Baked {
        entity,
        radius: 0.0,
        file: Err(error.to_string()),
    });
}

fn begin(mut commands: Commands, bakes: Query<(Entity, &Bake), Added<Bake>>) {
    for (root, bake) in &bakes {
        commands.entity(root).insert((
            Progress {
                ready: 0,
                placed: false,
                started: Instant::now(),
                stage: None,
            },
            Transform::default(),
            Visibility::default(),
        ));
        for (shape, place) in &bake.parts {
            let Shape::Scene(scene) = shape else {
                continue;
            };
            commands
                .spawn((
                    ChildOf(root),
                    WorldAssetRoot(scene.clone()),
                    *place,
                    Visibility::default(),
                ))
                .observe(
                    move |_: On<WorldInstanceReady>, mut progress: Query<&mut Progress>| {
                        if let Ok(mut progress) = progress.get_mut(root) {
                            progress.ready += 1;
                        }
                    },
                );
        }
    }
}

type Drawn<'a> = (
    &'a Mesh3d,
    Option<&'a Aabb>,
    &'a GlobalTransform,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a SkinnedMesh>,
    Option<&'a MeshMaterial3d<MgeShaderMaterial>>,
);

#[allow(clippy::too_many_arguments)]
fn step(
    mut commands: Commands,
    mut bakes: Query<(Entity, &Bake, &mut Progress)>,
    children: Query<&Children>,
    drawn: Query<Drawn>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut materials: ResMut<Assets<NormalMaterial>>,
    mut images: ResMut<Assets<Image>>,
    server: Res<AssetServer>,
    loaded_meshes: Res<Assets<Mesh>>,
    loaded_materials: Res<Assets<MgeMaterial>>,
    mut shaded: ResMut<Assets<MgeShaderMaterial>>,
) {
    for (root, bake, mut progress) in &mut bakes {
        if progress.started.elapsed() > PATIENCE {
            fail(&mut commands, root, "baking took too long");
            // whoever hears of the end may take the entity away at once
            commands.entity(root).try_remove::<Progress>();
            continue;
        }
        if bake.parts.is_empty() {
            fail(&mut commands, root, "there is no model to bake");
            // whoever hears of the end may take the entity away at once
            commands.entity(root).try_remove::<Progress>();
            continue;
        }
        let scenes = bake
            .parts
            .iter()
            .filter(|(shape, _)| matches!(shape, Shape::Scene(_)))
            .count();
        if progress.ready < scenes {
            continue;
        }
        if !progress.placed {
            // meshes that are no scenes wait for their files
            let waiting = bake.parts.iter().any(|(shape, _)| match shape {
                Shape::Scene(_) => false,
                Shape::Mesh(mesh, material) => {
                    (!loaded_meshes.contains(mesh) && server.load_state(mesh).is_loading())
                        || material.as_ref().is_some_and(|material| {
                            !loaded_materials.contains(material)
                                && server.load_state(material).is_loading()
                        })
                }
            });
            if waiting {
                continue;
            }
            progress.placed = true;
            let mut plain = None;
            let mut spawned = false;
            for (shape, place) in &bake.parts {
                let Shape::Mesh(mesh, material) = shape else {
                    continue;
                };
                // a mesh that failed to load is left out
                if !loaded_meshes.contains(mesh) {
                    continue;
                }
                let material = material
                    .as_ref()
                    .and_then(|material| loaded_materials.get(material));
                let mut part = commands.spawn((
                    ChildOf(root),
                    Mesh3d(mesh.clone()),
                    *place,
                    Visibility::default(),
                ));
                // a shader of its own draws the mesh like in the game
                match material.map(|material| (&material.standard, &material.custom)) {
                    Some((_, Some(custom))) => part.insert(MeshMaterial3d(custom.clone())),
                    Some((standard, None)) => part.insert(MeshMaterial3d(standard.clone())),
                    None => part.insert(MeshMaterial3d(
                        plain
                            .get_or_insert_with(|| standard.add(StandardMaterial::default()))
                            .clone(),
                    )),
                };
                spawned = true;
            }
            // they are in the world a frame later
            if spawned {
                continue;
            }
        }
        let Some(stage) = &mut progress.stage else {
            // the bounds are known a frame after the models are there
            let meshes: Vec<Entity> = children
                .iter_descendants(root)
                .filter(|&entity| drawn.contains(entity))
                .collect();
            if meshes.is_empty() {
                fail(&mut commands, root, "the model has nothing to draw");
                // whoever hears of the end may take the entity away at once
                commands.entity(root).try_remove::<Progress>();
                continue;
            }
            let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
            let mut known = true;
            for &mesh in &meshes {
                let Ok((_, Some(aabb), place, ..)) = drawn.get(mesh) else {
                    known = false;
                    break;
                };
                for corner in 0..8 {
                    let sign = Vec3::new(
                        if corner & 1 == 0 { -1.0 } else { 1.0 },
                        if corner & 2 == 0 { -1.0 } else { 1.0 },
                        if corner & 4 == 0 { -1.0 } else { 1.0 },
                    );
                    let local = Vec3::from(aabb.center) + Vec3::from(aabb.half_extents) * sign;
                    let point = place.transform_point(local);
                    min = min.min(point);
                    max = max.max(point);
                }
            }
            if !known {
                continue;
            }

            let cards = impostor::cards(min, max, bake.recipe.cards, bake.recipe.top);
            let size = bake.recipe.size.clamp(64, 1024).next_power_of_two();
            let width = size * cards.len() as u32;
            let mut targets = vec![(TextureFormat::Rgba8UnormSrgb, COLOR_LAYER)];
            if bake.recipe.normals {
                targets.push((TextureFormat::Rgba8Unorm, NORMAL_LAYER));
            }
            for entity in children.iter_descendants(root) {
                commands
                    .entity(entity)
                    .insert(RenderLayers::layer(COLOR_LAYER));
            }
            // shaders of their own are drawn at rest, they leave out what moves
            for &mesh in &meshes {
                let Ok((.., Some(custom))) = drawn.get(mesh) else {
                    continue;
                };
                let Some(resting) = shaded.get(&custom.0).cloned() else {
                    continue;
                };
                let resting = ExtendedMaterial {
                    base: resting.base,
                    extension: resting.extension.baked(),
                };
                commands
                    .entity(mesh)
                    .insert(MeshMaterial3d(shaded.add(resting)));
            }
            if bake.recipe.normals {
                for &mesh in &meshes {
                    let Ok((shape, _, _, material, skin, custom)) = drawn.get(mesh) else {
                        continue;
                    };
                    let material = material
                        .and_then(|material| standard.get(&material.0))
                        .or_else(|| Some(&shaded.get(&custom?.0)?.base));
                    let (alpha, cutoff, mask) = match material {
                        Some(material) => match material.alpha_mode {
                            AlphaMode::Opaque => (1.0, 0.0, None),
                            AlphaMode::Mask(cutoff) => (
                                material.base_color.alpha(),
                                cutoff,
                                material.base_color_texture.clone(),
                            ),
                            _ => (
                                material.base_color.alpha(),
                                0.5,
                                material.base_color_texture.clone(),
                            ),
                        },
                        None => (1.0, 0.0, None),
                    };
                    let mut copy = commands.spawn((
                        ChildOf(mesh),
                        shape.clone(),
                        MeshMaterial3d(materials.add(NormalMaterial {
                            params: Vec4::new(alpha, cutoff, 0.0, 0.0),
                            mask,
                        })),
                        Transform::IDENTITY,
                        Visibility::default(),
                        RenderLayers::layer(NORMAL_LAYER),
                    ));
                    if let Some(skin) = skin {
                        copy.insert(skin.clone());
                    }
                }
            }

            let mut made = Vec::new();
            for (pass, (format, layer)) in targets.into_iter().enumerate() {
                let mut image = Image::new_target_texture(width, size, format, None);
                // read back once the pictures are drawn
                image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
                let image = images.add(image);
                for (index, card) in cards.iter().enumerate() {
                    let distance = (card.half_width + card.half_height) * 4.0 + 1.0;
                    commands.spawn((
                        ChildOf(root),
                        Camera3d::default(),
                        Camera {
                            order: -100 + (pass * 10 + index) as isize,
                            // every card clears its own part: a camera
                            // that clears nothing gets the window colour
                            clear_color: ClearColorConfig::Custom(Color::NONE),
                            output_mode: CameraOutputMode::Write {
                                blend_state: None,
                                clear_color: ClearColorConfig::Custom(Color::NONE),
                            },
                            viewport: Some(Viewport {
                                physical_position: UVec2::new(index as u32 * size, 0),
                                physical_size: UVec2::splat(size),
                                ..default()
                            }),
                            ..default()
                        },
                        RenderTarget::Image(ImageRenderTarget {
                            handle: image.clone(),
                            scale_factor: 1.0,
                        }),
                        Projection::Orthographic(OrthographicProjection {
                            scaling_mode: ScalingMode::Fixed {
                                width: card.half_width * 2.0,
                                height: card.half_height * 2.0,
                            },
                            near: 0.0,
                            far: distance * 2.0,
                            ..OrthographicProjection::default_3d()
                        }),
                        Transform::from_translation(card.center + card.facing * distance)
                            .looking_at(card.center, card.up),
                        // even light from everywhere, the normals bring the shading back
                        even_light(),
                        Tonemapping::None,
                        DebandDither::Disabled,
                        Msaa::Off,
                        RenderLayers::layer(layer),
                    ));
                }
                made.push(image);
            }
            progress.stage = Some(Stage {
                cards,
                size,
                radius: min.abs().max(max.abs()).length(),
                pictures: vec![None; made.len()],
                images: made,
                frames: 0,
                shot: false,
                building: None,
            });
            continue;
        };

        stage.frames += 1;
        if stage.frames < WARM_UP {
            continue;
        }
        if !stage.shot {
            stage.shot = true;
            for (index, image) in stage.images.iter().enumerate() {
                commands
                    .spawn((ChildOf(root), ReadbackOnce::texture(image.clone())))
                    .observe(
                        move |read: On<ReadbackComplete>, mut progress: Query<&mut Progress>| {
                            let stage = progress
                                .get_mut(root)
                                .ok()
                                .and_then(|progress| progress.into_inner().stage.as_mut());
                            if let Some(picture) =
                                stage.and_then(|stage| stage.pictures.get_mut(index))
                            {
                                *picture = Some(read.data.clone());
                            }
                        },
                    );
            }
            continue;
        }
        // the pictures become a file on a thread, bleeding and packing them takes a while
        let Some(building) = &stage.building else {
            if stage.pictures.iter().any(Option::is_none) {
                continue;
            }
            let pictures: Vec<Vec<u8>> = stage.pictures.iter_mut().flat_map(Option::take).collect();
            let (cards, size, recipe) = (stage.cards.clone(), stage.size, bake.recipe);
            stage.building = Some(crate::jobs::Job::quiet("impostor", move |_| {
                Ok(build(&cards, size, &pictures, &recipe))
            }));
            continue;
        };
        let Some(built) = building.poll() else {
            continue;
        };
        stage.building = None;
        match built.unwrap_or(Err(Flaw::Broken(
            "the picture of the model could not be saved",
        ))) {
            Ok(file) => {
                commands.trigger(Baked {
                    entity: root,
                    radius: stage.radius,
                    file: Ok(file),
                });
                // whoever hears of the end may take the entity away at once
                commands.entity(root).try_remove::<Progress>();
            }
            // shaders may still be compiling, the pictures are taken again
            Err(Flaw::Empty) => {
                stage.frames = 0;
                stage.shot = false;
                stage.pictures.fill(None);
            }
            Err(Flaw::Broken(error)) => {
                fail(&mut commands, root, error);
                // whoever hears of the end may take the entity away at once
                commands.entity(root).try_remove::<Progress>();
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Flaw {
    /// Nothing was drawn yet.
    Empty,
    Broken(&'static str),
}

/// Pixels of a picture as it comes from the graphics card, without the padding of its rows.
fn rows(data: &[u8], width: usize, height: usize) -> Result<Vec<u8>, Flaw> {
    let stride = data.len() / height.max(1);
    if stride < width * 4 {
        return Err(Flaw::Broken("the picture of the model could not be read"));
    }
    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in data.chunks_exact(stride).take(height) {
        pixels.extend_from_slice(&row[..width * 4]);
    }
    match pixels.chunks_exact(4).any(|pixel| pixel[3] > 0) {
        true => Ok(pixels),
        false => Err(Flaw::Empty),
    }
}

fn png(pixels: &[u8], width: usize, height: usize) -> Result<Vec<u8>, Flaw> {
    let mut png = Vec::new();
    image::write_buffer_with_format(
        &mut std::io::Cursor::new(&mut png),
        pixels,
        width as u32,
        height as u32,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|_| Flaw::Broken("the picture of the model could not be saved"))?;
    Ok(png)
}

/// The model file made of the pictures the cameras took: colours, then normals.
fn build(
    cards: &[Card],
    size: u32,
    pictures: &[Vec<u8>],
    recipe: &Recipe,
) -> Result<Vec<u8>, Flaw> {
    let size = size as usize;
    let width = size * cards.len();
    let Some(color) = pictures.first() else {
        return Err(Flaw::Broken("the picture of the model could not be read"));
    };
    let mut color = rows(color, width, size)?;
    let normal = match pictures.get(1) {
        Some(normal) => {
            let mut normal = rows(normal, width, size)?;
            // where the model is comes from its colours
            for (normal, color) in normal.chunks_exact_mut(4).zip(color.chunks_exact(4)) {
                // a pixel the normals missed points at the camera
                if color[3] > 0 && normal[3] == 0 {
                    normal[..3].copy_from_slice(&[128, 128, 128]);
                }
                normal[3] = color[3];
            }
            impostor::normal_map(&mut normal, size, cards, BLEED);
            Some(png(&normal, width, size)?)
        }
        None => None,
    };
    let mut cell = vec![0u8; size * size * 4];
    for index in 0..cards.len() {
        for row in 0..size {
            let at = (row * width + index * size) * 4;
            cell[row * size * 4..(row + 1) * size * 4].copy_from_slice(&color[at..at + size * 4]);
        }
        impostor::bleed(&mut cell, size, size, BLEED);
        for row in 0..size {
            let at = (row * width + index * size) * 4;
            color[at..at + size * 4].copy_from_slice(&cell[row * size * 4..(row + 1) * size * 4]);
        }
    }
    let color = png(&color, width, size)?;
    Ok(impostor::glb(cards, &color, normal.as_deref(), recipe))
}

/// Remembers what files looked like, so they are only read when they change.
#[derive(Resource)]
struct Watch {
    checked: Instant,
    stamps: HashMap<PathBuf, (SystemTime, SourceStamp)>,
    recipes: HashMap<PathBuf, (SystemTime, Option<Recipe>)>,
    /// Bakes that were started on their own, each is tried once.
    tried: HashSet<(AssetRef, u64, u64)>,
    /// Files a thread is reading, with the time they had when it began.
    reading: HashMap<PathBuf, (SystemTime, crate::jobs::Job<Read>)>,
}

/// What a thread found in a file.
enum Read {
    Stamp(SourceStamp),
    Recipe(Option<Recipe>),
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            checked: Instant::now(),
            stamps: default(),
            recipes: default(),
            tried: default(),
            reading: default(),
        }
    }
}

impl Watch {
    /// Whether a file is still being read, what asked for it has to ask again.
    fn busy(&self) -> bool {
        !self.reading.is_empty()
    }

    /// Takes what a thread read of `file`, or lets one read it. `None` until it is through.
    fn read(&mut self, file: &std::path::Path, modified: SystemTime, recipe: bool) -> Option<Read> {
        if let Some((at, job)) = self.reading.get(file) {
            // a file that changed meanwhile is read again
            let result = (*at == modified).then(|| job.poll());
            match result {
                Some(None) => return None,
                Some(Some(read)) => {
                    self.reading.remove(file);
                    return read.ok();
                }
                None => {
                    self.reading.remove(file);
                }
            }
        }
        let path = file.to_owned();
        let job = crate::jobs::Job::quiet("read", move |_| {
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            Ok(match recipe {
                true => Read::Recipe(impostor::recipe(&bytes)),
                false => Read::Stamp(mge_collider::stamp(&bytes)),
            })
        });
        self.reading.insert(file.to_owned(), (modified, job));
        None
    }

    fn file(&mut self, project: &Project, path: &AssetRef) -> Option<SourceStamp> {
        let file = project.root.join(path.as_str());
        let modified = std::fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .ok()?;
        if let Some((at, stamp)) = self.stamps.get(&file)
            && *at == modified
        {
            return Some(*stamp);
        }
        let Read::Stamp(stamp) = self.read(&file, modified, false)? else {
            return None;
        };
        self.stamps.insert(file, (modified, stamp));
        Some(stamp)
    }

    fn recipe(&mut self, project: &Project, path: &AssetRef) -> Option<Recipe> {
        let file = project.root.join(path.as_str());
        let modified = std::fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .ok()?;
        if let Some((at, recipe)) = self.recipes.get(&file)
            && *at == modified
        {
            return *recipe;
        }
        let Read::Recipe(recipe) = self.read(&file, modified, true)? else {
            return None;
        };
        self.recipes.insert(file, (modified, recipe));
        recipe
    }

    /// What `source` is drawn with and a stamp of all it is made of.
    fn parts(
        &mut self,
        project: &Project,
        source: &AssetRef,
        scene: u32,
    ) -> Option<(Vec<(Part, Transform)>, SourceStamp)> {
        if !is_prefab(source) {
            let stamp = self.file(project, source)?;
            let part = Part::Model(source.clone(), scene);
            return Some((vec![(part, Transform::IDENTITY)], stamp));
        }
        let doc = |path: &AssetRef| project.prefabs.iter().find(|doc| doc.path == *path);
        let prefab = doc(source)?;
        let find = |path: &AssetRef| doc(path).map(|doc| doc.def.entities.as_slice());
        let mut found = Found::default();
        prefab_parts(
            &find,
            &prefab.def.entities,
            Transform::IDENTITY,
            0,
            &mut found,
        );
        // the prefabs as they are edited count, saved or not
        let mut made_of = prefab.def.to_ron().ok()?.into_bytes();
        for nested in &found.prefabs {
            if let Some(Ok(text)) = doc(nested).map(|doc| doc.def.to_ron()) {
                made_of.extend_from_slice(text.as_bytes());
            }
        }
        let mut stamp = |stamp: SourceStamp| {
            made_of.extend_from_slice(&stamp.len.to_le_bytes());
            made_of.extend_from_slice(&stamp.hash.to_le_bytes());
        };
        for (part, _) in &found.parts {
            match part {
                Part::Model(model, _) => stamp(self.file(project, model)?),
                // a mesh or material that is missing is drawn without
                Part::Mesh(shape, material) => {
                    let source = match shape {
                        MeshShape::Asset { source, .. } => Some(source),
                        _ => None,
                    };
                    for file in source.into_iter().chain(material) {
                        if let Some(file) = self.file(project, file) {
                            stamp(file);
                        }
                    }
                }
            }
        }
        Some((found.parts, mge_collider::stamp(&made_of)))
    }
}

/// What one part of an impostor is drawn with, as the project names it.
#[derive(Debug, Clone, PartialEq)]
enum Part {
    /// A scene of a model file.
    Model(AssetRef, u32),
    Mesh(MeshShape, Option<AssetRef>),
}

/// What a prefab is drawn with.
#[derive(Default)]
struct Found {
    parts: Vec<(Part, Transform)>,
    /// Prefabs placed in it, however deep.
    prefabs: Vec<AssetRef>,
}

/// Prefabs in prefabs are followed this deep, like the game does.
const MAX_DEPTH: u8 = 16;

/// Collects the models and meshes of a prefab with where they stand in it,
/// `find` are the entities of the prefabs placed in it.
fn prefab_parts<'a>(
    find: &dyn Fn(&AssetRef) -> Option<&'a [EntityDef]>,
    entities: &[EntityDef],
    base: Transform,
    depth: u8,
    found: &mut Found,
) {
    let place = |entity: &EntityDef| Transform {
        translation: entity.transform.translation,
        rotation: entity.transform.rotation,
        scale: entity.transform.scale,
    };
    for entity in entities {
        let mut at = place(entity);
        let mut parent = entity.parent;
        // a broken file may have parents in a circle
        for _ in 0..entities.len() {
            let Some(above) = parent.and_then(|id| entities.iter().find(|other| other.id == id))
            else {
                break;
            };
            at = place(above) * at;
            parent = above.parent;
        }
        let at = base * at;
        for component in &entity.components {
            match component {
                ComponentDef::Model(model) => {
                    let part = Part::Model(model.source.clone(), model.scene);
                    found.parts.push((part, at));
                }
                ComponentDef::Mesh(mesh) => {
                    let part = Part::Mesh(mesh.shape.clone(), mesh.material.clone());
                    found.parts.push((part, at));
                }
                ComponentDef::PrefabInstance(instance) if depth < MAX_DEPTH => {
                    let Some(nested) = find(&instance.prefab) else {
                        continue;
                    };
                    if !found.prefabs.contains(&instance.prefab) {
                        found.prefabs.push(instance.prefab.clone());
                    }
                    let nested = with_overrides(nested, instance);
                    prefab_parts(find, &nested, at, depth + 1, found);
                }
                _ => {}
            }
        }
    }
}

/// Bakes impostors again when what they show has changed.
fn watch(mut editor: ResMut<Editor>, mut watch: ResMut<Watch>, bakes: Query<(), With<Bake>>) {
    // what a thread is reading is asked for again right away
    if watch.checked.elapsed() < WATCH && !watch.busy() {
        return;
    }
    watch.checked = Instant::now();
    let idle = bakes.is_empty() && editor.lod.impostor_queue.is_empty();
    if !editor.lod.auto_generate || !idle || editor.lod.impostor_requested {
        return;
    }
    let watch = &mut *watch;
    let job = editor.project.lods.iter().find_map(|doc| {
        let def = &doc.def;
        let path = path_for(&def.source);
        let used = def.levels.iter().any(
            |level| matches!(&level.source, LodSource::Model { source, .. } if *source == path),
        );
        if !used {
            return None;
        }
        let recipe = watch.recipe(&editor.project, &path)?;
        let (_, stamp) = watch.parts(&editor.project, &def.source, def.scene)?;
        if recipe.stamp == stamp
            || !watch
                .tried
                .insert((def.source.clone(), stamp.len, stamp.hash))
        {
            return None;
        }
        Some(Job {
            source: def.source.clone(),
            scene: def.scene,
            cards: recipe.cards,
            size: recipe.size,
            normals: recipe.normals,
            top: recipe.top,
        })
    });
    editor.lod.impostor_queue.extend(job);
}

/// Starts the next bake that waits.
fn start(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    mut watch: ResMut<Watch>,
    server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    bakes: Query<(), With<Bake>>,
) {
    if editor.lod.impostor_requested {
        editor.lod.impostor_requested = false;
        let open = editor.lod.open.and_then(|doc| {
            let def = &editor.project.lods.get(doc)?.def;
            Some((def.source.clone(), def.scene))
        });
        let job = open.map(|(source, scene)| {
            let editor = &mut *editor;
            let setup = setup(&mut editor.lod, &editor.project, &source);
            Job {
                source,
                scene,
                cards: setup.cards,
                size: setup.size,
                normals: setup.normals,
                top: setup.top,
            }
        });
        if let Some(job) = job
            && !editor.lod.impostor_queue.contains(&job)
        {
            editor.lod.impostor_queue.push(job);
        }
    }
    editor.lod.impostor_baking = !bakes.is_empty() || !editor.lod.impostor_queue.is_empty();
    if !bakes.is_empty() || editor.lod.impostor_queue.is_empty() {
        return;
    }
    let job = editor.lod.impostor_queue[0].clone();
    let found = watch.parts(&editor.project, &job.source, job.scene);
    // its files are still being read, the bake waits in the queue
    if found.is_none() && watch.busy() {
        return;
    }
    editor.lod.impostor_queue.remove(0);
    let Some((parts, stamp)) = found else {
        editor.lod.impostor_error = Some(format!("{} could not be read", job.source.as_str()));
        return;
    };
    let root = project_root();
    let parts = parts
        .into_iter()
        .filter_map(|(part, place)| {
            let shape = match part {
                Part::Model(model, scene) => {
                    let scene = GltfAssetLabel::Scene(scene as usize);
                    Shape::Scene(server.load(scene.from_asset(resolve(&root, &model))))
                }
                Part::Mesh(shape, material) => {
                    let mesh = match &shape {
                        MeshShape::Asset {
                            source,
                            mesh,
                            primitive,
                        } => {
                            let label = GltfAssetLabel::Primitive {
                                mesh: *mesh as usize,
                                primitive: *primitive as usize,
                            };
                            server.load(label.from_asset(resolve(&root, source)))
                        }
                        built => meshes.add(shape_mesh(built)?),
                    };
                    let material = material.map(|material| server.load(resolve(&root, &material)));
                    Shape::Mesh(mesh, material)
                }
            };
            Some((shape, place))
        })
        .collect();
    commands.spawn((
        Bake {
            parts,
            recipe: Recipe {
                cards: job.cards,
                size: job.size,
                normals: job.normals,
                top: job.top,
                stamp,
            },
        },
        Target {
            source: job.source,
            scene: job.scene,
        },
    ));
}

/// Saves a finished bake and makes it the last level of what it shows.
fn store(
    baked: On<Baked>,
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    targets: Query<&Target>,
) {
    let Ok(target) = targets.get(baked.entity) else {
        return;
    };
    commands.entity(baked.entity).despawn();
    let path = path_for(&target.source);
    let written = match &baked.file {
        Ok(file) => std::fs::write(editor.project.root.join(path.as_str()), file)
            .map_err(|error| format!("the impostor could not be saved: {error}")),
        Err(error) => Err(error.clone()),
    };
    if let Err(error) = written {
        editor.lod.impostor_error = Some(error);
        return;
    }
    editor.lod.impostor_error = None;

    let lod = LodAssetDef::path_for(&target.source);
    let index = editor.project.lod(&lod, &target.source, target.scene);
    let doc = &mut editor.project.lods[index];
    if is_prefab(&target.source) {
        // a prefab gets no levels of its own
        doc.seed = false;
    }
    let listed =
        doc.def.levels.iter().any(
            |level| matches!(&level.source, LodSource::Model { source, .. } if *source == path),
        );
    if listed {
        return;
    }
    let distance = match doc.def.levels.last() {
        Some(last) => last.distance * 2.0,
        None => mge_lod::auto_distances(baked.radius, 2)[1],
    };
    doc.checkpoint(false);
    doc.def.levels.push(LodLevelDef {
        distance,
        source: LodSource::Model {
            source: path,
            scene: 0,
        },
    });
    doc.settle();
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use bevy::asset::LoadState;
    use bevy::prelude::*;
    use bevy::world_serialization::WorldAsset;
    use mge_format::{
        EntityId, MeshDef, ModelDef, OverridePatch, PrefabInstanceDef, PrefabOverride, TransformDef,
    };
    use mge_lod::impostor;

    use super::*;

    #[test]
    fn a_baked_file_loads_as_a_model() {
        let root = std::env::temp_dir().join(format!("mge_impostor_loads_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cards = impostor::cards(Vec3::ZERO, Vec3::new(1.0, 2.0, 1.0), 2, false);
        // rows as the graphics card hands them out, padded to 256 bytes
        let picture = |pixel: [u8; 4]| {
            let mut data = Vec::new();
            for _ in 0..64 {
                let mut row = pixel.repeat(128);
                row.resize(768, 0);
                data.extend(row);
            }
            data
        };
        let pictures = [picture([200, 100, 50, 255]), picture([128, 128, 255, 255])];
        let recipe = Recipe {
            cards: 2,
            size: 64,
            normals: true,
            top: false,
            ..default()
        };
        let file = build(&cards, 64, &pictures, &recipe).unwrap();
        assert_eq!(impostor::recipe(&file), Some(recipe));
        std::fs::write(root.join("tree.impostor.glb"), file).unwrap();

        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: root.to_string_lossy().into_owned(),
                ..default()
            },
            bevy::world_serialization::WorldSerializationPlugin,
            bevy::gltf::GltfPlugin::default(),
        ))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>()
        .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>();
        app.finish();
        app.cleanup();
        let server = app.world().resource::<AssetServer>().clone();
        let scene: Handle<WorldAsset> =
            server.load(bevy::gltf::GltfAssetLabel::Scene(0).from_asset("tree.impostor.glb"));
        let start = Instant::now();
        loop {
            match server.load_state(&scene) {
                LoadState::Loaded => break,
                LoadState::Failed(error) => panic!("{error}"),
                _ => {}
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out");
            app.update();
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = std::fs::remove_dir_all(&root);
        let meshes = app.world().resource::<Assets<Mesh>>();
        let vertices: usize = meshes.iter().map(|(_, mesh)| mesh.count_vertices()).sum();
        // two cards, each with a front and a back
        assert_eq!(vertices, 16);
        assert!(
            meshes
                .iter()
                .all(|(_, mesh)| mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT))
        );
        // colours and normals
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 2);
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        assert!(
            materials
                .iter()
                .all(|(_, material)| material.normal_map_texture.is_some())
        );
    }

    #[test]
    fn the_padding_of_rows_is_left_out() {
        // two pixels a row, each row padded to twelve bytes
        let mut data = Vec::new();
        for row in 0..2u8 {
            data.extend([row, 1, 2, 255, row, 4, 5, 255]);
            data.extend([9; 4]);
        }
        let pixels = rows(&data, 2, 2).unwrap_or_default();
        assert_eq!(
            pixels,
            [0, 1, 2, 255, 0, 4, 5, 255, 1, 1, 2, 255, 1, 4, 5, 255]
        );
        // rows without padding come out as they are
        assert_eq!(rows(&pixels, 2, 2).unwrap_or_default(), pixels);
    }

    #[test]
    fn pictures_that_are_still_empty_are_taken_again() {
        let cards = impostor::cards(Vec3::ZERO, Vec3::ONE, 1, false);
        let empty = vec![0u8; 64 * 256];
        assert_eq!(
            build(&cards, 64, &[empty], &Recipe::default()),
            Err(Flaw::Empty)
        );
        assert!(matches!(
            build(&cards, 64, &[vec![0u8; 16]], &Recipe::default()),
            Err(Flaw::Broken(_))
        ));
    }

    #[test]
    fn the_models_of_a_prefab_stand_where_their_parents_put_them() {
        let mut parent = EntityDef::new(EntityId(1), "parent");
        parent.transform.translation = Vec3::new(10.0, 0.0, 0.0);
        parent.transform.scale = Vec3::splat(2.0);
        let mut child = EntityDef::new(EntityId(2), "child");
        child.parent = Some(EntityId(1));
        child.transform.translation = Vec3::new(1.0, 0.0, 0.0);
        child.components = vec![ComponentDef::Model(ModelDef {
            source: "models/tree.glb".into(),
            scene: 1,
        })];
        let mut ball = EntityDef::new(EntityId(3), "ball");
        ball.components = vec![ComponentDef::Mesh(MeshDef {
            shape: MeshShape::Sphere { radius: 1.0 },
            material: None,
            cast_shadows: true,
        })];
        let inner = vec![parent, child, ball];

        // a prefab that places the one above, and itself to never end
        let mut placed = EntityDef::new(EntityId(1), "placed");
        placed.transform.translation = Vec3::new(0.0, 5.0, 0.0);
        placed.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: "inner.prefab.ron".into(),
            overrides: vec![PrefabOverride {
                path: Vec::new(),
                target: EntityId(3),
                patch: OverridePatch::Transform(TransformDef {
                    translation: Vec3::new(0.0, 0.0, 3.0),
                    ..Default::default()
                }),
            }],
        })];
        let mut again = EntityDef::new(EntityId(2), "again");
        again.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: "outer.prefab.ron".into(),
            overrides: Vec::new(),
        })];
        let outer = vec![placed];
        let looped = vec![outer[0].clone(), again];
        let find = |path: &AssetRef| match path.as_str() {
            "inner.prefab.ron" => Some(inner.as_slice()),
            "outer.prefab.ron" => Some(looped.as_slice()),
            _ => None,
        };

        let mut found = Found::default();
        prefab_parts(&find, &outer, Transform::IDENTITY, 0, &mut found);
        assert_eq!(found.prefabs, ["inner.prefab.ron".into()]);
        assert_eq!(found.parts.len(), 2);
        assert_eq!(found.parts[0].0, Part::Model("models/tree.glb".into(), 1));
        assert_eq!(found.parts[0].1.translation, Vec3::new(12.0, 5.0, 0.0));
        assert_eq!(found.parts[0].1.scale, Vec3::splat(2.0));
        assert_eq!(
            found.parts[1].0,
            Part::Mesh(MeshShape::Sphere { radius: 1.0 }, None)
        );
        assert_eq!(found.parts[1].1.translation, Vec3::new(0.0, 5.0, 3.0));

        // a prefab that places itself ends at some depth
        let mut found = Found::default();
        prefab_parts(&find, &looped, Transform::IDENTITY, 0, &mut found);
        assert_eq!(found.parts.len(), 2 * usize::from(MAX_DEPTH));
    }

    #[test]
    fn settings_are_kept_next_to_the_impostor() {
        assert_eq!(
            setup_path(&"models/tree.glb".into()),
            "models/tree.impostor.ron"
        );
        let text = ron::ser::to_string_pretty(
            &Setup {
                cards: 3,
                top: true,
                ..default()
            },
            default(),
        )
        .unwrap();
        let back: Setup = ron::from_str(&text).unwrap();
        assert_eq!(
            (back.cards, back.size, back.normals, back.top),
            (3, 256, true, true)
        );
        // settings that are added later fall back to their defaults
        assert_eq!(ron::from_str::<Setup>("(cards: 4)").unwrap().cards, 4);
    }

    #[test]
    fn impostors_are_named_after_what_they_show() {
        assert_eq!(
            path_for(&"models/tree.glb".into()).as_str(),
            "models/tree.impostor.glb"
        );
        assert!(is_prefab(&"prefabs/grove.prefab.ron".into()));
        assert!(!is_prefab(&"models/tree.glb".into()));
    }
}
