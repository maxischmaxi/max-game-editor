//! Decals: images projected onto what lies under them.
//!
//! A decal projects along the local -Y of its entity, onto terrain and
//! meshes alike. It reads the depth of what is drawn, so a camera has to be
//! marked [`WantsDepthPrepass`](crate::water::WantsDepthPrepass); it then
//! gets a depth prepass as long as there is a decal. Without the prepass
//! decals are hidden. They also land on water and on nothing transparent.
//!
//! A blob shadow is a soft dark circle that multiplies:
//!
//! ```ignore
//! let mut shadow = commands.spawn_decal(circle, feet, Vec2::splat(1.2), Color::BLACK);
//! shadow.insert(ChildOf(character));
//! ```
//!
//! Images should have a transparent border, the quad ends where they end.

use bevy::{
    light::NotShadowCaster,
    pbr::decal::{ForwardDecal, ForwardDecalMaterial, ForwardDecalMaterialExt},
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use mge_format::{DecalBlend, DecalDef, Rgba};

use crate::{
    assets::{color_of, linear_of},
    graphics::GraphicsSettings,
    water::depth_allowed,
};

/// The material decals are drawn with.
pub type DecalMaterial = ForwardDecalMaterial<StandardMaterial>;

/// Metres one step of order lifts a decal.
pub const ORDER_LIFT: f32 = 0.002;
/// Materials kept before the unused ones are let go.
const KEPT: usize = 32;

/// An image projected along the local -Y of its entity.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct Decal {
    pub def: DecalDef,
    image: Option<Handle<Image>>,
}

impl Decal {
    pub fn new(def: DecalDef, image: Option<Handle<Image>>) -> Self {
        Self { def, image }
    }

    pub fn image(&self) -> Option<&Handle<Image>> {
        self.image.as_ref()
    }
}

/// The child that draws a [`Decal`].
#[derive(Component, Clone, Copy, Debug)]
pub struct DecalQuad;

/// The quad of a decal.
#[derive(Component)]
struct Laid(Entity);

/// Decals for what a game shows by itself, like a ring under a selection.
pub trait DecalCommands {
    /// Spawns a decal that projects straight down. It is no part of a map.
    fn spawn_decal(
        &mut self,
        image: Handle<Image>,
        position: Vec3,
        size: Vec2,
        color: Color,
    ) -> EntityCommands<'_>;
}

impl DecalCommands for Commands<'_, '_> {
    fn spawn_decal(
        &mut self,
        image: Handle<Image>,
        position: Vec3,
        size: Vec2,
        color: Color,
    ) -> EntityCommands<'_> {
        let def = DecalDef {
            size,
            color: Rgba(color.to_linear().to_f32_array()),
            ..default()
        };
        self.spawn((
            Decal::new(def, Some(image)),
            Transform::from_translation(position),
        ))
    }
}

/// What makes two decals look the same.
type Look = (Option<AssetId<Image>>, [u32; 4], u32, u32, DecalBlend, i8);

fn look_of(decal: &Decal) -> Look {
    let def = &decal.def;
    (
        decal.image.as_ref().map(|image| image.id()),
        def.color.0.map(f32::to_bits),
        def.emissive.to_bits(),
        def.depth_fade.to_bits(),
        def.blend,
        def.order,
    )
}

/// Materials of decals, shared by those that look the same.
#[derive(Resource, Default)]
struct DecalCache(HashMap<Look, Handle<DecalMaterial>>);

fn material_of(decal: &Decal) -> DecalMaterial {
    let def = &decal.def;
    let glow = linear_of(def.color) * def.emissive.max(0.0);
    DecalMaterial {
        base: StandardMaterial {
            base_color: color_of(def.color),
            base_color_texture: decal.image.clone(),
            emissive: LinearRgba { alpha: 1.0, ..glow },
            alpha_mode: match def.blend {
                DecalBlend::Alpha => AlphaMode::Blend,
                DecalBlend::Multiply => AlphaMode::Multiply,
                DecalBlend::Additive => AlphaMode::Add,
            },
            perceptual_roughness: 1.0,
            reflectance: 0.0,
            // sorts decals that lie on each other
            depth_bias: def.order as f32,
            ..default()
        },
        extension: ForwardDecalMaterialExt {
            depth_fade_factor: def.depth_fade.max(0.001),
        },
    }
}

