//! Pictures the world marks as pixel art are read with the nearest pixel.
//!
//! [`TextureFilters`] holds the paths of those pictures. It follows every
//! loaded [`MgeWorld`]; the editor fills it from the project it has open.

use std::collections::HashSet;

use bevy::{
    asset::{AssetEvent, AssetPath},
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
};
use mge_format::TextureFilter;

use crate::{assets::MgeWorld, paths::resolve};

/// Paths of the pictures read with the nearest pixel.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct TextureFilters {
    pub nearest: HashSet<AssetPath<'static>>,
}

impl TextureFilters {
    /// The pictures `world` marks, its paths taken from `root`.
    pub fn of_world(world: &mge_format::WorldDef, root: &AssetPath<'static>) -> Self {
        let nearest = (world.imports.iter())
            .filter(|(_, import)| import.filter == TextureFilter::Nearest)
            .map(|(path, _)| resolve(root, path))
            .collect();
        Self { nearest }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<TextureFilters>()
        .init_resource::<Filtered>()
        .add_systems(
            Update,
            (follow_worlds, apply)
                .chain()
                // a server without pictures has nothing to filter
                .run_if(resource_exists::<Assets<Image>>)
                .run_if(resource_exists::<AssetServer>),
        );
}

/// The pictures this module switched to the nearest pixel.
#[derive(Resource, Default)]
struct Filtered(HashSet<AssetId<Image>>);

fn follow_worlds(
    events: Option<MessageReader<AssetEvent<MgeWorld>>>,
    worlds: Option<Res<Assets<MgeWorld>>>,
    mut filters: ResMut<TextureFilters>,
) {
    let (Some(mut events), Some(worlds)) = (events, worlds) else {
        return;
    };
    if events.read().count() == 0 {
        return;
    }
    let mut nearest = HashSet::new();
    for (_, world) in worlds.iter() {
        nearest.extend(TextureFilters::of_world(&world.def, &world.root).nearest);
    }
    if filters.nearest != nearest {
        filters.nearest = nearest;
    }
}

fn apply(
    filters: Res<TextureFilters>,
    server: Res<AssetServer>,
    mut events: MessageReader<AssetEvent<Image>>,
    mut images: ResMut<Assets<Image>>,
    mut filtered: ResMut<Filtered>,
) {
    if !filters.is_changed() && events.is_empty() {
        return;
    }
    let mut look: HashSet<AssetId<Image>> = HashSet::new();
    for event in events.read() {
        match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                look.insert(*id);
            }
            AssetEvent::Removed { id } => {
                filtered.0.remove(id);
            }
            _ => {}
        }
    }
    if filters.is_changed() {
        // what was switched may have to go back, what is marked now may be loaded
        look.extend(filtered.0.iter().copied());
        for path in &filters.nearest {
            for id in server.get_path_ids(path) {
                if let Ok(id) = id.try_typed::<Image>() {
                    look.insert(id);
                }
            }
        }
    }
    for id in look {
        let wanted = server
            .get_path(id)
            .is_some_and(|path| filters.nearest.contains(&path.without_label().into_owned()));
        if wanted == filtered.0.contains(&id) {
            continue;
        }
        // only touching the asset when it changes, a change reloads it on the gpu
        let Some(mut image) = images.get_mut(id) else {
            continue;
        };
        set_nearest(&mut image.sampler, wanted);
        if wanted {
            filtered.0.insert(id);
        } else {
            filtered.0.remove(&id);
        }
    }
}

/// Switches a sampler between the nearest pixel and blending, the rest of it stays.
fn set_nearest(sampler: &mut ImageSampler, nearest: bool) {
    let mode = if nearest {
        ImageFilterMode::Nearest
    } else {
        ImageFilterMode::Linear
    };
    let mut descriptor = match sampler {
        ImageSampler::Descriptor(descriptor) => descriptor.clone(),
        ImageSampler::Default => ImageSamplerDescriptor::linear(),
    };
    descriptor.mag_filter = mode;
    descriptor.min_filter = mode;
    descriptor.mipmap_filter = mode;
    if nearest {
        // a sampler that blends nothing cannot filter between angles either
        descriptor.anisotropy_clamp = 1;
    }
    *sampler = ImageSampler::Descriptor(descriptor);
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{AssetRef, ImportDef, WorldDef};

    #[test]
    fn a_world_marks_its_pixel_art_by_path() {
        let mut world = WorldDef::default();
        let import = |filter| ImportDef {
            filter,
            ..ImportDef::default()
        };
        (world.imports).insert(
            AssetRef::new("assets/hero.png"),
            import(TextureFilter::Nearest),
        );
        (world.imports).insert(
            AssetRef::new("assets/sky.png"),
            import(TextureFilter::Linear),
        );
        let filters = TextureFilters::of_world(&world, &AssetPath::from("demo"));
        assert_eq!(filters.nearest.len(), 1);
        assert!(
            filters
                .nearest
                .contains(&AssetPath::from("demo/assets/hero.png"))
        );
    }

    #[test]
    fn samplers_switch_and_switch_back() {
        let mut sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            anisotropy_clamp: 16,
            address_mode_u: bevy::image::ImageAddressMode::Repeat,
            ..ImageSamplerDescriptor::linear()
        });
        set_nearest(&mut sampler, true);
        let ImageSampler::Descriptor(descriptor) = &sampler else {
            panic!("a descriptor");
        };
        assert_eq!(descriptor.mag_filter, ImageFilterMode::Nearest);
        assert_eq!(descriptor.anisotropy_clamp, 1);
        assert_eq!(
            descriptor.address_mode_u,
            bevy::image::ImageAddressMode::Repeat
        );
        set_nearest(&mut sampler, false);
        let ImageSampler::Descriptor(descriptor) = &sampler else {
            panic!("a descriptor");
        };
        assert_eq!(descriptor.min_filter, ImageFilterMode::Linear);
    }
}
