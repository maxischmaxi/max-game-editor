//! Generates the detail levels of a model: the same meshes with fewer triangles.
//!
//! A level only picks vertices of the original and connects them anew, so
//! normals, uvs and every other attribute stay what they were.

pub mod impostor;

use std::sync::atomic::{AtomicBool, Ordering};

use meshopt::{SimplifyOptions, VertexDataAdapter, typed_to_bytes};
use mge_format::{
    LodAssetDef, LodLevelDef, LodMeshesDef, LodPartMesh, LodSource, SimplifyDef, SourceStamp,
};
use rayon::prelude::*;

/// How much the direction of the surface counts against its shape.
const NORMAL_WEIGHT: f32 = 0.5;

/// Distance of the first switch, in radii of the model.
const FIRST_SWITCH: f32 = 12.0;

/// Triangles of one primitive of a model.
#[derive(Debug, Clone, Default)]
pub struct SourceMesh {
    pub mesh: u32,
    pub primitive: u32,
    pub positions: Vec<[f32; 3]>,
    /// One per position, or empty.
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl SourceMesh {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// The generation was stopped from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

/// Generates every level of `def` that is not made by hand.
pub fn generate(
    def: &LodAssetDef,
    meshes: &[SourceMesh],
    stamp: SourceStamp,
    cancel: &AtomicBool,
) -> Result<LodMeshesDef, Cancelled> {
    // every primitive of every level on its own, in the order they are listed
    let simplified = |level: &LodLevelDef| -> Result<Vec<LodPartMesh>, Cancelled> {
        let LodSource::Auto(rule) = &level.source else {
            return Ok(Vec::new());
        };
        let parts: Result<Vec<_>, Cancelled> = meshes
            .par_iter()
            .map(|mesh| match cancel.load(Ordering::Relaxed) {
                true => Err(Cancelled),
                // a primitive that cannot be simplified keeps its original
                false => Ok(simplify(mesh, rule)),
            })
            .collect();
        Ok(parts?
            .into_iter()
            .filter(|part| !part.indices.is_empty())
            .collect())
    };
    let levels = (def.levels.par_iter())
        .map(simplified)
        .collect::<Result<Vec<_>, Cancelled>>()?;
    Ok(LodMeshesDef {
        source_stamp: stamp,
        levels,
    })
}

/// A simpler version of one primitive.
pub fn simplify(mesh: &SourceMesh, rule: &SimplifyDef) -> LodPartMesh {
    let vertices = mesh.positions.len();
    let usable = mesh.indices.len() >= 3
        && mesh.indices.len().is_multiple_of(3)
        && mesh
            .indices
            .iter()
            .all(|&index| (index as usize) < vertices);
    let indices = match usable {
        true => reduce(mesh, rule),
        false => Vec::new(),
    };
    // nothing left to draw would make the primitive disappear
    let indices = match indices.is_empty() && usable {
        true => mesh.indices.clone(),
        false => indices,
    };
    // triangles that share vertices follow each other, which the gpu caches
    let indices = match indices.is_empty() {
        true => indices,
        false => meshopt::optimize_vertex_cache(&indices, vertices),
    };
    compact(mesh, &indices)
}

fn reduce(mesh: &SourceMesh, rule: &SimplifyDef) -> Vec<u32> {
    let ratio = rule.ratio.clamp(0.0, 1.0);
    if ratio >= 1.0 {
        return mesh.indices.clone();
    }
    let target = ((mesh.triangles() as f32 * ratio).round() as usize).max(1) * 3;
    let Ok(adapter) = VertexDataAdapter::new(typed_to_bytes(&mesh.positions), 12, 0) else {
        return mesh.indices.clone();
    };
    let options = match rule.lock_border {
        true => SimplifyOptions::LockBorder,
        false => SimplifyOptions::None,
    };
    let error = rule.max_error.max(0.0);
    if mesh.normals.len() != mesh.positions.len() {
        return meshopt::simplify(&mesh.indices, &adapter, target, error, options, None);
    }
    let normals: Vec<f32> = mesh.normals.iter().flatten().copied().collect();
    let free = vec![false; mesh.positions.len()];
    meshopt::simplify_with_attributes_and_locks(
        &mesh.indices,
        &adapter,
        &normals,
        &[NORMAL_WEIGHT; 3],
        12,
        &free,
        target,
        error,
        options,
        None,
    )
}

/// Leaves out the vertices no triangle uses anymore.
fn compact(mesh: &SourceMesh, indices: &[u32]) -> LodPartMesh {
    const UNUSED: u32 = u32::MAX;
    let mut slot = vec![UNUSED; mesh.positions.len()];
    let mut keep = Vec::new();
    let indices = indices
        .iter()
        .map(|&index| {
            let slot = &mut slot[index as usize];
            if *slot == UNUSED {
                *slot = keep.len() as u32;
                keep.push(index);
            }
            *slot
        })
        .collect();
    LodPartMesh {
        mesh: mesh.mesh,
        primitive: mesh.primitive,
        source_vertices: mesh.positions.len() as u32,
        keep,
        indices,
    }
}

/// Radius of the sphere around the origin that holds every mesh.
pub fn radius(meshes: &[SourceMesh]) -> f32 {
    meshes
        .iter()
        .flat_map(|mesh| &mesh.positions)
        .map(|[x, y, z]| x * x + y * y + z * z)
        .fold(0.0f32, f32::max)
        .sqrt()
}

/// Switch distances that suit a model of this size, each twice as far as the one before.
pub fn auto_distances(radius: f32, levels: usize) -> Vec<f32> {
    let first = (radius.max(0.01) * FIRST_SWITCH).max(1.0);
    (0..levels)
        .map(|level| (first * 2f32.powi(level as i32)).round())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::LodLevelDef;

    /// A flat grid of `side` by `side` quads.
    fn grid(side: u32) -> SourceMesh {
        let mut mesh = SourceMesh::default();
        for y in 0..=side {
            for x in 0..=side {
                mesh.positions.push([x as f32, 0.0, y as f32]);
                mesh.normals.push([0.0, 1.0, 0.0]);
            }
        }
        let row = side + 1;
        for y in 0..side {
            for x in 0..side {
                let corner = y * row + x;
                mesh.indices.extend([
                    corner,
                    corner + row,
                    corner + 1,
                    corner + 1,
                    corner + row,
                    corner + row + 1,
                ]);
            }
        }
        mesh
    }

    fn rule(ratio: f32) -> SimplifyDef {
        SimplifyDef {
            ratio,
            max_error: 1.0,
            lock_border: false,
        }
    }

    #[test]
    fn a_level_has_fewer_triangles_than_the_original() {
        let mesh = grid(16);
        let part = simplify(&mesh, &rule(0.25));
        assert!(part.triangles() < mesh.triangles() / 2);
        assert!(part.triangles() > 0);
        assert_eq!(part.source_vertices as usize, mesh.positions.len());
    }

    #[test]
    fn a_level_only_uses_vertices_it_keeps() {
        let mesh = grid(8);
        let part = simplify(&mesh, &rule(0.3));
        assert!(part.keep.len() < mesh.positions.len());
        assert!(
            part.indices
                .iter()
                .all(|&index| (index as usize) < part.keep.len())
        );
        assert!(
            part.keep
                .iter()
                .all(|&index| (index as usize) < mesh.positions.len())
        );
        // every kept vertex is used
        let mut used = vec![false; part.keep.len()];
        for &index in &part.indices {
            used[index as usize] = true;
        }
        assert!(used.into_iter().all(|used| used));
    }

    #[test]
    fn a_full_ratio_keeps_the_mesh() {
        let mesh = grid(4);
        let part = simplify(&mesh, &rule(1.0));
        assert_eq!(part.triangles(), mesh.triangles());
    }

    #[test]
    fn meshes_without_normals_are_simplified_too() {
        let mut mesh = grid(16);
        mesh.normals.clear();
        assert!(simplify(&mesh, &rule(0.25)).triangles() < mesh.triangles());
    }

    #[test]
    fn broken_meshes_give_an_empty_level() {
        let mut mesh = grid(2);
        mesh.indices[0] = 999;
        let part = simplify(&mesh, &rule(0.5));
        assert!(part.indices.is_empty());
    }

    #[test]
    fn only_generated_levels_get_meshes() {
        let mut def = LodAssetDef::new("models/tree.glb".into(), 0);
        def.levels = vec![
            LodLevelDef {
                distance: 10.0,
                source: LodSource::Auto(rule(0.5)),
            },
            LodLevelDef {
                distance: 20.0,
                source: LodSource::Model {
                    source: "models/tree_far.glb".into(),
                    scene: 0,
                },
            },
        ];
        let meshes = [grid(8), grid(4)];
        let cancel = AtomicBool::new(false);
        let made = generate(&def, &meshes, SourceStamp::default(), &cancel).unwrap();
        assert_eq!(made.levels.len(), 2);
        assert_eq!(made.levels[0].len(), 2);
        assert!(made.levels[1].is_empty());

        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            generate(&def, &meshes, SourceStamp::default(), &cancel),
            Err(Cancelled)
        );
    }

    #[test]
    fn distances_grow_with_the_model() {
        assert_eq!(auto_distances(1.0, 3), vec![12.0, 24.0, 48.0]);
        assert_eq!(auto_distances(5.0, 2), vec![60.0, 120.0]);
        assert_eq!(radius(&[grid(3)]), (18.0f32).sqrt());
    }
}
