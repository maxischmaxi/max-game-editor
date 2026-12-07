//! Fonts for the letters the font of a text does not have.

use bevy::prelude::*;

use crate::ActiveWorld;
use crate::assets::MgeWorld;
use crate::paths::{resolve, world_root};

/// The fallback fonts of the world. Every interface text looks for a
/// letter in its own font first and then in these, in order. Fonts of the
/// system are never used, so a text looks the same everywhere.
#[derive(Resource, Debug, Default)]
pub struct UiFonts {
    pub fallbacks: Vec<Handle<Font>>,
    world: Option<AssetId<MgeWorld>>,
}

impl UiFonts {
    /// The font of a text followed by the fallbacks.
    pub fn with(&self, own: &FontSource) -> FontSource {
        if self.fallbacks.is_empty() {
            return own.clone();
        }
        let fallbacks = self.fallbacks.iter().cloned().map(FontSource::Handle);
        FontSource::List(std::iter::once(own.clone()).chain(fallbacks).collect())
    }
}

/// The font a text was given, before the fallbacks were added.
#[derive(Component, Debug, Clone)]
pub(crate) struct OwnFont(FontSource);

/// Loads the fallback fonts of the world, again when it changes.
pub(crate) fn collect(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut fonts: ResMut<UiFonts>,
    server: Res<AssetServer>,
) {
    let Some(active) = active else {
        return;
    };
    let id = active.0.id();
    let changed = changes.read().any(|change| match change {
        AssetEvent::Modified { id: changed } => *changed == id,
        _ => false,
    });
    if fonts.world == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    let root = world_root(active.0.path().unwrap_or(&world.root));
    let wanted: Vec<Handle<Font>> = (world.def.fallback_fonts.iter())
        .filter(|font| !font.0.is_empty())
        .map(|font| server.load(resolve(&root, font)))
        .collect();
    fonts.bypass_change_detection().world = Some(id);
    if fonts.fallbacks != wanted {
        // only now the texts have to be laid out again
        fonts.fallbacks = wanted;
    }
}

/// Puts the fallbacks behind the font of every interface text.
pub(crate) fn apply(
    fonts: Res<UiFonts>,
    mut texts: Query<(Entity, &mut TextFont, Option<&mut OwnFont>), With<Text>>,
    mut commands: Commands,
) {
    let all = fonts.is_changed();
    for (entity, mut font, own) in &mut texts {
        if !all && !font.is_changed() {
            continue;
        }
        // a plain source was set from outside, a list is our own doing
        let fresh = font.is_changed() && !matches!(font.font, FontSource::List(_));
        let source = match own {
            Some(mut own) => {
                if fresh {
                    own.0 = font.font.clone();
                }
                own.0.clone()
            }
            None if matches!(font.font, FontSource::List(_)) => continue,
            None => {
                commands.entity(entity).insert(OwnFont(font.font.clone()));
                font.font.clone()
            }
        };
        let wanted = fonts.with(&source);
        if font.font != wanted {
            font.font = wanted;
        }
    }
}
