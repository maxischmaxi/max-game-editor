//! The material particles are drawn with: unlit quads facing the camera.

use bevy::{
    asset::RenderAssetUsages,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin},
    prelude::*,
    render::{
        render_resource::{
            AsBindGroup, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError,
            TextureDimension, TextureFormat,
        },
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use super::mesh::{ATTRIBUTE_PARTICLE, ATTRIBUTE_STRETCH};

const SHADER: &str = "embedded://mge_runtime/particles/particles.wesl";
const BUFFER_SHADER: &str = "embedded://mge_runtime/particles/buffer.wesl";

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
pub struct ParticleMaterial {
    /// x is 1 when the particles add their light.
    #[uniform(0)]
    pub flags: Vec4,
    #[texture(1)]
    #[sampler(2)]
    pub texture: Handle<Image>,
}

impl ParticleMaterial {
    pub fn new(texture: Handle<Image>, additive: bool) -> Self {
        Self {
            flags: Vec4::new(if additive { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0),
            texture,
        }
    }
}

impl Material for ParticleMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        if self.flags.x > 0.5 {
            AlphaMode::Add
        } else {
            AlphaMode::Blend
        }
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertices = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(1),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(2),
            ATTRIBUTE_PARTICLE.at_shader_location(3),
            ATTRIBUTE_STRETCH.at_shader_location(4),
        ])?;
        descriptor.vertex.buffers = vec![vertices];
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Draws particles out of a buffer: the mesh only says which corner of which
/// particle a vertex is, so nothing but the buffer is written per frame.
#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
pub struct ParticleBufferMaterial {
    /// x is 1 when the particles add their light.
    #[uniform(0)]
    pub flags: Vec4,
    #[texture(1)]
    #[sampler(2)]
    pub texture: Handle<Image>,
    #[storage(3, read_only)]
    pub particles: Handle<ShaderBuffer>,
}

impl ParticleBufferMaterial {
    pub fn new(texture: Handle<Image>, additive: bool, particles: Handle<ShaderBuffer>) -> Self {
        Self {
            flags: Vec4::new(if additive { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0),
            texture,
            particles,
        }
    }
}

impl Material for ParticleBufferMaterial {
    fn vertex_shader() -> ShaderRef {
        BUFFER_SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        BUFFER_SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        if self.flags.x > 0.5 {
            AlphaMode::Add
        } else {
            AlphaMode::Blend
        }
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertices = layout
            .0
            .get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])?;
        descriptor.vertex.buffers = vec![vertices];
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// What a particle without a texture looks like: a soft dot.
#[derive(Resource)]
pub struct Dot(pub Handle<Image>);

fn dot() -> Image {
    const SIZE: usize = 64;
    let mut data = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let at = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
            let cover = (1.0 - at.length()).clamp(0.0, 1.0);
            // soft towards the rim
            let cover = cover * cover * (3.0 - 2.0 * cover);
            data.extend([255, 255, 255, (cover * 255.0) as u8]);
        }
    }
    Image::new(
        Extent3d {
            width: SIZE as u32,
            height: SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

pub(crate) fn plugin(app: &mut App) {
    app.add_plugins((
        MaterialPlugin::<ParticleMaterial>::default(),
        MaterialPlugin::<ParticleBufferMaterial>::default(),
    ));
    let dot = app.world_mut().resource_mut::<Assets<Image>>().add(dot());
    app.insert_resource(Dot(dot));
}
