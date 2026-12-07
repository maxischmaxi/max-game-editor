//! Turns the particles of an emitter into the vertices of its mesh.

use bevy::{
    asset::RenderAssetUsages,
    math::Vec3,
    mesh::{Indices, Mesh, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues},
    render::render_resource::VertexFormat,
};
use mge_format::{EmitterDef, FrameMode};

use super::sim::Particle;

/// Corner of the quad (x, y), size, rotation in radians.
pub const ATTRIBUTE_PARTICLE: MeshVertexAttribute =
    MeshVertexAttribute::new("Particle", 0x006d_6765_7001, VertexFormat::Float32x4);
/// Velocity times the stretch of the emitter.
pub const ATTRIBUTE_STRETCH: MeshVertexAttribute =
    MeshVertexAttribute::new("Stretch", 0x006d_6765_7002, VertexFormat::Float32x3);

const CORNERS: [[f32; 2]; 4] = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];

/// The vertex data of one emitter. Taken out of its mesh and given back, so
/// nothing is allocated per frame.
#[derive(Default)]
pub struct Buffers {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub corners: Vec<[f32; 4]>,
    pub stretch: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Buffers {
    pub fn take(mesh: &mut Mesh) -> Self {
        let mut buffers = Self::default();
        if let Some(VertexAttributeValues::Float32x3(values)) =
            mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION)
        {
            buffers.positions = values;
        }
        if let Some(VertexAttributeValues::Float32x2(values)) =
            mesh.remove_attribute(Mesh::ATTRIBUTE_UV_0)
        {
            buffers.uvs = values;
        }
        if let Some(VertexAttributeValues::Float32x4(values)) =
            mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR)
        {
            buffers.colors = values;
        }
        if let Some(VertexAttributeValues::Float32x4(values)) =
            mesh.remove_attribute(ATTRIBUTE_PARTICLE)
        {
            buffers.corners = values;
        }
        if let Some(VertexAttributeValues::Float32x3(values)) =
            mesh.remove_attribute(ATTRIBUTE_STRETCH)
        {
            buffers.stretch = values;
        }
        if let Some(Indices::U32(values)) = mesh.remove_indices() {
            buffers.indices = values;
        }
        buffers
    }

    pub fn give(self, mesh: &mut Mesh) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_attribute(ATTRIBUTE_PARTICLE, self.corners);
        mesh.insert_attribute(ATTRIBUTE_STRETCH, self.stretch);
        mesh.insert_indices(Indices::U32(self.indices));
    }

    /// Four vertices per particle. `order` draws them in another order,
    /// `offset` is taken off every position.
    pub fn fill(
        &mut self,
        def: &EmitterDef,
        particles: &[Particle],
        order: Option<&[u32]>,
        offset: Vec3,
        tint: [f32; 4],
    ) {
        self.positions.clear();
        self.uvs.clear();
        self.colors.clear();
        self.corners.clear();
        self.stretch.clear();
        let columns = def.frames.x.max(1);
        let rows = def.frames.y.max(1);
        let frames = def.frame_count().max(1);
        let base = def.color.0;
        for index in 0..particles.len() {
            let particle = match order {
                Some(order) => &particles[order[index] as usize],
                None => &particles[index],
            };
            let t = particle.progress();
            let frame = match def.frame_mode {
                FrameMode::OverLife => ((t * frames as f32) as u32).min(frames - 1),
                FrameMode::Random => particle.seed % frames,
                FrameMode::Fixed(frame) => frame.min(frames - 1),
            };
            let left = (frame % columns) as f32 / columns as f32;
            let top = (frame / columns) as f32 / rows as f32;
            let (right, bottom) = (left + 1.0 / columns as f32, top + 1.0 / rows as f32);
            let shade = def.color_over_life.sample(t).0;
            let color = [
                base[0] * shade[0] * tint[0],
                base[1] * shade[1] * tint[1],
                base[2] * shade[2] * tint[2],
                base[3] * shade[3] * tint[3] * def.alpha_over_life.sample(t),
            ];
            let position = (particle.position - offset).to_array();
            let size = particle.size * def.size_over_life.sample(t);
            let stretch = (particle.velocity * def.stretch).to_array();
            let uvs = [[left, bottom], [right, bottom], [right, top], [left, top]];
            for (corner, uv) in CORNERS.iter().zip(uvs) {
                self.positions.push(position);
                self.uvs.push(uv);
                self.colors.push(color);
                self.corners
                    .push([corner[0], corner[1], size, particle.rotation]);
                self.stretch.push(stretch);
            }
        }
        // the indices of n quads never differ
        let wanted = particles.len() * 6;
        self.indices.truncate(wanted);
        while self.indices.len() < wanted {
            let first = (self.indices.len() / 6 * 4) as u32;
            self.indices
                .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
        }
    }
}

