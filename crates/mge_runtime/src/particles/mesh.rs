//! Turns the particles of an emitter into the vertices of its mesh.

use bevy::{
    asset::RenderAssetUsages,
    math::Vec3,
    mesh::{Indices, Mesh, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues},
    render::render_resource::VertexFormat,
};
use mge_format::{EmitterDef, FrameMode};

use super::sim::{Particle, Trail};

/// The particles of an emitter and, when it draws them, their trails.
#[derive(Clone, Copy)]
pub struct Drawn<'a> {
    pub particles: &'a [Particle],
    /// Empty or one per particle.
    pub trails: &'a [Trail],
}

impl<'a> Drawn<'a> {
    pub fn new(particles: &'a [Particle], trails: &'a [Trail]) -> Self {
        Self { particles, trails }
    }

    /// Quads drawn: one per particle and one per piece of each trail.
    pub fn quads(&self) -> usize {
        self.particles.len()
            + self
                .trails
                .iter()
                .map(|trail| trail.len as usize)
                .sum::<usize>()
    }
}

/// Quads one particle may need with its trail.
pub fn quads_per_particle(def: &EmitterDef) -> usize {
    1 + def.trail.map_or(0, |trail| trail.points())
}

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
        particles: Drawn,
        order: Option<&[u32]>,
        offset: Vec3,
        tint: [f32; 4],
    ) {
        self.positions.clear();
        self.uvs.clear();
        self.colors.clear();
        self.corners.clear();
        self.stretch.clear();
        shown(def, particles, order, offset, tint, |shown| {
            let [left, top, right, bottom] = shown.frame;
            let uvs = [[left, bottom], [right, bottom], [right, top], [left, top]];
            for (corner, uv) in CORNERS.iter().zip(uvs) {
                self.positions.push(shown.position);
                self.uvs.push(uv);
                self.colors.push(shown.color);
                self.corners
                    .push([corner[0], corner[1], shown.size, shown.rotation]);
                self.stretch.push(shown.stretch);
            }
        });
        // the indices of n quads never differ
        let wanted = self.positions.len() / 4 * 6;
        self.indices.truncate(wanted);
        while self.indices.len() < wanted {
            let first = (self.indices.len() / 6 * 4) as u32;
            self.indices
                .extend([first, first + 1, first + 2, first, first + 2, first + 3]);
        }
    }
}

/// What is drawn of one particle.
struct Shown {
    position: [f32; 3],
    size: f32,
    rotation: f32,
    color: [f32; 4],
    stretch: [f32; 3],
    /// Left, top, right and bottom of its frame in the texture.
    frame: [f32; 4],
}

/// Every particle as it is drawn. `order` draws them in another order,
/// `offset` is taken off every position.
fn shown(
    def: &EmitterDef,
    drawn: Drawn,
    order: Option<&[u32]>,
    offset: Vec3,
    tint: [f32; 4],
    mut each: impl FnMut(Shown),
) {
    let columns = def.frames.x.max(1);
    let rows = def.frames.y.max(1);
    let frames = def.frame_count().max(1);
    let base = def.color.0;
    let particles = drawn.particles;
    let width = def.trail.map_or(0.0, |trail| trail.width.max(0.0));
    for index in 0..particles.len() {
        let index = match order {
            Some(order) => order[index] as usize,
            None => index,
        };
        let particle = &particles[index];
        let t = particle.progress();
        let frame = match def.frame_mode {
            FrameMode::OverLife => ((t * frames as f32) as u32).min(frames - 1),
            FrameMode::Random => particle.seed % frames,
            FrameMode::Fixed(frame) => frame.min(frames - 1),
        };
        let left = (frame % columns) as f32 / columns as f32;
        let top = (frame / columns) as f32 / rows as f32;
        let shade = def.color_over_life.sample(t).0;
        let size = particle.size * def.size_over_life.sample(t);
        let color = [
            base[0] * shade[0] * tint[0],
            base[1] * shade[1] * tint[1],
            base[2] * shade[2] * tint[2],
            base[3] * shade[3] * tint[3] * def.alpha_over_life.sample(t),
        ];
        let frame = [
            left,
            top,
            left + 1.0 / columns as f32,
            top + 1.0 / rows as f32,
        ];
        // the trail first, so the particle lies over it
        if let Some(trail) = drawn.trails.get(index) {
            let points = trail.points();
            let mut from = particle.position;
            for (step, point) in points.iter().enumerate() {
                // thinner and fainter towards its end
                let fade = 1.0 - (step as f32 + 0.5) / points.len() as f32;
                let piece = from - *point;
                let [r, g, b, a] = color;
                each(Shown {
                    position: ((from + *point) / 2.0 - offset).to_array(),
                    size: size * width * fade.max(0.05),
                    rotation: 0.0,
                    color: [r, g, b, a * fade],
                    stretch: piece.to_array(),
                    frame,
                });
                from = *point;
            }
        }
        each(Shown {
            position: (particle.position - offset).to_array(),
            size,
            rotation: particle.rotation,
            color,
            stretch: (particle.velocity * def.stretch).to_array(),
            frame,
        });
    }
}

