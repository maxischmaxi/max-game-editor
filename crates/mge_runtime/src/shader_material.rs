//! Material with a user supplied fragment shader on top of the standard pbr material.
//!
//! One rust type serves every custom shader: all of them share a fixed binding
//! layout (see `TEMPLATE_SHADER`) and the shader is swapped in per material
//! while the pipeline is specialized.

use std::sync::{LazyLock, RwLock};

use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::{Shader, ShaderDefVal},
};
use mge_format::{MAX_SHADER_PARAMS, MAX_SHADER_TEXTURES};

/// The material type of every `MaterialDef::Custom`.
pub type MgeShaderMaterial = ExtendedMaterial<StandardMaterial, MgeShaderExt>;

/// Starting point for custom shaders, documents the binding layout.
pub const TEMPLATE_SHADER: &str = include_str!("template.wesl");

// the render world only gets the key, this maps it back to the shader
static SHADERS: LazyLock<RwLock<HashMap<AssetId<Shader>, Handle<Shader>>>> = LazyLock::new(default);

/// Lets go of the shaders only [`SHADERS`] still holds, once a material is
/// gone.
pub(crate) fn forget_shaders(mut events: MessageReader<AssetEvent<MgeShaderMaterial>>) {
    let gone = (events.read()).any(|event| {
        matches!(
            event,
            AssetEvent::Removed { .. } | AssetEvent::Unused { .. }
        )
    });
    if gone && let Ok(mut shaders) = SHADERS.write() {
        shaders.retain(|_, shader| match shader {
            Handle::Strong(strong) => std::sync::Arc::strong_count(strong) > 1,
            _ => true,
        });
    }
}

#[derive(ShaderType, Clone, Debug, Default)]
pub struct ShaderParams {
    pub values: [Vec4; MAX_SHADER_PARAMS],
}

/// Shader def of a material that is drawn into the pictures of an impostor.
pub const BAKE_DEF: &str = "MGE_BAKE";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShaderKey {
    shader: AssetId<Shader>,
    bake: bool,
}

impl From<&MgeShaderExt> for ShaderKey {
    fn from(ext: &MgeShaderExt) -> Self {
        Self {
            shader: ext.shader.id(),
            bake: ext.bake,
        }
    }
}

/// Texture slots of the bind group, custom shaders get the first
/// `MAX_SHADER_TEXTURES`, the built-in surface shader uses all of them.
pub const TEXTURE_SLOTS: usize = 8;

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
#[bind_group_data(ShaderKey)]
pub struct MgeShaderExt {
    #[uniform(100)]
    pub params: ShaderParams,
    #[texture(101)]
    #[sampler(102)]
    pub texture_0: Option<Handle<Image>>,
    #[texture(103)]
    #[sampler(104)]
    pub texture_1: Option<Handle<Image>>,
    #[texture(105)]
    #[sampler(106)]
    pub texture_2: Option<Handle<Image>>,
    #[texture(107)]
    #[sampler(108)]
    pub texture_3: Option<Handle<Image>>,
    #[texture(109)]
    #[sampler(110)]
    pub texture_4: Option<Handle<Image>>,
    #[texture(111)]
    #[sampler(112)]
    pub texture_5: Option<Handle<Image>>,
    #[texture(113)]
    #[sampler(114)]
    pub texture_6: Option<Handle<Image>>,
    #[texture(115)]
    #[sampler(116)]
    pub texture_7: Option<Handle<Image>>,
    shader: Handle<Shader>,
    /// Drawn for an impostor, see [`MgeShaderExt::baked`].
    bake: bool,
}

impl MgeShaderExt {
    /// Params and textures beyond the supported amount are ignored.
    pub fn new(
        shader: Handle<Shader>,
        params: impl IntoIterator<Item = Vec4>,
        textures: impl IntoIterator<Item = Handle<Image>>,
    ) -> Self {
        let mut slots: [Option<Handle<Image>>; TEXTURE_SLOTS] = default();
        for (slot, texture) in slots.iter_mut().take(MAX_SHADER_TEXTURES).zip(textures) {
            *slot = Some(texture);
        }
        Self::with_slots(shader, params, slots)
    }

    /// Like `new`, with every texture slot given.
    pub fn with_slots(
        shader: Handle<Shader>,
        params: impl IntoIterator<Item = Vec4>,
        slots: [Option<Handle<Image>>; TEXTURE_SLOTS],
    ) -> Self {
        if let Ok(mut shaders) = SHADERS.write() {
            shaders.insert(shader.id(), shader.clone());
        }
        let mut values = [Vec4::ZERO; MAX_SHADER_PARAMS];
        for (slot, value) in values.iter_mut().zip(params) {
            *slot = value;
        }
        let [
            texture_0,
            texture_1,
            texture_2,
            texture_3,
            texture_4,
            texture_5,
            texture_6,
            texture_7,
        ] = slots;
        Self {
            params: ShaderParams { values },
            texture_0,
            texture_1,
            texture_2,
            texture_3,
            texture_4,
            texture_5,
            texture_6,
            texture_7,
            shader,
            bake: false,
        }
    }

    /// The same material at rest, as an impostor bake draws it: its shader
    /// is compiled with `MGE_BAKE` and leaves out what moves with time.
    pub fn baked(mut self) -> Self {
        self.bake = true;
        self
    }

    pub fn textures(&self) -> impl Iterator<Item = &Handle<Image>> {
        [
            &self.texture_0,
            &self.texture_1,
            &self.texture_2,
            &self.texture_3,
            &self.texture_4,
            &self.texture_5,
            &self.texture_6,
            &self.texture_7,
        ]
        .into_iter()
        .flatten()
    }

    pub fn shader(&self) -> &Handle<Shader> {
        &self.shader
    }
}

impl MaterialExtension for MgeShaderExt {
    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let Some(fragment) = descriptor.fragment.as_mut() else {
            return Ok(());
        };
        // depth, normal and shadow passes keep the standard shaders, the
        // deferred pass needs the material's own to fill the gbuffer
        let has = |wanted: &str| {
            (fragment.shader_defs.iter())
                .any(|def| matches!(def, ShaderDefVal::Bool(name, _) if name == wanted))
        };
        if has("PREPASS_PIPELINE") && !has("DEFERRED_PREPASS") {
            return Ok(());
        }
        if let Ok(shaders) = SHADERS.read()
            && let Some(shader) = shaders.get(&key.bind_group_data.shader)
        {
            fragment.shader = shader.clone();
        }
        if key.bind_group_data.bake {
            fragment.shader_defs.push(BAKE_DEF.into());
        }
        Ok(())
    }
}
