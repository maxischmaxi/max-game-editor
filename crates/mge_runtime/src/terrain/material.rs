//! Material of terrain tiles: the textures of all layers packed into arrays.

use bevy::{
    asset::{LoadState, RenderAssetUsages},
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat, TextureViewDescriptor,
        TextureViewDimension,
    },
    shader::ShaderRef,
    tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future},
};
use mge_format::{MAX_TERRAIN_LAYERS, MaterialDef};

use super::sync::{MgeTerrain, TerrainSurface};
use crate::assets::MgeMaterial;
use crate::mipmaps::mip_chain;
use crate::shader_material::MgeShaderMaterial;

/// The material every terrain tile is drawn with.
pub type MgeTerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainExt>;

/// Largest edge of the slices of the layer textures.
pub const MAX_LAYER_TEXTURE_SIZE: u32 = 1024;

/// Weight weak layers lose with fast materials, so fewer layers are read per pixel.
const FAST_LAYER_CUT: f32 = 0.12;

const SHADER: &str = "embedded://mge_runtime/terrain.wesl";

#[derive(ShaderType, Clone, Debug, Default, PartialEq)]
pub struct TerrainParams {
    /// Tint of every layer, alpha holds its repeats per world unit.
    pub color: [Vec4; MAX_TERRAIN_LAYERS],
    /// Roughness and metallic of every layer.
    pub surface: [Vec4; MAX_TERRAIN_LAYERS],
    /// x: a layer has a normal map, y: a layer has a surface map, z: weight weak layers lose.
    pub flags: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
pub struct TerrainExt {
    #[uniform(100)]
    pub params: TerrainParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub color: Option<Handle<Image>>,
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub normal: Option<Handle<Image>>,
    /// Occlusion in red, roughness in green, metallic in blue.
    #[texture(105, dimension = "2d_array")]
    #[sampler(106)]
    pub surface: Option<Handle<Image>>,
}

impl MaterialExtension for TerrainExt {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }
}

/// The material of a terrain and what it was built from.
#[derive(Component, Default)]
pub struct TerrainLook {
    pub material: Option<Handle<MgeTerrainMaterial>>,
    /// Textures of every layer the arrays were built from.
    sources: Option<Vec<LayerImages>>,
    task: Option<(Vec<LayerImages>, Task<Arrays>)>,
    stale: bool,
}

impl TerrainLook {
    /// The texture arrays of the layers are still being built.
    pub fn is_building(&self) -> bool {
        self.task.is_some() || self.stale
    }
}

/// Base color, normal, metallic-roughness and occlusion texture of a layer.
type LayerImages = [Option<AssetId<Image>>; 4];

pub(crate) fn plugin(app: &mut App) {
    app.add_plugins(MaterialPlugin::<MgeTerrainMaterial>::default())
        .add_systems(PostUpdate, sync_look.after(super::sync::sync_terrain));
}

/// Pixels of the first level of an rgba image.
#[derive(Clone)]
struct Pixels {
    data: Vec<u8>,
    width: u32,
    height: u32,
}

impl Pixels {
    fn of(image: &Image) -> Option<Self> {
        let descriptor = &image.texture_descriptor;
        let rgba = matches!(
            descriptor.format,
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
        );
        let size = descriptor.size;
        let len = (size.width * size.height * 4) as usize;
        let data = image.data.as_ref()?;
        (rgba && size.depth_or_array_layers == 1 && len > 0 && data.len() >= len).then(|| Self {
            data: data[..len].to_vec(),
            width: size.width,
            height: size.height,
        })
    }
}

#[derive(Default)]
struct LayerSource {
    color: Option<Pixels>,
    normal: Option<Pixels>,
    metallic_roughness: Option<Pixels>,
    occlusion: Option<Pixels>,
}

struct Arrays {
    /// Edge of the color, normal and surface slices.
    sizes: [u32; 3],
    layers: u32,
    color: Vec<u8>,
    normal: Vec<u8>,
    surface: Vec<u8>,
}

