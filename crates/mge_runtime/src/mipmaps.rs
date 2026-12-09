//! Mip chains for the textures of materials, built off the main thread.

use std::collections::{HashMap, HashSet};

use bevy::{
    asset::{AssetEvent, RenderAssetUsages},
    prelude::*,
    render::render_resource::{TextureDataOrder, TextureDimension, TextureFormat},
    tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future},
};

use crate::assets::MgeMaterial;

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<MipQueue>().add_systems(
        Update,
        (
            collect.run_if(
                on_message::<AssetEvent<MgeMaterial>>.or_else(on_message::<AssetEvent<Image>>),
            ),
            build.run_if(|queue: Res<MipQueue>| !queue.is_idle()),
        )
            .chain(),
    );
}

/// How material textures are loaded: kept from the gpu until their chain is
/// built, the upload without it would be thrown away a few frames later.
pub(crate) const BEFORE_CHAIN: RenderAssetUsages = RenderAssetUsages::MAIN_WORLD;

/// Lets a texture held back for its chain reach the gpu.
fn release(image: &mut Image) {
    image.asset_usage |= RenderAssetUsages::RENDER_WORLD;
}

/// Textures of materials and the chains still being built.
#[derive(Resource, Default)]
pub struct MipQueue {
    /// Every texture a loaded material samples.
    wanted: HashSet<AssetId<Image>>,
    /// Wanted textures that may still lack their chain.
    pending: HashSet<AssetId<Image>>,
    running: HashMap<AssetId<Image>, Task<Vec<u8>>>,
}

impl MipQueue {
    /// No chain is waiting or being built.
    pub fn is_idle(&self) -> bool {
        self.pending.is_empty() && self.running.is_empty()
    }
}

fn collect(
    mut queue: ResMut<MipQueue>,
    materials: Res<Assets<MgeMaterial>>,
    mut material_events: MessageReader<AssetEvent<MgeMaterial>>,
    mut image_events: MessageReader<AssetEvent<Image>>,
) {
    for event in material_events.read() {
        let (AssetEvent::Added { id } | AssetEvent::Modified { id }) = event else {
            continue;
        };
        for texture in materials
            .get(*id)
            .into_iter()
            .flat_map(|material| &material.textures)
        {
            queue.wanted.insert(texture.id());
            queue.pending.insert(texture.id());
        }
    }
    for event in image_events.read() {
        match event {
            // a reloaded texture comes back without its chain
            AssetEvent::Added { id } | AssetEvent::Modified { id } if queue.wanted.contains(id) => {
                queue.pending.insert(*id);
            }
            AssetEvent::Removed { id } => {
                queue.wanted.remove(id);
                queue.pending.remove(id);
                queue.running.remove(id);
            }
            _ => {}
        }
    }
}

fn build(mut queue: ResMut<MipQueue>, mut images: ResMut<Assets<Image>>) {
    let queue = &mut *queue;

    let finished: Vec<AssetId<Image>> = queue
        .running
        .iter()
        .filter(|(_, task)| task.is_finished())
        .map(|(id, _)| *id)
        .collect();
    for id in finished {
        let Some(task) = queue.running.remove(&id) else {
            continue;
        };
        let Some(data) = block_on(future::poll_once(task)) else {
            continue;
        };
        // reloaded in the meantime, the new pixels get their own chain
        if queue.pending.contains(&id) {
            continue;
        }
        let Some(mut image) = images.get_mut(id) else {
            continue;
        };
        if mip_source(&image).is_some() {
            let size = image.texture_descriptor.size;
            image.texture_descriptor.mip_level_count = mip_levels(size.width, size.height);
            image.data_order = TextureDataOrder::LayerMajor;
            image.data = Some(data);
        }
        release(&mut image);
    }

    // textures still loading stay pending
    let loaded: Vec<AssetId<Image>> = queue
        .pending
        .iter()
        .copied()
        .filter(|id| images.contains(*id))
        .collect();
    for id in loaded {
        queue.pending.remove(&id);
        let Some((data, width, height, srgb)) = images.get(id).and_then(mip_source) else {
            // no chain to build, it goes up as it is
            if let Some(mut image) = images
                .get_mut(id)
                .filter(|image| !image.asset_usage.contains(RenderAssetUsages::RENDER_WORLD))
            {
                release(&mut image);
            }
            continue;
        };
        let task =
            AsyncComputeTaskPool::get().spawn(async move { mip_chain(data, width, height, srgb) });
        queue.running.insert(id, task);
    }
}