/// Where the quad of a decal is on its entity.
fn place_of(def: &DecalDef) -> Transform {
    let size = def.size.max(Vec2::splat(0.001));
    Transform::from_xyz(0.0, def.order as f32 * ORDER_LIFT, 0.0)
        .with_scale(Vec3::new(size.x, 1.0, size.y))
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (strip, lay).chain());
}

/// Lets decals be drawn, for apps that render.
pub fn draw_plugin(app: &mut App) {
    share_materials(app);
    app.init_resource::<Drawn>();
}

/// Gives the quads their materials. Without a renderer nothing draws them.
pub fn share_materials(app: &mut App) {
    app.init_resource::<DecalCache>();
}

/// The app renders, so quads can be forward decals.
#[derive(Resource, Default)]
struct Drawn;

fn strip(mut commands: Commands, mut gone: RemovedComponents<Decal>, laid: Query<&Laid>) {
    for entity in gone.read() {
        if let Ok(laid) = laid.get(entity) {
            commands.entity(laid.0).try_despawn();
            commands.entity(entity).remove::<Laid>();
        }
    }
}

/// Gives every decal its quad, again when the decal changes.
#[allow(clippy::too_many_arguments)]
fn lay(
    mut commands: Commands,
    cache: Option<ResMut<DecalCache>>,
    materials: Option<ResMut<Assets<DecalMaterial>>>,
    settings: Option<Res<GraphicsSettings>>,
    decals: Query<(Entity, Ref<Decal>, Option<&Laid>)>,
    quads: Query<(), With<DecalQuad>>,
    renders: Option<Res<Drawn>>,
    drawn: Query<&MeshMaterial3d<DecalMaterial>>,
    mut shown: Local<Option<bool>>,
) {
    let depth = depth_allowed(settings.as_deref());
    let all = shown.replace(depth) != Some(depth);
    let mut draw = cache.zip(materials);
    if let Some((cache, _)) = &mut draw
        && cache.0.len() > KEPT
    {
        let used: HashSet<_> = drawn.iter().map(|material| material.id()).collect();
        cache.0.retain(|_, material| used.contains(&material.id()));
    }
    for (entity, decal, laid) in &decals {
        let lost = laid.is_none_or(|laid| !quads.contains(laid.0));
        if !(all || lost || decal.is_changed()) {
            continue;
        }
        let visibility = match depth {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        };
        let quad = match laid.filter(|_| !lost) {
            Some(laid) => laid.0,
            None => {
                let quad = commands.spawn((DecalQuad, ChildOf(entity))).id();
                commands.entity(entity).insert(Laid(quad));
                quad
            }
        };
        let mut quad = commands.entity(quad);
        quad.insert((place_of(&decal.def), visibility));
        if let Some((cache, materials)) = &mut draw {
            let material = (cache.0)
                .entry(look_of(&decal))
                .or_insert_with(|| materials.add(material_of(&decal)));
            quad.insert((MeshMaterial3d(material.clone()), NotShadowCaster));
        }
        // its mesh comes from the renderer
        if renders.is_some() {
            quad.insert(ForwardDecal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quad_takes_size_and_order() {
        let def = DecalDef {
            size: Vec2::new(3.0, 0.5),
            order: -2,
            ..default()
        };
        let place = place_of(&def);
        assert_eq!(place.scale, Vec3::new(3.0, 1.0, 0.5));
        assert_eq!(place.translation, Vec3::new(0.0, -2.0 * ORDER_LIFT, 0.0));
    }

    #[test]
    fn the_material_follows_the_decal() {
        let def = DecalDef {
            color: Rgba([0.5, 1.0, 0.0, 0.5]),
            emissive: 2.0,
            blend: DecalBlend::Additive,
            depth_fade: 3.0,
            order: 4,
            ..default()
        };
        let material = material_of(&Decal::new(def, None));
        assert_eq!(material.base.alpha_mode, AlphaMode::Add);
        assert_eq!(material.base.emissive, LinearRgba::new(1.0, 2.0, 0.0, 1.0));
        assert_eq!(material.base.depth_bias, 4.0);
        assert_eq!(material.extension.depth_fade_factor, 3.0);
        let other = Decal::new(DecalDef::default(), None);
        assert_ne!(
            look_of(&other),
            look_of(&Decal::new(
                DecalDef {
                    order: 1,
                    ..default()
                },
                None
            ))
        );
        assert_eq!(look_of(&other), look_of(&other.clone()));
    }
}
