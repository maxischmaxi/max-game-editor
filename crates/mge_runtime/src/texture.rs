//! Textures with their mip chain stored in the file, so nothing is computed
//! at load time and the gpu gets every level with the first upload.

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, RenderAssetUsages};
use bevy::image::{
    ImageAddressMode, ImageFilterMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor,
};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDataOrder, TextureDimension, TextureFormat};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::assets::MgeLoadError;
use crate::mipmaps::{mip_chain, mip_levels};

/// Extension of baked textures.
pub const TEXTURE_EXTENSION: &str = "mgetex";

const MAGIC: &[u8; 4] = b"MGTX";
const VERSION: u8 = 2;
/// Files of the first version hold rgba8 and have no byte for it.
const HEADER_V1: usize = 14;
const HEADER: usize = 15;
/// Larger edges are refused, no gpu takes them anyway.
const MAX_EDGE: u32 = 16384;

/// Cleared when the gpu takes no block compressed textures, they are unpacked then.
static BLOCKS: AtomicBool = AtomicBool::new(true);

/// Says whether the gpu takes block compressed textures.
pub fn set_block_support(supported: bool) {
    BLOCKS.store(supported, Ordering::Relaxed);
}

pub(crate) fn find_block_support(device: Option<Res<bevy::render::renderer::RenderDevice>>) {
    if let Some(device) = device {
        let blocks = bevy::render::render_resource::WgpuFeatures::TEXTURE_COMPRESSION_BC;
        set_block_support(device.features().contains(blocks));
    }
}

/// How the pixels of a baked texture are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureCoding {
    Rgba8,
    /// Blocks of four channels.
    Bc7,
    /// Blocks of two channels, for normal maps.
    Bc5,
}

impl TextureCoding {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Rgba8),
            1 => Some(Self::Bc7),
            2 => Some(Self::Bc5),
            _ => None,
        }
    }

    fn byte(self) -> u8 {
        match self {
            Self::Rgba8 => 0,
            Self::Bc7 => 1,
            Self::Bc5 => 2,
        }
    }

    /// Bytes of one level.
    pub fn level_len(self, width: u32, height: u32) -> usize {
        let (width, height) = (width as usize, height as usize);
        match self {
            Self::Rgba8 => width * height * 4,
            Self::Bc7 | Self::Bc5 => width.div_ceil(4) * height.div_ceil(4) * 16,
        }
    }

    /// Blocks need a first level of whole blocks.
    pub fn fits(self, width: u32, height: u32) -> bool {
        self == Self::Rgba8 || (width.is_multiple_of(4) && height.is_multiple_of(4))
    }

    fn format(self, srgb: bool) -> TextureFormat {
        match (self, srgb) {
            (Self::Rgba8, true) => TextureFormat::Rgba8UnormSrgb,
            (Self::Rgba8, false) => TextureFormat::Rgba8Unorm,
            (Self::Bc7, true) => TextureFormat::Bc7RgbaUnormSrgb,
            (Self::Bc7, false) => TextureFormat::Bc7RgbaUnorm,
            (Self::Bc5, _) => TextureFormat::Bc5RgUnorm,
        }
    }
}

/// Sizes of all levels, largest first.
pub fn level_sizes(width: u32, height: u32) -> Vec<(u32, u32)> {
    let mut sizes = vec![(width, height)];
    let (mut width, mut height) = (width, height);
    while width > 1 || height > 1 {
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
        sizes.push((width, height));
    }
    sizes
}

/// Bytes of all levels of an image.
fn chain_len(coding: TextureCoding, width: u32, height: u32) -> usize {
    level_sizes(width, height)
        .into_iter()
        .map(|(width, height)| coding.level_len(width, height))
        .sum()
}

/// All levels of rgba8 pixels in one run, largest first.
pub fn texture_levels(rgba: Vec<u8>, width: u32, height: u32, srgb: bool) -> Option<Vec<u8>> {
    let fits = width > 0 && height > 0 && width <= MAX_EDGE && height <= MAX_EDGE;
    if !fits || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    Some(mip_chain(rgba, width, height, srgb))
}