/// Pixels of an image that can get a chain and does not have one yet.
fn mip_source(image: &Image) -> Option<(Vec<u8>, u32, u32, bool)> {
    let descriptor = &image.texture_descriptor;
    let srgb = match descriptor.format {
        TextureFormat::Rgba8UnormSrgb => true,
        TextureFormat::Rgba8Unorm => false,
        _ => return None,
    };
    let size = descriptor.size;
    let plain = descriptor.dimension == TextureDimension::D2
        && descriptor.mip_level_count == 1
        && size.depth_or_array_layers == 1
        && (size.width > 1 || size.height > 1);
    let data = image.data.as_ref()?;
    (plain && data.len() == (size.width * size.height * 4) as usize)
        .then(|| (data.clone(), size.width, size.height, srgb))
}

pub(crate) fn mip_levels(width: u32, height: u32) -> u32 {
    32 - width.max(height).leading_zeros()
}

fn to_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear values at which the stored srgb value steps up by one.
fn srgb_steps() -> &'static [f32; 255] {
    static STEPS: std::sync::OnceLock<[f32; 255]> = std::sync::OnceLock::new();
    STEPS.get_or_init(|| {
        let mut steps = [0.0; 255];
        for (value, step) in steps.iter_mut().enumerate() {
            // bisect the exact curve so the table rounds like it does
            let (mut low, mut high) = (0.0f32, 1.0f32);
            for _ in 0..32 {
                let middle = (low + high) * 0.5;
                if usize::from(to_srgb_exact(middle)) > value {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            *step = high;
        }
        steps
    })
}

fn to_srgb(c: f32) -> u8 {
    srgb_steps().partition_point(|step| *step <= c) as u8
}

fn to_srgb_exact(c: f32) -> u8 {
    let c = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The image followed by all its smaller levels, each a box filter of the one before.
pub(crate) fn mip_chain(data: Vec<u8>, width: u32, height: u32, srgb: bool) -> Vec<u8> {
    static DECODE: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    let decode = DECODE.get_or_init(|| (0..=255u8).map(to_linear).collect());
    let (mut width, mut height) = (width as usize, height as usize);
    let mut chain = data;
    let mut start = 0;
    while width > 1 || height > 1 {
        let (next_width, next_height) = ((width / 2).max(1), (height / 2).max(1));
        let mut next = Vec::with_capacity(next_width * next_height * 4);
        for y in 0..next_height {
            for x in 0..next_width {
                let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
                    let (x, y) = ((x * 2 + dx).min(width - 1), (y * 2 + dy).min(height - 1));
                    start + (y * width + x) * 4
                });
                for channel in 0..4 {
                    let texels = corners.map(|corner| chain[corner + channel]);
                    // colors are averaged as light, not as stored values
                    next.push(if srgb && channel < 3 {
                        to_srgb(
                            texels
                                .iter()
                                .map(|texel| decode[*texel as usize])
                                .sum::<f32>()
                                / 4.0,
                        )
                    } else {
                        ((texels.iter().map(|texel| u32::from(*texel)).sum::<u32>() + 2) / 4) as u8
                    });
                }
            }
        }
        start = chain.len();
        chain.extend_from_slice(&next);
        (width, height) = (next_width, next_height);
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_ends_at_one_pixel() {
        assert_eq!(mip_levels(1024, 1024), 11);
        assert_eq!(mip_levels(8, 2), 4);
        // 8x2, 4x1, 2x1, 1x1
        let chain = mip_chain(vec![100; 8 * 2 * 4], 8, 2, false);
        assert_eq!(chain.len(), (16 + 4 + 2 + 1) * 4);
        assert!(chain.iter().all(|value| *value == 100));
    }

    #[test]
    fn colors_are_averaged_in_linear_space() {
        // black and white, 2x1
        let pixels = vec![0, 0, 0, 255, 255, 255, 255, 255];
        let linear = mip_chain(pixels.clone(), 2, 1, false);
        assert_eq!(linear[8..], [128, 128, 128, 255]);
        let srgb = mip_chain(pixels, 2, 1, true);
        assert_eq!(srgb[8..], [188, 188, 188, 255]);
    }
}
