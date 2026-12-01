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
static SHADERS: LazyLock<RwLock<HashMap<AssetId<Shader>, Handle<Shader>>>> =
    LazyLock::new(default);

#[derive(ShaderType, Clone, Debug, Default)]
pub struct ShaderParams {
    pub values: [Vec4; MAX_SHADER_PARAMS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShaderKey(AssetId<Shader>);

impl From<&MgeShaderExt> for ShaderKey {
    fn from(ext: &MgeShaderExt) -> Self {
        Self(ext.shader.id())
    }
}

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
    shader: Handle<Shader>,
}

impl MgeShaderExt {
    /// Params and textures beyond the supported amount are ignored.
    pub fn new(
        shader: Handle<Shader>,
        params: impl IntoIterator<Item = Vec4>,
        textures: impl IntoIterator<Item = Handle<Image>>,
    ) -> Self {
        if let Ok(mut shaders) = SHADERS.write() {
            shaders.insert(shader.id(), shader.clone());
        }
        let mut values = [Vec4::ZERO; MAX_SHADER_PARAMS];
        for (slot, value) in values.iter_mut().zip(params) {
            *slot = value;
        }
        let mut slots: [Option<Handle<Image>>; MAX_SHADER_TEXTURES] = default();
        for (slot, texture) in slots.iter_mut().zip(textures) {
            *slot = Some(texture);
        }
        let [texture_0, texture_1, texture_2, texture_3] = slots;
        Self {
            params: ShaderParams { values },
            texture_0,
            texture_1,
            texture_2,
            texture_3,
            shader,
        }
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
        // prepass and shadow passes keep the standard shaders
        let prepass = fragment.shader_defs.iter().any(
            |def| matches!(def, ShaderDefVal::Bool(name, _) if name == "PREPASS_PIPELINE"),
        );
        if prepass {
            return Ok(());
        }
        if let Ok(shaders) = SHADERS.read()
            && let Some(shader) = shaders.get(&key.bind_group_data.0)
        {
            fragment.shader = shader.clone();
        }
        Ok(())
    }
}