/// Square pixels of the wanted size: halved while too large, then stretched.
fn fit(pixels: Pixels, size: u32, srgb: bool) -> Vec<u8> {
    let Pixels {
        data,
        mut width,
        mut height,
    } = pixels;
    if width == size && height == size {
        return data;
    }
    let chain = mip_chain(data, width, height, srgb);
    let mut start = 0;
    while width >= size * 2 && height >= size * 2 {
        start += (width * height * 4) as usize;
        (width, height) = (width / 2, height / 2);
    }
    let texel = |x: u32, y: u32, channel: usize| {
        f32::from(chain[start + ((y * width + x) * 4) as usize + channel])
    };
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // textures repeat, so the border wraps around
            let u = (x as f32 + 0.5) * width as f32 / size as f32 - 0.5;
            let v = (y as f32 + 0.5) * height as f32 / size as f32 - 0.5;
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let wrap = |value: f32, edge: u32| (value as i64).rem_euclid(i64::from(edge)) as u32;
            let (x1, y1) = (wrap(x0 + 1.0, width), wrap(y0 + 1.0, height));
            let (x0, y0) = (wrap(x0, width), wrap(y0, height));
            for channel in 0..4 {
                let top = texel(x0, y0, channel) * (1.0 - fx) + texel(x1, y0, channel) * fx;
                let bottom = texel(x0, y1, channel) * (1.0 - fx) + texel(x1, y1, channel) * fx;
                out.push((top * (1.0 - fy) + bottom * fy).round() as u8);
            }
        }
    }
    out
}

/// One slice with all its mip levels per layer, layer after layer.
fn build_arrays(layers: Vec<LayerSource>) -> Arrays {
    // every array only gets as large as its own textures need
    let limit = crate::terrain_texture_size();
    let edge = |maps: &dyn Fn(&LayerSource) -> [Option<&Pixels>; 2]| {
        layers
            .iter()
            .flat_map(maps)
            .flatten()
            .map(|pixels| pixels.width.max(pixels.height))
            .max()
            .unwrap_or(1)
            .next_power_of_two()
            .min(limit)
    };
    let sizes = [
        edge(&|layer| [layer.color.as_ref(), None]),
        edge(&|layer| [layer.normal.as_ref(), None]),
        edge(&|layer| [layer.metallic_roughness.as_ref(), layer.occlusion.as_ref()]),
    ];
    let plain = |color: [u8; 4], size: u32| color.repeat((size * size) as usize);
    let mut arrays = Arrays {
        sizes,
        layers: layers.len() as u32,
        color: Vec::new(),
        normal: Vec::new(),
        surface: Vec::new(),
    };
    let [color_size, normal_size, surface_size] = sizes;
    for layer in layers {
        let color = match layer.color {
            Some(pixels) => fit(pixels, color_size, true),
            None => plain([255; 4], color_size),
        };
        let normal = match layer.normal {
            Some(pixels) => fit(pixels, normal_size, false),
            None => plain([128, 128, 255, 255], normal_size),
        };
        let mut surface = match layer.metallic_roughness {
            Some(pixels) => fit(pixels, surface_size, false),
            None => plain([255; 4], surface_size),
        };
        let occlusion = layer
            .occlusion
            .map(|pixels| fit(pixels, surface_size, false));
        for (index, texel) in surface.chunks_exact_mut(4).enumerate() {
            texel[0] = occlusion.as_ref().map_or(255, |data| data[index * 4]);
        }
        arrays
            .color
            .extend(mip_chain(color, color_size, color_size, true));
        arrays
            .normal
            .extend(mip_chain(normal, normal_size, normal_size, false));
        arrays
            .surface
            .extend(mip_chain(surface, surface_size, surface_size, false));
    }
    arrays
}

fn array_image(data: Vec<u8>, size: u32, layers: u32, format: TextureFormat) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        TextureDimension::D2,
        &[0; 4],
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = 32 - size.leading_zeros();
    // a single layer would otherwise be bound as a plain texture
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        anisotropy_clamp: crate::anisotropy(),
        ..ImageSamplerDescriptor::linear()
    });
    image
}

