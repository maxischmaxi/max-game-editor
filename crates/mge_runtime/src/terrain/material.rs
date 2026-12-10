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
    /// x: a layer has a normal map, y: a layer has a surface map, z: weight weak
    /// layers lose, w: the normal array carries roughness and occlusion as well.
    pub flags: Vec4,
    /// Where the texture of every layer starts, for the origin of the scene:
    /// layer `2i` in x and y of `shift[i]`, layer `2i + 1` in z and w.
    pub shift: [Vec4; MAX_TERRAIN_LAYERS / 2],
}

impl TerrainParams {
    /// The texture offsets for the scene's origin at `origin`, worked out
    /// in double precision so a far origin does not blur them.
    pub fn shifted(&self, origin: bevy::math::DVec3) -> [Vec4; MAX_TERRAIN_LAYERS / 2] {
        let mut shift = [Vec4::ZERO; MAX_TERRAIN_LAYERS / 2];
        for (layer, color) in self.color.iter().enumerate() {
            let scale = f64::from(color.w);
            let x = (origin.x * scale).rem_euclid(1.0) as f32;
            let z = (origin.z * scale).rem_euclid(1.0) as f32;
            let slot = &mut shift[layer / 2];
            match layer % 2 {
                0 => (slot.x, slot.y) = (x, z),
                _ => (slot.z, slot.w) = (x, z),
            }
        }
        shift
    }
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
pub struct TerrainExt {
    #[uniform(100)]
    pub params: TerrainParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub color: Option<Handle<Image>>,
    /// Packed, it has roughness in blue and occlusion in alpha.
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub normal: Option<Handle<Image>>,
    /// Occlusion in red, roughness in green, metallic in blue. Not there when packed.
    #[texture(105, dimension = "2d_array")]
    #[sampler(106)]
    pub surface: Option<Handle<Image>>,
}

impl MaterialExtension for TerrainExt {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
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
    /// The images being taken over a few frames, before the task starts.
    gather: Option<Gather>,
    /// Metallic of every layer's texture, while the arrays are packed.
    packed: Option<Vec<f32>>,
    /// Layers whose metallic was zero when the arrays were built.
    inert: Vec<bool>,
    /// The numbers of the layers before the packed metallic is put in.
    raw: Option<TerrainParams>,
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
        .add_systems(
            PostUpdate,
            (sync_look.after(super::sync::sync_terrain), follow_origin).chain(),
        );
}

/// Every terrain material starts its textures where the origin says.
fn follow_origin(
    origin: Option<Res<crate::origin::WorldOrigin>>,
    mut looks: ResMut<Assets<MgeTerrainMaterial>>,
) {
    let offset = origin.map_or(bevy::math::DVec3::ZERO, |origin| origin.offset());
    let stale: Vec<AssetId<MgeTerrainMaterial>> = (looks.iter())
        .filter(|(_, look)| look.extension.params.shift != look.extension.params.shifted(offset))
        .map(|(id, _)| id)
        .collect();
    for id in stale {
        if let Some(mut look) = looks.get_mut(id) {
            let params = &mut look.extension.params;
            params.shift = params.shifted(offset);
        }
    }
}

/// Pixels of the first level of an rgba image.
#[derive(Clone)]
struct Pixels {
    data: Vec<u8>,
    width: u32,
    height: u32,
}

/// The bytes of the first level of an image as they are, made [`Pixels`]
/// away from the frame.
struct Raw {
    data: Vec<u8>,
    width: u32,
    height: u32,
    /// Bytes a channel has.
    wide: usize,
}

impl Raw {
    fn of(image: &Image) -> Option<Self> {
        let descriptor = &image.texture_descriptor;
        // bytes a channel has, sixteen bits are what many normal maps come with
        let wide = match descriptor.format {
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => 1,
            TextureFormat::Rgba16Unorm => 2,
            _ => return None,
        };
        let size = descriptor.size;
        let len = (size.width * size.height * 4) as usize * wide;
        let data = image.data.as_ref()?;
        if size.depth_or_array_layers != 1 || len == 0 || data.len() < len {
            return None;
        }
        Some(Self {
            data: data[..len].to_vec(),
            width: size.width,
            height: size.height,
            wide,
        })
    }

