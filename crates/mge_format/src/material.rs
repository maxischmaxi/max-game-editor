use bevy_math::{Affine2, Vec2, Vec4};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, GraphMaterialDef, Rgba};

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

/// How the textures of a material are laid over a surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UvDef {
    /// Repeats of the textures across one uv unit.
    pub tiling: Vec2,
    pub offset: Vec2,
    /// In degrees, around the middle of a tile.
    pub rotation: f32,
}

impl Default for UvDef {
    fn default() -> Self {
        Self {
            tiling: Vec2::ONE,
            offset: Vec2::ZERO,
            rotation: 0.0,
        }
    }
}

impl UvDef {
    pub fn transform(&self) -> Affine2 {
        Affine2::from_translation(self.offset + 0.5)
            * Affine2::from_angle(self.rotation.to_radians())
            * Affine2::from_translation(Vec2::splat(-0.5))
            * Affine2::from_scale(self.tiling)
    }
}

/// Hides the repetition of tiled textures.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariationDef {
    /// Shifts the textures by a random amount per patch and blends the patches.
    pub stochastic: bool,
    /// Size of a patch in tiles.
    pub patch_size: f32,
    /// 0 blends patches softly, 1 keeps their borders crisp.
    pub blend_sharpness: f32,
    /// How much large scale noise changes the brightness, 0 turns it off.
    pub macro_strength: f32,
    /// Size of the noise in world units.
    pub macro_size: f32,
}

impl Default for VariationDef {
    fn default() -> Self {
        Self {
            stochastic: false,
            patch_size: 0.5,
            blend_sharpness: 0.5,
            macro_strength: 0.0,
            macro_size: 8.0,
        }
    }
}

impl VariationDef {
    /// Whether the material needs the variation shader.
    pub fn active(&self) -> bool {
        self.stochastic || self.macro_strength > 0.0
    }
}

/// Projects the textures along the world axes instead of using the uvs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriplanarDef {
    pub enabled: bool,
    /// 0 blends the three projections softly, 1 keeps their borders crisp.
    pub sharpness: f32,
}

impl Default for TriplanarDef {
    fn default() -> Self {
        Self {
            enabled: false,
            sharpness: 0.5,
        }
    }
}

/// Fine textures laid over the main ones, visible up close.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetailDef {
    /// Mid gray leaves the base color unchanged.
    pub color_texture: Option<AssetRef>,
    pub normal_texture: Option<AssetRef>,
    /// Repeats per tile of the main textures.
    pub tiling: Vec2,
    pub color_strength: f32,
    pub normal_strength: f32,
    /// Distance at which the detail has faded out, 0 never fades.
    pub fade_distance: f32,
}

impl Default for DetailDef {
    fn default() -> Self {
        Self {
            color_texture: None,
            normal_texture: None,
            tiling: Vec2::splat(8.0),
            color_strength: 1.0,
            normal_strength: 1.0,
            fade_distance: 0.0,
        }
    }
}

impl DetailDef {
    pub fn active(&self) -> bool {
        self.color_texture.is_some() || self.normal_texture.is_some()
    }
}

/// How stochastic patches and triplanar projections are mixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BlendDef {
    /// Picks one per pixel, every texture is read once.
    #[default]
    Dithered,
    /// Reads and blends all of them, up to nine reads per texture.
    Smooth,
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
    pub uv: UvDef,
    pub variation: VariationDef,
    pub triplanar: TriplanarDef,
    pub detail: DetailDef,
    pub blend: BlendDef,
}

impl StandardMaterialDef {
    /// Whether the material needs the built-in surface shader.
    pub fn needs_surface_shader(&self) -> bool {
        self.variation.active() || self.triplanar.enabled || self.detail.active()
    }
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
            uv: UvDef::default(),
            variation: VariationDef::default(),
            triplanar: TriplanarDef::default(),
            detail: DetailDef::default(),
            blend: BlendDef::default(),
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
    /// Holds data such as normals or roughness, read linear instead of as
    /// sRGB colour.
    #[serde(default)]
    pub data: bool,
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
    /// Made of nodes in the editor, see [`GraphMaterialDef`].
    Graph(GraphMaterialDef),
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
            Self::Graph(graph) => &graph.base,
        }
    }
}

impl MaterialDef {
    pub fn base_mut(&mut self) -> &mut StandardMaterialDef {
        match self {
            Self::Standard(base) => base,
            Self::Custom(custom) => &mut custom.base,
            Self::Graph(graph) => &mut graph.base,
        }
    }
}

impl Document for MaterialDef {
    const KIND: DocumentKind = DocumentKind::Material;
    const OLDEST_BINARY: u32 = 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uv_settings_tile_shift_and_turn() {
        let uv = UvDef {
            tiling: Vec2::new(4.0, 2.0),
            offset: Vec2::new(0.25, 0.0),
            rotation: 0.0,
        };
        assert_eq!(
            uv.transform().transform_point2(Vec2::ONE),
            Vec2::new(4.25, 2.0)
        );

        // turns around the middle of a tile
        let turned = UvDef {
            rotation: 90.0,
            ..UvDef::default()
        };
        let middle = turned.transform().transform_point2(Vec2::splat(0.5));
        assert!(middle.abs_diff_eq(Vec2::splat(0.5), 1e-5));
    }

    #[test]
    fn materials_without_the_new_settings_still_load() {
        let old = "(base_color: (1.0, 1.0, 1.0, 1.0), unlit: false)";
        let material: StandardMaterialDef = ron::from_str(old).unwrap();
        assert_eq!(material.uv, UvDef::default());
        assert!(!material.variation.active());
    }
}