/// Numbers and textures of every layer of a terrain.
fn describe(
    terrain: &MgeTerrain,
    materials: &Assets<MgeMaterial>,
    standards: &Assets<StandardMaterial>,
    customs: &Assets<MgeShaderMaterial>,
) -> (TerrainParams, Vec<[Option<Handle<Image>>; 4]>) {
    let mut params = TerrainParams::default();
    let mut images = Vec::new();
    let count = terrain.def.layers.len().clamp(1, MAX_TERRAIN_LAYERS);
    for index in 0..count {
        let layer = terrain.def.layers.get(index);
        let repeats = 1.0 / layer.map_or(4.0, |layer| layer.size.max(0.01));
        let material = terrain
            .materials
            .get(index)
            .and_then(|handle| materials.get(handle.as_ref()?));
        let (mut tint, mut surface, mut textures) = (
            Vec3::splat(0.35),
            Vec4::new(0.9, 0.0, 0.0, 0.0),
            [None, None, None, None],
        );
        if let Some(material) = material {
            let custom = material
                .custom
                .as_ref()
                .and_then(|handle| customs.get(handle));
            let standard = standards.get(&material.standard);
            if let Some(base) = custom.map(|custom| &custom.base).or(standard) {
                let color = base.base_color.to_linear();
                tint = Vec3::new(color.red, color.green, color.blue);
                surface = Vec4::new(base.perceptual_roughness, base.metallic, 0.0, 0.0);
            }
            textures = match (&material.def, custom, standard) {
                // the surface shader keeps the textures in its own slots
                (MaterialDef::Standard(_), Some(custom), _) => {
                    let ext = &custom.extension;
                    [
                        ext.texture_0.clone(),
                        ext.texture_4.clone(),
                        ext.texture_2.clone(),
                        ext.texture_3.clone(),
                    ]
                }
                (MaterialDef::Standard(_), None, Some(standard)) => [
                    standard.base_color_texture.clone(),
                    standard.normal_map_texture.clone(),
                    standard.metallic_roughness_texture.clone(),
                    standard.occlusion_texture.clone(),
                ],
                _ => [None, None, None, None],
            };
        }
        params.color[index] = tint.extend(repeats);
        params.surface[index] = surface;
        if textures[1].is_some() {
            params.flags.x = 1.0;
        }
        if textures[2].is_some() || textures[3].is_some() {
            params.flags.y = 1.0;
        }
        images.push(textures);
    }
    if crate::fast_materials() {
        params.flags.z = FAST_LAYER_CUT;
    }
    (params, images)
}

