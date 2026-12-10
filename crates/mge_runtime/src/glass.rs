//! Glass: blended surfaces that mirror what is on screen.
//!
//! Screen reflections draw the opaque scene deferred, blended surfaces stay
//! forward and would mirror nothing of the screen. While the reflections are
//! on, every blended, lit [`StandardMaterial`] without transmission of its own
//! is swapped for a [`GlassMaterial`] that looks the same and lays the
//! reflection over it. It is drawn in the transmissive pass, which hands it a
//! copy of the lit scene, and marches its ray through the depth like the water
//! does. The entity remembers its material in [`Glassed`] and gets it back
//! when the reflections go off.

use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    platform::collections::{HashMap, HashSet},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::{ShaderDefVal, ShaderRef},
};

use crate::graphics::{GraphicsConfig, GraphicsSettings, wants_deferred};

const SHADER: &str = "embedded://mge_runtime/glass.wesl";

/// Roughness from which a surface scatters its reflection entirely, see
/// `mirrored` in `screen_reflection.wesl`.
const ROUGH: f32 = 0.7;

/// A [`StandardMaterial`] that mirrors the screen.
pub type GlassMaterial = ExtendedMaterial<StandardMaterial, GlassExt>;

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
pub struct GlassExt {}

impl MaterialExtension for GlassExt {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        strip_transmission(descriptor);
        Ok(())
    }
}

/// The transmission only routes a surface into the transmissive pass, the
/// blur of what lies behind would cost without showing.
pub(crate) fn strip_transmission(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|def| {
            !matches!(def, ShaderDefVal::Bool(name, _)
                if name.starts_with("STANDARD_MATERIAL_SPECULAR_TRANSMISSION")
                    || name == "STANDARD_MATERIAL_DIFFUSE_OR_SPECULAR_TRANSMISSION")
        });
    }
}

/// So little transmission lets nothing visible through, it only brings the
/// surface into the transmissive pass.
pub(crate) const ROUTING_TRANSMISSION: f32 = 0.0001;

/// Whether a material becomes glass: blended, lit, smooth enough to mirror
/// and without a transmission of its own, which bevy draws.
pub fn mirrors(material: &StandardMaterial) -> bool {
    matches!(
        material.alpha_mode,
        AlphaMode::Blend | AlphaMode::Premultiplied
    ) && !material.unlit
        && material.perceptual_roughness < ROUGH
        && material.specular_transmission <= 0.0
        && material.diffuse_transmission <= 0.0
}

/// The glass that looks like `material`.
pub fn glass_of(material: &StandardMaterial) -> GlassMaterial {
    GlassMaterial {
        base: StandardMaterial {
            specular_transmission: ROUTING_TRANSMISSION,
            ..material.clone()
        },
        extension: GlassExt {},
    }
}

/// The entity is drawn as glass, `original` is its own material.
#[derive(Component, Clone, Debug)]
pub struct Glassed {
    pub original: Handle<StandardMaterial>,
}

/// Keeps `screen_reflection.wesl` loaded for the water and the glass.
#[derive(Resource)]
struct ReflectionLibrary(#[allow(dead_code)] Handle<Shader>);

/// Glass made for each material, shared by everything that uses it.
#[derive(Resource, Default)]
struct Glasses(HashMap<AssetId<StandardMaterial>, Handle<GlassMaterial>>);

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<Glasses>().add_systems(PostUpdate, swap);
    if app.is_plugin_added::<bevy::pbr::PbrPlugin>() {
        bevy::asset::embedded_asset!(app, "glass.wesl");
        app.add_plugins(MaterialPlugin::<GlassMaterial>::default());
        // the shared module is imported by name, it has to be loaded and kept
        let library: Handle<Shader> =
            bevy::asset::load_embedded_asset!(app, "screen_reflection.wesl");
        app.insert_resource(ReflectionLibrary(library));
    }
}

type Plain<'a> = (Entity, &'a MeshMaterial3d<StandardMaterial>, Has<Glassed>);

