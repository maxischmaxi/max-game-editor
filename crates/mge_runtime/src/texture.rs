//! Textures with their mip chain stored in the file, so nothing is computed
//! at load time and the gpu gets every level with the first upload.

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, RenderAssetUsages};
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDataOrder, TextureDimension, TextureFormat};

use crate::assets::MgeLoadError;
use crate::mipmaps::{mip_chain, mip_levels};

/// Extension of baked textures.
pub const TEXTURE_EXTENSION: &str = "mgetex";

const MAGIC: &[u8; 4] = b"MGTX";
const VERSION: u8 = 1;
const HEADER: usize = 14;
/// Larger edges are refused, no gpu takes them anyway.
const MAX_EDGE: u32 = 16384;

/// Bytes of all levels of an rgba8 image.
fn chain_len(width: u32, height: u32) -> usize {
    let (mut width, mut height) = (width as usize, height as usize);
    let mut len = width * height * 4;
    while width > 1 || height > 1 {
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
        len += width * height * 4;
    }
    len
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
    let mut file = Vec::with_capacity(HEADER + chain.len() / 2);
    file.extend_from_slice(MAGIC);
    file.push(VERSION);
    file.push(u8::from(srgb));
    file.extend_from_slice(&width.to_le_bytes());
    file.extend_from_slice(&height.to_le_bytes());
    file.extend(miniz_oxide::deflate::compress_to_vec(&chain, 6));
    Some(file)
}

/// The image of a baked texture, `None` for damaged files.
pub fn read_texture(file: &[u8]) -> Option<Image> {
    if file.len() < HEADER || &file[..4] != MAGIC || file[4] != VERSION {
        return None;
    }
    let srgb = file[5] != 0;
    let width = u32::from_le_bytes(file[6..10].try_into().ok()?);
    let height = u32::from_le_bytes(file[10..14].try_into().ok()?);
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return None;
    }
    let len = chain_len(width, height);
    let chain = miniz_oxide::inflate::decompress_to_vec_with_limit(&file[HEADER..], len).ok()?;
    if chain.len() != len {
        return None;
    }
    let format = if srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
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

#[derive(TypePath, Default)]
pub struct MgeTextureLoader;

impl AssetLoader for MgeTextureLoader {
    type Asset = Image;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<Image, MgeLoadError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        read_texture(&bytes).ok_or(MgeLoadError::Texture)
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