#[allow(clippy::too_many_arguments)]
fn sync_look(
    mut commands: Commands,
    server: Res<AssetServer>,
    mut terrains: Query<(Ref<MgeTerrain>, &mut TerrainLook)>,
    surfaces: Query<(Entity, &TerrainSurface), Without<MeshMaterial3d<MgeTerrainMaterial>>>,
    materials: Res<Assets<MgeMaterial>>,
    standards: Res<Assets<StandardMaterial>>,
    customs: Res<Assets<MgeShaderMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut looks: ResMut<Assets<MgeTerrainMaterial>>,
    mut events: MessageReader<AssetEvent<MgeMaterial>>,
) {
    let changed: Vec<AssetId<MgeMaterial>> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Added { id }
            | AssetEvent::Modified { id }
            | AssetEvent::LoadedWithDependencies { id } => Some(*id),
            _ => None,
        })
        .collect();
    for (terrain, mut look) in &mut terrains {
        let uses = |id: &AssetId<MgeMaterial>| {
            terrain
                .materials
                .iter()
                .flatten()
                .any(|handle| handle.id() == *id)
        };
        if terrain.is_changed() || look.material.is_none() || changed.iter().any(uses) {
            look.stale = true;
        }
        if look.stale && look.task.is_none() {
            let (params, handles) = describe(&terrain, &materials, &standards, &customs);
            let loading = |id: AssetId<Image>| {
                images.get(id).is_none()
                    && matches!(server.get_load_state(id), Some(LoadState::Loading))
            };
            let waiting = terrain.materials.iter().flatten().any(|handle| {
                materials.get(handle).is_none()
                    && matches!(server.get_load_state(handle), Some(LoadState::Loading))
            }) || handles
                .iter()
                .flatten()
                .flatten()
                .any(|handle| loading(handle.id()));
            if !waiting {
                look.stale = false;
                let ids: Vec<LayerImages> = handles
                    .iter()
                    .map(|layer| layer.clone().map(|handle| handle.map(|handle| handle.id())))
                    .collect();
                let same = look.material.is_some() && look.sources.as_ref() == Some(&ids);
                match same {
                    // only numbers changed, the arrays stay
                    true => {
                        if let Some(mut material) = look
                            .material
                            .as_ref()
                            .and_then(|handle| looks.get_mut(handle))
                            && material.extension.params != params
                        {
                            material.extension.params = params;
                        }
                    }
                    _ => {
                        let pixels = |handle: &Option<Handle<Image>>| {
                            Pixels::of(images.get(handle.as_ref()?)?)
                        };
                        let sources: Vec<LayerSource> = handles
                            .iter()
                            .map(
                                |[color, normal, metallic_roughness, occlusion]| LayerSource {
                                    color: pixels(color),
                                    normal: pixels(normal),
                                    metallic_roughness: pixels(metallic_roughness),
                                    occlusion: pixels(occlusion),
                                },
                            )
                            .collect();
                        if look.material.is_none() {
                            // something to draw with until the textures are packed
                            look.material = Some(looks.add(MgeTerrainMaterial {
                                base: StandardMaterial::default(),
                                extension: TerrainExt {
                                    params: params.clone(),
                                    ..default()
                                },
                            }));
                        } else if let Some(mut material) = look
                            .material
                            .as_ref()
                            .and_then(|handle| looks.get_mut(handle))
                        {
                            material.extension.params = params;
                        }
                        let task =
                            AsyncComputeTaskPool::get().spawn(async move { build_arrays(sources) });
                        look.task = Some((ids, task));
                    }
                }
            }
        }
        let done = look
            .task
            .as_mut()
            .and_then(|(_, task)| block_on(future::poll_once(task)));
        if let Some(arrays) = done {
            let (ids, _) = look.task.take().unwrap();
            look.sources = Some(ids);
            let Arrays {
                sizes,
                layers,
                color,
                normal,
                surface,
            } = arrays;
            let color = images.add(array_image(
                color,
                sizes[0],
                layers,
                TextureFormat::Rgba8UnormSrgb,
            ));
            let normal = images.add(array_image(
                normal,
                sizes[1],
                layers,
                TextureFormat::Rgba8Unorm,
            ));
            let surface = images.add(array_image(
                surface,
                sizes[2],
                layers,
                TextureFormat::Rgba8Unorm,
            ));
            if let Some(mut material) = look
                .material
                .as_ref()
                .and_then(|handle| looks.get_mut(handle))
            {
                material.extension.color = Some(color);
                material.extension.normal = Some(normal);
                material.extension.surface = Some(surface);
            }
        }
    }
    for (entity, surface) in &surfaces {
        if let Ok((_, look)) = terrains.get(surface.terrain)
            && let Some(material) = &look.material
        {
            commands
                .entity(entity)
                .try_insert(MeshMaterial3d(material.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(color: [u8; 4], size: u32) -> Pixels {
        Pixels {
            data: color.repeat((size * size) as usize),
            width: size,
            height: size,
        }
    }

    #[test]
    fn arrays_fit_their_own_textures_and_carry_their_mips() {
        let arrays = build_arrays(vec![
            LayerSource {
                color: Some(solid([10, 20, 30, 255], 8)),
                ..default()
            },
            LayerSource {
                color: Some(solid([200, 100, 50, 255], 2)),
                occlusion: Some(solid([40, 0, 0, 255], 4)),
                ..default()
            },
        ]);
        assert_eq!((arrays.sizes, arrays.layers), ([8, 1, 4], 2));
        // 8x8, 4x4, 2x2, 1x1
        let slice = (64 + 16 + 4 + 1) * 4;
        assert_eq!(arrays.color.len(), slice * 2);
        assert_eq!(arrays.color[..4], [10, 20, 30, 255]);
        assert_eq!(arrays.color[slice..slice + 4], [200, 100, 50, 255]);
        assert_eq!(arrays.color[slice * 2 - 4..], [200, 100, 50, 255]);
        // a layer without textures is flat and leaves the numbers alone
        assert_eq!(arrays.normal[..4], [128, 128, 255, 255]);
        assert_eq!(arrays.normal.len(), 4 * 2);
        // 4x4, 2x2, 1x1
        let slice = (16 + 4 + 1) * 4;
        assert_eq!(arrays.surface[..4], [255, 255, 255, 255]);
        assert_eq!(arrays.surface[slice..slice + 4], [40, 255, 255, 255]);
    }

    #[test]
    fn large_textures_are_capped() {
        let arrays = build_arrays(vec![LayerSource {
            color: Some(solid([9, 9, 9, 255], MAX_LAYER_TEXTURE_SIZE * 2)),
            ..default()
        }]);
        assert_eq!(arrays.sizes[0], MAX_LAYER_TEXTURE_SIZE);
        assert_eq!(arrays.color[..4], [9, 9, 9, 255]);
    }

    #[test]
    fn terrains_without_layers_get_one_plain_slice() {
        let arrays = build_arrays(vec![LayerSource::default()]);
        assert_eq!((arrays.sizes, arrays.layers), ([1; 3], 1));
        assert_eq!(arrays.color, [255; 4]);
    }
}