#[allow(clippy::too_many_arguments)]
fn swap(
    settings: Option<Res<GraphicsSettings>>,
    config: Option<Res<GraphicsConfig>>,
    mut was: Local<bool>,
    mut events: MessageReader<AssetEvent<StandardMaterial>>,
    plain: Query<Plain>,
    changed: Query<Plain, Changed<MeshMaterial3d<StandardMaterial>>>,
    glassed: Query<(Entity, &Glassed)>,
    standard: Option<Res<Assets<StandardMaterial>>>,
    glass: Option<ResMut<Assets<GlassMaterial>>>,
    mut glasses: ResMut<Glasses>,
    mut commands: Commands,
) {
    let (Some(settings), Some(config), Some(standard), Some(mut glass)) =
        (settings, config, standard, glass)
    else {
        events.clear();
        return;
    };
    let now = wants_deferred(&settings, &config);
    let turned = now != *was;
    *was = now;

    if !now {
        events.clear();
        if turned {
            for (entity, glassed) in &glassed {
                commands
                    .entity(entity)
                    .try_remove::<(Glassed, MeshMaterial3d<GlassMaterial>)>()
                    .try_insert(MeshMaterial3d(glassed.original.clone()));
            }
            for (_, handle) in glasses.0.drain() {
                glass.remove(&handle);
            }
        }
        return;
    }

    // materials that came or changed: their glass is made again
    let mut touched = HashSet::new();
    for event in events.read() {
        match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                touched.insert(*id);
                if let Some(handle) = glasses.0.remove(id) {
                    glass.remove(&handle);
                }
            }
            AssetEvent::Removed { id } | AssetEvent::Unused { id } => {
                if let Some(handle) = glasses.0.remove(id) {
                    glass.remove(&handle);
                }
            }
            AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }

    let mut glass_for = |id: AssetId<StandardMaterial>| -> Option<Handle<GlassMaterial>> {
        if let Some(handle) = glasses.0.get(&id) {
            return Some(handle.clone());
        }
        let material = standard.get(id).filter(|material| mirrors(material))?;
        let handle = glass.add(glass_of(material));
        glasses.0.insert(id, handle.clone());
        Some(handle)
    };

    // `standard`: the entity wears `original` itself, `was_glass`: it is glass
    let mut settle =
        |entity: Entity, original: &Handle<StandardMaterial>, standard: bool, was_glass: bool| {
            let mut entity = commands.entity(entity);
            match glass_for(original.id()) {
                Some(handle) => {
                    entity.try_insert((
                        MeshMaterial3d(handle),
                        Glassed {
                            original: original.clone(),
                        },
                    ));
                    if standard {
                        entity.try_remove::<MeshMaterial3d<StandardMaterial>>();
                    }
                }
                None => {
                    if was_glass {
                        entity.try_remove::<(Glassed, MeshMaterial3d<GlassMaterial>)>();
                    }
                    if !standard {
                        entity.try_insert(MeshMaterial3d(original.clone()));
                    }
                }
            }
        };

    if turned {
        for (entity, material, _) in &plain {
            settle(entity, &material.0, true, false);
        }
        return;
    }
    // a material put on anew; one on glass replaces what it remembers
    for (entity, material, was_glass) in &changed {
        settle(entity, &material.0, true, was_glass);
    }
    if !touched.is_empty() {
        for (entity, material, _) in &plain {
            if touched.contains(&material.0.id()) {
                settle(entity, &material.0, true, false);
            }
        }
        for (entity, glassed) in &glassed {
            if touched.contains(&glassed.original.id()) {
                settle(entity, &glassed.original, false, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_smooth_lit_blended_surfaces_mirror() {
        let glass = StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.1,
            ..default()
        };
        assert!(mirrors(&glass));
        assert!(!mirrors(&StandardMaterial::default()));
        assert!(!mirrors(&StandardMaterial {
            unlit: true,
            ..glass.clone()
        }));
        assert!(!mirrors(&StandardMaterial {
            perceptual_roughness: 0.9,
            ..glass.clone()
        }));
        // bevy draws a transmission of its own
        assert!(!mirrors(&StandardMaterial {
            specular_transmission: 0.5,
            ..glass.clone()
        }));

        let made = glass_of(&glass);
        assert_eq!(made.base.specular_transmission, ROUTING_TRANSMISSION);
        assert_eq!(made.base.perceptual_roughness, glass.perceptual_roughness);
    }
}