/// File contents of a baked texture, made from all of its levels.
pub fn write_texture(
    coding: TextureCoding,
    chain: &[u8],
    width: u32,
    height: u32,
    srgb: bool,
) -> Option<Vec<u8>> {
    let fits = width > 0 && height > 0 && width <= MAX_EDGE && height <= MAX_EDGE;
    if !fits || !coding.fits(width, height) || chain.len() != chain_len(coding, width, height) {
        return None;
    }
    let mut file = Vec::with_capacity(HEADER + chain.len() / 2);
    file.extend_from_slice(MAGIC);
    file.push(VERSION);
    file.push(u8::from(srgb));
    file.extend_from_slice(&width.to_le_bytes());
    file.extend_from_slice(&height.to_le_bytes());
    file.push(coding.byte());
    file.extend(miniz_oxide::deflate::compress_to_vec(chain, 6));
    Some(file)
}

/// Rgba8 pixels of block compressed levels.
fn unpack(coding: TextureCoding, chain: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(chain_len(TextureCoding::Rgba8, width, height));
    let mut blocks = chain.chunks_exact(16);
    for (width, height) in level_sizes(width, height) {
        let (width, height) = (width as usize, height as usize);
        let start = pixels.len();
        pixels.resize(start + width * height * 4, 255);
        for by in 0..height.div_ceil(4) {
            for bx in 0..width.div_ceil(4) {
                let Some(block) = blocks.next() else {
                    return pixels;
                };
                let mut out = [255u8; 64];
                match coding {
                    TextureCoding::Bc5 => {
                        let mut pair = [0u8; 32];
                        bcdec_rs::bc5(block, &mut pair, 8, false);
                        for (texel, pair) in out.chunks_exact_mut(4).zip(pair.chunks_exact(2)) {
                            let x = f32::from(pair[0]) / 127.5 - 1.0;
                            let y = f32::from(pair[1]) / 127.5 - 1.0;
                            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
                            texel[0] = pair[0];
                            texel[1] = pair[1];
                            texel[2] = ((z * 0.5 + 0.5) * 255.0).round() as u8;
                        }
                    }
                    _ => bcdec_rs::bc7(block, &mut out, 16),
                }
                for y in 0..4.min(height - by * 4) {
                    let columns = 4.min(width - bx * 4);
                    let at = start + ((by * 4 + y) * width + bx * 4) * 4;
                    pixels[at..at + columns * 4]
                        .copy_from_slice(&out[y * 16..y * 16 + columns * 4]);
                }
            }
        }
    }
    pixels
}

/// File contents of a baked texture, made from rgba8 pixels.
///
/// `srgb` says whether the pixels are colors, data like normals is not.
pub fn bake_texture(rgba: Vec<u8>, width: u32, height: u32, srgb: bool) -> Option<Vec<u8>> {
    let fits = width > 0 && height > 0 && width <= MAX_EDGE && height <= MAX_EDGE;
    if !fits || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let chain = mip_chain(rgba, width, height, srgb);
    write_texture(TextureCoding::Rgba8, &chain, width, height, srgb)
}

/// The image of a baked texture, `None` for damaged files.
pub fn read_texture(file: &[u8]) -> Option<Image> {
    if file.len() < HEADER_V1 || &file[..4] != MAGIC {
        return None;
    }
    let (header, coding) = match file[4] {
        1 => (HEADER_V1, TextureCoding::Rgba8),
        VERSION => (HEADER, TextureCoding::from_byte(*file.get(14)?)?),
        _ => return None,
    };
    let srgb = file[5] != 0;
    let width = u32::from_le_bytes(file[6..10].try_into().ok()?);
    let height = u32::from_le_bytes(file[10..14].try_into().ok()?);
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return None;
    }
    if !coding.fits(width, height) {
        return None;
    }
    let len = chain_len(coding, width, height);
    let chain = miniz_oxide::inflate::decompress_to_vec_with_limit(&file[header..], len).ok()?;
    if chain.len() != len {
        return None;
    }
    let (coding, chain) = if coding != TextureCoding::Rgba8 && !BLOCKS.load(Ordering::Relaxed) {
        (TextureCoding::Rgba8, unpack(coding, &chain, width, height))
    } else {
        (coding, chain)
    };
    let format = coding.format(srgb);
    let mut image = Image::new_uninit(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        format,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.mip_level_count = mip_levels(width, height);
    image.data_order = TextureDataOrder::LayerMajor;
    image.data = Some(chain);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        anisotropy_clamp: crate::anisotropy(),
        ..ImageSamplerDescriptor::linear()
    });
    Some(image)
}

