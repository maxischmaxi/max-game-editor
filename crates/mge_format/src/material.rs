use bevy_math::Vec4;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, Rgba};

/// Number of vec4 parameters a custom shader can read.
pub const MAX_SHADER_PARAMS: usize = 16;
/// Number of extra textures a custom shader can sample.
pub const MAX_SHADER_TEXTURES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum AlphaModeDef {
    #[default]
    Opaque,
    /// Pixels below the cutoff are discarded.
    Mask(f32),
    Blend,
    Add,
    Multiply,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StandardMaterialDef {
    pub base_color: Rgba,
    pub base_color_texture: Option<AssetRef>,
    pub emissive: Rgba,
    pub emissive_texture: Option<AssetRef>,
    pub metallic: f32,
    pub perceptual_roughness: f32,
    pub metallic_roughness_texture: Option<AssetRef>,
    pub normal_map_texture: Option<AssetRef>,
    pub occlusion_texture: Option<AssetRef>,
    pub alpha_mode: AlphaModeDef,
    pub double_sided: bool,
    pub unlit: bool,
}

impl Default for StandardMaterialDef {
    fn default() -> Self {
        Self {
            base_color: Rgba::WHITE,
            base_color_texture: None,
            emissive: Rgba::BLACK,
            emissive_texture: None,
            metallic: 0.0,
            perceptual_roughness: 0.5,
            metallic_roughness_texture: None,
            normal_map_texture: None,
            occlusion_texture: None,
            alpha_mode: AlphaModeDef::Opaque,
            double_sided: false,
            unlit: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderParam {
    pub name: String,
    pub value: Vec4,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderTexture {
    pub name: String,
    pub texture: AssetRef,
}

/// Material driven by a user shader on top of the standard pbr inputs.
///
/// The position inside `params` and `textures` is the slot the shader reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomMaterialDef {
    pub shader: AssetRef,
    #[serde(default)]
    pub base: StandardMaterialDef,
    #[serde(default)]
    pub params: Vec<ShaderParam>,
    #[serde(default)]
    pub textures: Vec<ShaderTexture>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MaterialDef {
    Standard(StandardMaterialDef),
    Custom(CustomMaterialDef),
}

impl Default for MaterialDef {
    fn default() -> Self {
        Self::Standard(StandardMaterialDef::default())
    }
}

impl MaterialDef {
    /// The pbr inputs, shared by both variants.
    pub fn base(&self) -> &StandardMaterialDef {
        match self {
            Self::Standard(base) => base,
            Self::Custom(custom) => &custom.base,
        }
    }
}

impl Document for MaterialDef {
    const KIND: DocumentKind = DocumentKind::Material;
}