    fn pixels(self) -> Pixels {
        let data = match self.wide {
            1 => self.data,
            // the high byte of every channel
            _ => self
                .data
                .chunks_exact(2)
                .map(|channel| channel[1])
                .collect(),
        };
        Pixels {
            data,
            width: self.width,
            height: self.height,
        }
    }
}

impl Pixels {
    #[cfg(test)]
    fn of(image: &Image) -> Option<Self> {
        Raw::of(image).map(Raw::pixels)
    }
}

/// Milliseconds a frame may spend copying the images of a terrain.
const GATHER_BUDGET_MS: f32 = 3.0;

/// The images of the layers, copied a few a frame: a terrain with many big
/// textures would otherwise stop one frame for all of them.
struct Gather {
    ids: Vec<LayerImages>,
    handles: Vec<[Option<Handle<Image>>; 4]>,
    inert: Vec<bool>,
    done: Vec<RawLayer>,
    /// The image of the layer at `done.len()` copied next.
    part: usize,
    current: [Option<Raw>; 4],
}

impl Gather {
    /// Copies images until the budget is spent, true when all are there.
    fn step(&mut self, images: &Assets<Image>) -> bool {
        let start = std::time::Instant::now();
        while self.done.len() < self.handles.len() {
            let layer = self.done.len();
            let handle = &self.handles[layer][self.part];
            self.current[self.part] =
                (handle.as_ref()).and_then(|handle| Raw::of(images.get(handle)?));
            self.part += 1;
            if self.part == 4 {
                let [color, normal, metallic_roughness, occlusion] =
                    std::mem::take(&mut self.current);
                self.done.push(RawLayer {
                    color,
                    normal,
                    metallic_roughness,
                    occlusion,
                    inert: self.inert[layer],
                });
                self.part = 0;
            }
            if start.elapsed().as_secs_f32() * 1000.0 > GATHER_BUDGET_MS {
                break;
            }
        }
        self.done.len() == self.handles.len()
    }
}

/// What a layer is made of, as it is taken from the images.
struct RawLayer {
    color: Option<Raw>,
    normal: Option<Raw>,
    metallic_roughness: Option<Raw>,
    occlusion: Option<Raw>,
    inert: bool,
}

impl RawLayer {
    fn source(self) -> LayerSource {
        LayerSource {
            color: self.color.map(Raw::pixels),
            normal: self.normal.map(Raw::pixels),
            metallic_roughness: self.metallic_roughness.map(Raw::pixels),
            occlusion: self.occlusion.map(Raw::pixels),
            inert: self.inert,
        }
    }
}

#[derive(Default)]
struct LayerSource {
    color: Option<Pixels>,
    normal: Option<Pixels>,
    metallic_roughness: Option<Pixels>,
    occlusion: Option<Pixels>,
    /// The layer's metallic is zero, so that of its texture changes nothing.
    inert: bool,
}

struct Arrays {
    /// Edge of the color, normal and surface slices.
    sizes: [u32; 3],
    layers: u32,
    color: Vec<u8>,
    normal: Vec<u8>,
    surface: Vec<u8>,
    /// Set when no layer has a metallic that changes over its texture: its
    /// metallic per layer. The surface went into the normal slices then, with
    /// roughness in blue and occlusion in alpha, and one read a layer is saved.
    packed: Option<Vec<f32>>,
}

/// Metallic of a surface texture that has the same everywhere.
fn flat_metallic(pixels: &Pixels) -> Option<f32> {
    let mut blues = pixels.data.chunks_exact(4).map(|texel| texel[2]);
    let first = blues.next()?;
    let (low, high) = blues.fold((first, first), |(low, high), blue| {
        (low.min(blue), high.max(blue))
    });
    // what compression leaves of a flat channel
    (high - low <= 2).then(|| (f32::from(low) + f32::from(high)) / 510.0)
}

/// Moves the numbers of packed arrays into the parameters.
fn with_packed(mut params: TerrainParams, packed: Option<&Vec<f32>>) -> TerrainParams {
    if let Some(metallic) = packed {
        for (surface, metallic) in params.surface.iter_mut().zip(metallic) {
            surface.y *= metallic;
        }
        params.flags.w = 1.0;
    }
    params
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
    let packed: Option<Vec<f32>> = layers
        .iter()
        .map(|layer| match &layer.metallic_roughness {
            Some(pixels) if !layer.inert => flat_metallic(pixels),
            _ => Some(1.0),
        })
        .collect();
    let mut sizes = sizes;
    if packed.is_some() {
        // one array holds both, as sharp as the sharper of them
        sizes[1] = sizes[1].max(sizes[2]);
        sizes[2] = sizes[1];
    }
    let mut arrays = Arrays {
        sizes,
        layers: layers.len() as u32,
        color: Vec::new(),
        normal: Vec::new(),
        surface: Vec::new(),
        packed,
    };
    let [color_size, normal_size, surface_size] = sizes;
    for layer in layers {
        let color = match layer.color {
            Some(pixels) => fit(pixels, color_size, true),
            None => plain([255; 4], color_size),
        };
        let mut normal = match layer.normal {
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
        if arrays.packed.is_some() {
            for (normal, surface) in normal.chunks_exact_mut(4).zip(surface.chunks_exact(4)) {
                // the shader only reads x and y of the normal
                normal[2] = surface[1];
                normal[3] = surface[0];
            }
        } else {
            arrays
                .surface
                .extend(mip_chain(surface, surface_size, surface_size, false));
        }
        arrays
            .color
            .extend(mip_chain(color, color_size, color_size, true));
        arrays
            .normal
            .extend(mip_chain(normal, normal_size, normal_size, false));
    }
    arrays
}

fn array_image(data: Vec<u8>, size: u32, layers: u32, format: TextureFormat) -> Image {
    let anisotropy = match format {
        TextureFormat::Rgba8UnormSrgb => crate::anisotropy(),
        _ => crate::data_anisotropy(),
    };
    // the data is there already, filling it first would be a second copy
    let mut image = Image::new_uninit(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: layers,
        },
        TextureDimension::D2,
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
        anisotropy_clamp: anisotropy,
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
        if look.stale && look.task.is_none() && look.gather.is_none() {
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
                look.raw = Some(params.clone());
                let ids: Vec<LayerImages> = handles
                    .iter()
                    .map(|layer| layer.clone().map(|handle| handle.map(|handle| handle.id())))
                    .collect();
                let inert: Vec<bool> = params
                    .surface
                    .iter()
                    .map(|surface| surface.y == 0.0)
                    .collect();
                // a layer that turns metallic needs the texture it was packed without
                let same = look.material.is_some()
                    && look.sources.as_ref() == Some(&ids)
                    && look.inert == inert;
                match same {
                    // only numbers changed, the arrays stay
                    true => {
                        if let Some(mut material) = look
                            .material
                            .as_ref()
                            .and_then(|handle| looks.get_mut(handle))
                        {
                            let params = with_packed(params, look.packed.as_ref());
                            if material.extension.params != params {
                                material.extension.params = params;
                            }
                        }
                    }
                    _ => {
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
                            // the arrays in use stay as they are until the new ones are built
                            material.extension.params = with_packed(params, look.packed.as_ref());
                        }
                        look.gather = Some(Gather {
                            ids,
                            handles,
                            inert: inert.clone(),
                            done: Vec::new(),
                            part: 0,
                            current: default(),
                        });
                        look.inert = inert;
                    }
                }
            }
        }
        if let Some(gather) = look.gather.as_mut() {
            let _span = info_span!("terrain_look_gather").entered();
            if gather.step(&images) {
                let Gather { ids, done, .. } = look.gather.take().unwrap();
                let task = AsyncComputeTaskPool::get().spawn(async move {
                    build_arrays(done.into_iter().map(RawLayer::source).collect())
                });
                look.task = Some((ids, task));
            }
        }
        let done = look
            .task
            .as_mut()
            .and_then(|(_, task)| block_on(future::poll_once(task)));
        if let Some(arrays) = done {
            let _span = info_span!("terrain_look_arrays").entered();
            let (ids, _) = look.task.take().unwrap();
            look.sources = Some(ids);
            let Arrays {
                sizes,
                layers,
                color,
                normal,
                surface,
                packed,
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
            let surface = packed.is_none().then(|| {
                images.add(array_image(
                    surface,
                    sizes[2],
                    layers,
                    TextureFormat::Rgba8Unorm,
                ))
            });
            look.packed = packed;
            if let Some(mut material) = look
                .material
                .as_ref()
                .and_then(|handle| looks.get_mut(handle))
            {
                material.extension.color = Some(color);
                material.extension.normal = Some(normal);
                material.extension.surface = surface;
                // the numbers go with the arrays they were made for, from the
                // raw ones: a packed metallic of 0 could not be divided out
                let params =
                    (look.raw.clone()).unwrap_or_else(|| material.extension.params.clone());
                material.extension.params = with_packed(params, look.packed.as_ref());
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

    #[test]
    fn a_layer_looks_the_same_after_the_scene_moved() {
        use bevy::math::{DVec2, DVec3};
        let mut params = TerrainParams::default();
        // repeats every 3 m and every 7 m, neither divides 64
        params.color[0].w = 1.0 / 3.0;
        params.color[3].w = 1.0 / 7.0;
        // what the shader does: the place in the scene times the scale, plus the shift
        let uv = |scene: Vec2, origin: DVec3, layer: usize| {
            let pair = params.shifted(origin)[layer / 2];
            let shift = match layer % 2 {
                0 => Vec2::new(pair.x, pair.y),
                _ => Vec2::new(pair.z, pair.w),
            };
            scene * params.color[layer].w + shift
        };
        let scene = Vec2::new(70.25, -11.5);
        for origin in [
            DVec3::ZERO,
            DVec3::new(64.0, 0.0, -128.0),
            DVec3::new(1.0e6, 0.0, 3.2e5),
        ] {
            let world = scene.as_dvec2() + DVec2::new(origin.x, origin.z);
            for layer in [0, 3] {
                let expected = world * f64::from(params.color[layer].w);
                // only where in the pattern counts, whole repeats do not
                let off = (uv(scene, origin, layer).as_dvec2() - expected).rem_euclid(DVec2::ONE);
                let off = off.min(DVec2::ONE - off);
                assert!(off.max_element() < 1e-4, "layer {layer} at {origin}: {off}");
            }
        }
    }

    fn solid(color: [u8; 4], size: u32) -> Pixels {
        Pixels {
            data: color.repeat((size * size) as usize),
            width: size,
            height: size,
        }
    }

    #[test]
    fn pixels_of_sixteen_bits_keep_their_high_bytes() {
        let size = Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        };
        let data = vec![0x34, 0x12, 0xff, 0x80, 0x00, 0xff, 0xff, 0xff];
        let image = Image::new(
            size,
            TextureDimension::D2,
            data,
            TextureFormat::Rgba16Unorm,
            RenderAssetUsages::all(),
        );
        assert_eq!(Pixels::of(&image).unwrap().data, [0x12, 0x80, 0xff, 0xff]);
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
        // no metallic changes over a texture, so the surface is packed into the normals
        assert_eq!((arrays.sizes, arrays.layers), ([8, 4, 4], 2));
        assert_eq!(arrays.packed, Some(vec![1.0, 1.0]));
        // 8x8, 4x4, 2x2, 1x1
        let slice = (64 + 16 + 4 + 1) * 4;
        assert_eq!(arrays.color.len(), slice * 2);
        assert_eq!(arrays.color[..4], [10, 20, 30, 255]);
        assert_eq!(arrays.color[slice..slice + 4], [200, 100, 50, 255]);
        assert_eq!(arrays.color[slice * 2 - 4..], [200, 100, 50, 255]);
        // 4x4, 2x2, 1x1: flat normal, roughness, occlusion
        let slice = (16 + 4 + 1) * 4;
        assert_eq!(arrays.normal.len(), slice * 2);
        assert_eq!(arrays.normal[..4], [128, 128, 255, 255]);
        assert_eq!(arrays.normal[slice..slice + 4], [128, 128, 255, 40]);
        assert!(arrays.surface.is_empty());
    }

    #[test]
    fn a_metallic_that_changes_keeps_the_surface_apart() {
        let mut surface = solid([0, 90, 10, 255], 4);
        surface.data[2] = 200;
        let layer = |inert| LayerSource {
            metallic_roughness: Some(Pixels {
                data: surface.data.clone(),
                ..surface
            }),
            inert,
            ..default()
        };
        let arrays = build_arrays(vec![layer(false)]);
        assert_eq!((arrays.sizes, arrays.packed.is_some()), ([1, 1, 4], false));
        assert_eq!(arrays.normal, [128, 128, 255, 255]);
        assert_eq!(arrays.surface[..4], [255, 90, 200, 255]);
        // a layer that is not metallic does not need the channel
        let arrays = build_arrays(vec![layer(true)]);
        assert_eq!((arrays.sizes, arrays.packed.is_some()), ([1, 4, 4], true));
        assert_eq!(arrays.normal[..4], [128, 128, 90, 255]);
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