/// A mesh with every attribute and nothing to see.
pub fn empty() -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let buffers = Buffers {
        positions: vec![[0.0; 3]; 4],
        uvs: vec![[0.0; 2]; 4],
        colors: vec![[0.0; 4]; 4],
        corners: vec![[0.0; 4]; 4],
        stretch: vec![[0.0; 3]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
    };
    buffers.give(&mut mesh);
    mesh
}

/// The box around everything the particles can cover.
pub fn bounds(def: &EmitterDef, particles: &[Particle]) -> Option<(Vec3, Vec3)> {
    let peak = (def.size_over_life.keys.iter())
        .map(|key| key.1)
        .fold(f32::MIN, f32::max);
    let peak = if peak == f32::MIN { 1.0 } else { peak.max(0.0) };
    let stretch = def.stretch.abs();
    let mut all: Option<(Vec3, Vec3)> = None;
    for particle in particles {
        // a turned quad reaches as far as its diagonal
        let reach = particle.size * peak * 0.71 + particle.velocity.length() * stretch;
        let (low, high) = (particle.position - reach, particle.position + reach);
        all = Some(match all {
            Some((min, max)) => (min.min(low), max.max(high)),
            None => (low, high),
        });
    }
    all
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec3;

    use super::*;

    fn particle(position: Vec3) -> Particle {
        Particle {
            position,
            velocity: Vec3::ZERO,
            age: 0.0,
            life: 1.0,
            size: 1.0,
            rotation: 0.0,
            spin: 0.0,
            seed: 7,
        }
    }

    #[test]
    fn each_particle_has_four_vertices_and_six_indices() {
        let def = EmitterDef::default();
        let particles = [particle(Vec3::ZERO), particle(Vec3::X), particle(Vec3::Y)];
        let mut buffers = Buffers::default();
        buffers.fill(&def, &particles, None, Vec3::ZERO, [1.0; 4]);
        assert_eq!(buffers.positions.len(), 12);
        assert_eq!(buffers.uvs.len(), 12);
        assert_eq!(buffers.colors.len(), 12);
        assert_eq!(buffers.corners.len(), 12);
        assert_eq!(buffers.stretch.len(), 12);
        assert_eq!(buffers.indices.len(), 18);
        assert_eq!(buffers.indices[6..12], [4, 5, 6, 4, 6, 7]);
        // fewer particles shrink it again
        buffers.fill(&def, &particles[..1], None, Vec3::ZERO, [1.0; 4]);
        assert_eq!(buffers.positions.len(), 4);
        assert_eq!(buffers.indices.len(), 6);
    }

    #[test]
    fn the_bounds_cover_all_particles() {
        let def = EmitterDef::default();
        assert!(bounds(&def, &[]).is_none());
        let particles = [
            particle(Vec3::new(-3.0, 0.0, 0.0)),
            particle(Vec3::new(4.0, 2.0, -1.0)),
        ];
        let (min, max) = bounds(&def, &particles).unwrap();
        for particle in &particles {
            assert!(min.cmple(particle.position - 0.5).all());
            assert!(max.cmpge(particle.position + 0.5).all());
        }
    }

    #[test]
    fn a_mesh_gives_its_buffers_back() {
        let mut mesh = empty();
        let buffers = Buffers::take(&mut mesh);
        assert_eq!(buffers.positions.len(), 4);
        assert_eq!(buffers.indices.len(), 6);
        buffers.give(&mut mesh);
        assert_eq!(mesh.count_vertices(), 4);
    }
}