/// A particle as particles/buffer.wesl reads it: position and size, color,
/// stretch and rotation, frame.
pub type Packed = [f32; 16];

/// Quads drawn for that many particles. Few sizes, so emitters share meshes.
pub fn bucket(count: usize) -> usize {
    count.max(8).next_power_of_two()
}

/// Writes the particles a buffer of an emitter holds, the rest of its bucket
/// has no size.
pub fn pack(
    packed: &mut Vec<Packed>,
    def: &EmitterDef,
    particles: Drawn,
    order: Option<&[u32]>,
    offset: Vec3,
    tint: [f32; 4],
) {
    packed.clear();
    shown(def, particles, order, offset, tint, |shown| {
        let ([x, y, z], [r, g, b, a]) = (shown.position, shown.color);
        let ([sx, sy, sz], [left, top, right, bottom]) = (shown.stretch, shown.frame);
        packed.push([
            x,
            y,
            z,
            shown.size,
            r,
            g,
            b,
            a,
            sx,
            sy,
            sz,
            shown.rotation,
            left,
            top,
            right,
            bottom,
        ]);
    });
    packed.resize(bucket(packed.len()), [0.0; 16]);
}

/// Quads that only know their corner and which particle they are, the rest
/// comes from the buffer of the emitter.
pub fn quads(count: usize) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    let corners: Vec<[f32; 3]> = (0..count)
        .flat_map(|quad| CORNERS.map(|[x, y]| [x, y, quad as f32]))
        .collect();
    let indices = (0..count as u32)
        .flat_map(|quad| [0, 1, 2, 0, 2, 3].map(|corner| quad * 4 + corner))
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, corners);
    mesh.insert_indices(Indices::U32(indices));
    mesh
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
pub fn bounds(def: &EmitterDef, drawn: Drawn) -> Option<(Vec3, Vec3)> {
    let particles = drawn.particles;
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
    let width = def.trail.map_or(0.0, |trail| trail.width.max(0.0));
    for (particle, trail) in particles.iter().zip(drawn.trails) {
        let reach = particle.size * peak * width;
        for point in trail.points() {
            let (low, high) = (*point - reach, *point + reach);
            all = all.map(|(min, max)| (min.min(low), max.max(high)));
        }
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
        buffers.fill(
            &def,
            Drawn::new(&particles, &[]),
            None,
            Vec3::ZERO,
            [1.0; 4],
        );
        assert_eq!(buffers.positions.len(), 12);
        assert_eq!(buffers.uvs.len(), 12);
        assert_eq!(buffers.colors.len(), 12);
        assert_eq!(buffers.corners.len(), 12);
        assert_eq!(buffers.stretch.len(), 12);
        assert_eq!(buffers.indices.len(), 18);
        assert_eq!(buffers.indices[6..12], [4, 5, 6, 4, 6, 7]);
        // fewer particles shrink it again
        buffers.fill(
            &def,
            Drawn::new(&particles[..1], &[]),
            None,
            Vec3::ZERO,
            [1.0; 4],
        );
        assert_eq!(buffers.positions.len(), 4);
        assert_eq!(buffers.indices.len(), 6);
    }

    #[test]
    fn a_buffer_holds_what_the_mesh_would() {
        let def = EmitterDef::default();
        let particles = [particle(Vec3::ZERO), particle(Vec3::new(4.0, 5.0, 6.0))];
        let (offset, tint) = (Vec3::new(1.0, 0.0, 0.0), [1.0, 0.5, 1.0, 1.0]);
        let mut buffers = Buffers::default();
        buffers.fill(
            &def,
            Drawn::new(&particles, &[]),
            Some(&[1, 0]),
            offset,
            tint,
        );
        let mut packed = Vec::new();
        pack(
            &mut packed,
            &def,
            Drawn::new(&particles, &[]),
            Some(&[1, 0]),
            offset,
            tint,
        );
        assert_eq!(packed.len(), bucket(2));
        for (index, particle) in packed[..2].iter().enumerate() {
            let vertex = index * 4;
            assert_eq!(particle[..3], buffers.positions[vertex]);
            assert_eq!(particle[3], buffers.corners[vertex][2]);
            assert_eq!(particle[4..8], buffers.colors[vertex]);
            assert_eq!(particle[8..11], buffers.stretch[vertex]);
            assert_eq!(particle[11], buffers.corners[vertex][3]);
            // left and bottom at the first corner, right and top at the third
            assert_eq!([particle[12], particle[15]], buffers.uvs[vertex]);
            assert_eq!([particle[14], particle[13]], buffers.uvs[vertex + 2]);
        }
        assert!(packed[2..].iter().all(|particle| particle[3] == 0.0));
        let quads = quads(8);
        assert_eq!(
            (quads.count_vertices(), quads.indices().unwrap().len()),
            (32, 48)
        );
    }

    #[test]
    fn the_bounds_cover_all_particles() {
        let def = EmitterDef::default();
        assert!(bounds(&def, Drawn::new(&[], &[])).is_none());
        let particles = [
            particle(Vec3::new(-3.0, 0.0, 0.0)),
            particle(Vec3::new(4.0, 2.0, -1.0)),
        ];
        let (min, max) = bounds(&def, Drawn::new(&particles, &[])).unwrap();
        for particle in &particles {
            assert!(min.cmple(particle.position - 0.5).all());
            assert!(max.cmpge(particle.position + 0.5).all());
        }
    }

    #[test]
    fn a_trail_draws_a_piece_between_each_two_points() {
        let def = EmitterDef {
            trail: Some(mge_format::TrailDef::default()),
            ..EmitterDef::default()
        };
        let particles = [particle(Vec3::new(0.0, 3.0, 0.0))];
        let mut trail = Trail::default();
        trail.points[..3].copy_from_slice(&[Vec3::new(0.0, 2.0, 0.0), Vec3::Y, Vec3::ZERO]);
        trail.len = 3;
        let drawn = Drawn::new(&particles, std::slice::from_ref(&trail));
        assert_eq!(drawn.quads(), 4);
        let mut packed = Vec::new();
        pack(&mut packed, &def, drawn, None, Vec3::ZERO, [1.0; 4]);
        // three pieces of one metre, halfway between their points, then the particle
        for (piece, middle) in [2.5, 1.5, 0.5].into_iter().enumerate() {
            assert_eq!(packed[piece][..3], [0.0, middle, 0.0]);
            assert_eq!(packed[piece][8..11], [0.0, 1.0, 0.0]);
        }
        assert_eq!(packed[3][..3], [0.0, 3.0, 0.0]);
        // fainter towards the end
        assert!(packed[0][7] > packed[1][7] && packed[1][7] > packed[2][7]);
        let (min, _) = bounds(&def, drawn).unwrap();
        assert!(min.y < 0.0);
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