/// How a model wants its texture sampled, with the levels the file brings.
fn wanted_sampler(sampler: &mut ImageSamplerDescriptor, wanted: &ImageSamplerDescriptor) {
    sampler.address_mode_u = wanted.address_mode_u;
    sampler.address_mode_v = wanted.address_mode_v;
    sampler.address_mode_w = wanted.address_mode_w;
    sampler.mag_filter = wanted.mag_filter;
    // blocky textures stay blocky, anisotropy needs every filter linear
    if wanted.mag_filter == ImageFilterMode::Nearest {
        sampler.min_filter = ImageFilterMode::Nearest;
        sampler.anisotropy_clamp = 1;
    }
}

#[derive(TypePath, Default)]
pub struct MgeTextureLoader;

impl AssetLoader for MgeTextureLoader {
    type Asset = Image;
    /// Those of any image, a model asks for its textures with them. Only
    /// the sampler is taken, the file knows the rest itself.
    type Settings = ImageLoaderSettings;
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        settings: &ImageLoaderSettings,
        _ctx: &mut LoadContext<'_>,
    ) -> Result<Image, MgeLoadError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let mut image = read_texture(&bytes).ok_or(MgeLoadError::Texture)?;
        if let (ImageSampler::Descriptor(wanted), ImageSampler::Descriptor(sampler)) =
            (&settings.sampler, &mut image.sampler)
        {
            wanted_sampler(sampler, wanted);
        }
        Ok(image)
    }

    fn extensions(&self) -> &[&str] {
        &[TEXTURE_EXTENSION]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_baked_texture_comes_back_with_all_levels() {
        let pixels: Vec<u8> = (0..4 * 2 * 4).map(|value| value as u8).collect();
        let file = bake_texture(pixels.clone(), 4, 2, true).unwrap();
        let image = read_texture(&file).unwrap();
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        let data = image.data.unwrap();
        // 4x2, 2x1 and 1x1
        assert_eq!(data.len(), (8 + 2 + 1) * 4);
        assert_eq!(data[..pixels.len()], pixels[..]);
    }

    #[test]
    fn files_of_the_first_version_are_still_read() {
        let mut file = bake_texture(vec![7; 16], 2, 2, true).unwrap();
        file[4] = 1;
        file.remove(14);
        let image = read_texture(&file).unwrap();
        assert_eq!(image.data.unwrap()[..16], [7; 16]);
    }

    #[test]
    fn blocks_keep_their_format_and_need_whole_blocks() {
        // 8x4, 4x2, 2x1 and 1x1 make 2 + 1 + 1 + 1 blocks
        let chain = vec![0u8; 5 * 16];
        let file = write_texture(TextureCoding::Bc7, &chain, 8, 4, true).unwrap();
        let image = read_texture(&file).unwrap();
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Bc7RgbaUnormSrgb
        );
        assert_eq!(image.texture_descriptor.mip_level_count, 4);
        assert_eq!(image.data.unwrap().len(), 80);
        let file = write_texture(TextureCoding::Bc5, &chain, 8, 4, false).unwrap();
        let image = read_texture(&file).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert!(write_texture(TextureCoding::Bc7, &chain, 6, 4, true).is_none());
    }

    #[test]
    fn blocks_unpack_to_pixels_of_every_level() {
        // a block of two channels that are 255 and 0 everywhere
        let mut block = [0u8; 16];
        block[0] = 255;
        block[1] = 255;
        let chain: Vec<u8> = std::iter::repeat_n(block, 5).flatten().collect();
        let pixels = unpack(TextureCoding::Bc5, &chain, 8, 4);
        assert_eq!(pixels.len(), (32 + 8 + 2 + 1) * 4);
        assert!(
            pixels
                .chunks_exact(4)
                .all(|p| p[0] == 255 && p[1] == 0 && p[3] == 255)
        );
    }

    #[test]
    fn data_textures_stay_linear() {
        let file = bake_texture(vec![128; 16], 2, 2, false).unwrap();
        let image = read_texture(&file).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    }

    #[test]
    fn damaged_files_are_refused() {
        let file = bake_texture(vec![0; 16], 2, 2, true).unwrap();
        assert!(read_texture(&file[..file.len() - 3]).is_none());
        assert!(read_texture(b"nope").is_none());
        assert!(bake_texture(vec![0; 15], 2, 2, true).is_none());
    }
}
