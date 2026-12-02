//! Turns the meshes of a model into collision shapes.
//!
//! Only the editor needs this, a game loads the finished shapes.

mod fit;
mod query;
mod simplify;
mod wire;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use bevy_math::Vec3;
use mge_format::{
    Algorithm, BakedGeometry, BakedShape, ColliderAssetDef, PartKey, ShapeOrigin, SourceStamp,
    TransformDef, VhacdDef, VoxelFill,
};
use parry3d::shape::ConvexPolyhedron;
use parry3d::transformation::vhacd::{VHACD, VHACDParameters};
use parry3d::transformation::voxelization::{FillMode, VoxelSet};

pub use fit::fit;
pub use query::{ray_shape, shape_bounds};
pub use simplify::simplify;
pub use wire::{shape_edges, wire_edges};

/// Most voxels along the longest side of a part.
pub const MAX_VOXEL_RESOLUTION: f32 = 256.0;

/// Triangles of one part of a model, in model space.
#[derive(Debug, Clone)]
pub struct PartMesh {
    pub key: PartKey,
    pub vertices: Vec<Vec3>,
    pub indices: Vec<[u32; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct Baked {
    pub shapes: Vec<BakedShape>,
    /// Parts that gave no shapes, and why.
    pub warnings: Vec<String>,
}

/// The bake was stopped from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

/// Generates the shapes of every part and appends the hand placed ones.
pub fn bake(
    def: &ColliderAssetDef,
    parts: &[PartMesh],
    cancel: &AtomicBool,
) -> Result<Baked, Cancelled> {
    let mut baked = Baked::default();
    for (index, rule) in def.parts.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Cancelled);
        }
        if !rule.enabled || matches!(rule.algorithm, Algorithm::None | Algorithm::Frozen) {
            continue;
        }
        let name = part_label(&rule.part);
        let Some(mesh) = parts.iter().find(|mesh| mesh.key.same_part(&rule.part)) else {
            baked
                .warnings
                .push(format!("{name}: not part of the model anymore"));
            continue;
        };
        match bake_part(&rule.algorithm, mesh) {
            Ok(shapes) => baked
                .shapes
                .extend(shapes.into_iter().map(|(pose, geometry)| BakedShape {
                    origin: ShapeOrigin::Part(index as u32),
                    pose,
                    geometry,
                })),
            Err(reason) => baked.warnings.push(format!("{name}: {reason}")),
        }
    }
    for (index, manual) in def.manual.iter().enumerate() {
        baked.shapes.push(BakedShape {
            origin: ShapeOrigin::Manual(index as u32),
            pose: TransformDef {
                scale: Vec3::ONE,
                ..manual.pose
            },
            geometry: manual.geometry.clone(),
        });
    }
    Ok(baked)
}

pub fn part_label(part: &PartKey) -> String {
    if part.name.is_empty() {
        format!("mesh {} / {}", part.mesh, part.primitive)
    } else {
        part.name.clone()
    }
}

type Shapes = Vec<(TransformDef, BakedGeometry)>;

fn bake_part(algorithm: &Algorithm, mesh: &PartMesh) -> Result<Shapes, String> {
    let (vertices, indices) = clean(&mesh.vertices, &mesh.indices);
    if indices.is_empty() {
        return Err("has no triangles".into());
    }
    let unposed = |geometry| vec![(TransformDef::IDENTITY, geometry)];
    match algorithm {
        Algorithm::None | Algorithm::Frozen => Ok(Vec::new()),
        Algorithm::ConvexHull => {
            let (points, indices) = hull(&vertices)?;
            Ok(unposed(BakedGeometry::Hull { points, indices }))
        }
        Algorithm::Decomposition(settings) => decompose(settings, &vertices, &indices),
        Algorithm::Trimesh => Ok(unposed(BakedGeometry::Trimesh { vertices, indices })),
        Algorithm::Simplified {
            target_triangles,
            max_error,
        } => {
            let (vertices, indices) = simplify(&vertices, &indices, *target_triangles, *max_error);
            if indices.is_empty() {
                return Err("nothing is left at this detail".into());
            }
            Ok(unposed(BakedGeometry::Trimesh { vertices, indices }))
        }
        Algorithm::Voxels { voxel_size, fill } => {
            voxelize(&vertices, &indices, *voxel_size, *fill).map(unposed)
        }
        Algorithm::Fit(kind) => Ok(vec![fit(&vertices, *kind)]),
    }
}

/// Drops triangles without area or with indices out of range.
fn clean(vertices: &[Vec3], indices: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let valid = |triangle: &&[u32; 3]| {
        let [a, b, c] = **triangle;
        let get = |index: u32| vertices.get(index as usize).copied();
        let (Some(a), Some(b), Some(c)) = (get(a), get(b), get(c)) else {
            return false;
        };
        a.is_finite()
            && b.is_finite()
            && c.is_finite()
            && (b - a).cross(c - a).length_squared() > 0.0
    };
    let indices: Vec<[u32; 3]> = indices.iter().filter(valid).copied().collect();
    simplify::compact(vertices, &indices)
}

/// Convex hull that the physics engine accepts, with its faces.
pub fn hull(points: &[Vec3]) -> Result<(Vec<Vec3>, Vec<[u32; 3]>), String> {
    const FLAT: &str = "is flat, a hull needs volume";
    if points.len() < 4 {
        return Err(FLAT.into());
    }
    // the hull code can panic on degenerate input
    let hull = catch_unwind(AssertUnwindSafe(|| {
        parry3d::transformation::try_convex_hull(points)
    }));
    let Ok(Ok((points, indices))) = hull else {
        return Err(FLAT.into());
    };
    let (min, max) = bounds(&points);
    let thin = (max - min).max_element().powi(3) * 1e-6;
    if volume(&points, &indices) <= thin
        || ConvexPolyhedron::from_convex_mesh(points.clone(), &indices).is_none()
    {
        return Err(FLAT.into());
    }
    Ok((points, indices))
}

/// Volume enclosed by a closed mesh.
fn volume(points: &[Vec3], indices: &[[u32; 3]]) -> f32 {
    let Some(base) = points.first().copied() else {
        return 0.0;
    };
    let signed: f32 = indices
        .iter()
        .map(|triangle| {
            let [a, b, c] = triangle.map(|index| points[index as usize] - base);
            a.dot(b.cross(c))
        })
        .sum();
    signed.abs() / 6.0
}

type HullMesh = (Vec<Vec3>, Vec<[u32; 3]>);

/// Joins the two hulls that grow the least, until at most `limit` are left.
fn merge_hulls(mut hulls: Vec<HullMesh>, limit: usize) -> Vec<HullMesh> {
    let joined = |a: &HullMesh, b: &HullMesh| -> Option<(f32, HullMesh)> {
        let points: Vec<Vec3> = a.0.iter().chain(&b.0).copied().collect();
        let merged = hull(&points).ok()?;
        let growth = volume(&merged.0, &merged.1) - volume(&a.0, &a.1) - volume(&b.0, &b.1);
        Some((growth, merged))
    };
    while hulls.len() > limit.max(1) {
        let mut best: Option<(f32, usize, usize, HullMesh)> = None;
        for first in 0..hulls.len() {
            for second in first + 1..hulls.len() {
                let Some((growth, merged)) = joined(&hulls[first], &hulls[second]) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(least, ..)| growth < *least) {
                    best = Some((growth, first, second, merged));
                }
            }
        }
        let Some((_, first, second, merged)) = best else {
            break;
        };
        hulls.swap_remove(second);
        hulls[first] = merged;
    }
    hulls
}

/// Hull of moved hull points, `None` when they have no volume anymore.
pub fn rehull(points: &[Vec3]) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    hull(points).ok()
}

fn fill_mode(fill: VoxelFill) -> FillMode {
    match fill {
        VoxelFill::Surface => FillMode::SurfaceOnly,
        VoxelFill::Solid => FillMode::FloodFill {
            detect_cavities: false,
        },
    }
}

fn decompose(
    settings: &VhacdDef,
    vertices: &[Vec3],
    indices: &[[u32; 3]],
) -> Result<Shapes, String> {
    let params = VHACDParameters {
        resolution: settings.resolution.clamp(8, 256),
        concavity: settings.concavity.clamp(0.0, 1.0),
        alpha: settings.alpha.clamp(0.0, 1.0),
        beta: settings.beta.clamp(0.0, 1.0),
        plane_downsampling: settings.plane_downsampling.clamp(1, 16),
        convex_hull_downsampling: settings.hull_downsampling.clamp(1, 16),
        max_convex_hulls: settings.max_hulls.clamp(1, 1024),
        fill_mode: fill_mode(settings.fill),
        convex_hull_approximation: true,
    };
    let downsampling = params.convex_hull_downsampling;
    let hulls = catch_unwind(AssertUnwindSafe(|| {
        VHACD::decompose(&params, vertices, indices, false).compute_convex_hulls(downsampling)
    }))
    .map_err(|_| "the decomposition failed on this mesh".to_string())?;

    // the voxel hulls are rebuilt so every one is valid for the physics engine
    let hulls: Vec<HullMesh> = hulls
        .into_iter()
        .filter_map(|(points, _)| hull(&points).ok())
        .collect();
    // the decomposition treats its limit as a rough depth, not as a count
    let shapes: Shapes = merge_hulls(hulls, settings.max_hulls as usize)
        .into_iter()
        .map(|(points, indices)| {
            (
                TransformDef::IDENTITY,
                BakedGeometry::Hull { points, indices },
            )
        })
        .collect();
    if shapes.is_empty() {
        return Err("the decomposition found no volume".into());
    }
    Ok(shapes)
}

fn voxelize(
    vertices: &[Vec3],
    indices: &[[u32; 3]],
    voxel_size: f32,
    fill: VoxelFill,
) -> Result<BakedGeometry, String> {
    if voxel_size.is_nan() || voxel_size <= 0.0 {
        return Err("the voxel size has to be above zero".into());
    }
    let (min, max) = bounds(vertices);
    if (max - min).max_element() / voxel_size > MAX_VOXEL_RESOLUTION {
        return Err(format!(
            "the voxel size is too small, at most {MAX_VOXEL_RESOLUTION} voxels fit along a side"
        ));
    }
    let set = catch_unwind(AssertUnwindSafe(|| {
        VoxelSet::with_voxel_size(vertices, indices, voxel_size, fill_mode(fill), false)
    }))
    .map_err(|_| "the voxelization failed on this mesh".to_string())?;
    if set.is_empty() {
        return Err("no voxel is filled".into());
    }
    Ok(BakedGeometry::Voxels {
        size: set.scale,
        // voxel coordinates name the center of a cell
        origin: set.origin - Vec3::splat(set.scale * 0.5),
        cells: set.voxels().iter().map(|voxel| voxel.coords).collect(),
    })
}

pub(crate) fn bounds(points: &[Vec3]) -> (Vec3, Vec3) {
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    for point in points {
        min = min.min(*point);
        max = max.max(*point);
    }
    if points.is_empty() {
        (Vec3::ZERO, Vec3::ZERO)
    } else {
        (min, max)
    }
}

/// Stamp to notice that a model file changed since the bake.
pub fn stamp(bytes: &[u8]) -> SourceStamp {
    // fnv-1a
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    SourceStamp {
        len: bytes.len() as u64,
        hash,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use mge_format::{FitKind, PartRule};

    pub fn cuboid(min: Vec3, max: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let corner = |index: u32| {
            Vec3::new(
                if index & 1 == 0 { min.x } else { max.x },
                if index & 2 == 0 { min.y } else { max.y },
                if index & 4 == 0 { min.z } else { max.z },
            )
        };
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let indices = quads
            .iter()
            .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
            .collect();
        ((0..8).map(corner).collect(), indices)
    }

    /// Finely cut box, so there is something to simplify.
    pub fn grid_box(size: f32, cuts: u32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let step = size / cuts as f32;
        for axis in 0..3 {
            for side in [0.0, size] {
                let base = vertices.len() as u32;
                for i in 0..=cuts {
                    for j in 0..=cuts {
                        let mut point = [0.0; 3];
                        point[axis] = side;
                        point[(axis + 1) % 3] = i as f32 * step;
                        point[(axis + 2) % 3] = j as f32 * step;
                        vertices.push(Vec3::from(point));
                    }
                }
                let row = cuts + 1;
                for i in 0..cuts {
                    for j in 0..cuts {
                        let a = base + i * row + j;
                        indices.push([a, a + row, a + row + 1]);
                        indices.push([a, a + row + 1, a + 1]);
                    }
                }
            }
        }
        (vertices, indices)
    }

    fn l_shape() -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let (mut vertices, mut indices) = cuboid(Vec3::ZERO, Vec3::new(3.0, 1.0, 1.0));
        let (more, more_indices) = cuboid(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 3.0, 1.0));
        let base = vertices.len() as u32;
        vertices.extend(more);
        indices.extend(more_indices.iter().map(|t| t.map(|index| index + base)));
        (vertices, indices)
    }

    fn part(mesh: (Vec<Vec3>, Vec<[u32; 3]>)) -> PartMesh {
        PartMesh {
            key: key(),
            vertices: mesh.0,
            indices: mesh.1,
        }
    }

    fn key() -> PartKey {
        PartKey {
            mesh: 0,
            primitive: 0,
            instance: 0,
            name: "part".into(),
        }
    }

    fn bake_one(algorithm: Algorithm, mesh: (Vec<Vec3>, Vec<[u32; 3]>)) -> Baked {
        let mut def = ColliderAssetDef::new("model.glb".into(), 0);
        def.parts = vec![PartRule {
            part: key(),
            enabled: true,
            algorithm,
        }];
        bake(&def, &[part(mesh)], &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn the_hull_of_a_box_has_its_eight_corners() {
        let baked = bake_one(Algorithm::ConvexHull, grid_box(2.0, 4));
        let [shape] = &baked.shapes[..] else {
            panic!("{baked:?}");
        };
        let BakedGeometry::Hull { points, .. } = &shape.geometry else {
            panic!("{shape:?}");
        };
        assert_eq!(points.len(), 8);
    }

    #[test]
    fn a_flat_part_gives_a_warning_instead_of_a_hull() {
        let flat = (
            vec![Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::X + Vec3::Z],
            vec![[0, 1, 2], [1, 3, 2]],
        );
        let baked = bake_one(Algorithm::ConvexHull, flat);
        assert!(baked.shapes.is_empty());
        assert_eq!(baked.warnings.len(), 1);
    }

    #[test]
    fn a_concave_part_is_split_into_hulls() {
        let baked = bake_one(Algorithm::Decomposition(VhacdDef::default()), l_shape());
        assert!(baked.shapes.len() >= 2, "{} hulls", baked.shapes.len());
        assert!(baked.warnings.is_empty());

        let limited = VhacdDef {
            max_hulls: 1,
            ..VhacdDef::default()
        };
        let baked = bake_one(Algorithm::Decomposition(limited), l_shape());
        assert_eq!(baked.shapes.len(), 1);
    }

    #[test]
    fn voxels_cover_the_part_and_nothing_else() {
        let algorithm = Algorithm::Voxels {
            voxel_size: 0.25,
            fill: VoxelFill::Solid,
        };
        let baked = bake_one(algorithm, cuboid(Vec3::ZERO, Vec3::splat(2.0)));
        let shape = &baked.shapes[0];
        let BakedGeometry::Voxels { cells, .. } = &shape.geometry else {
            panic!("{shape:?}");
        };
        assert!(cells.len() >= 8 * 8 * 8, "{} cells", cells.len());

        let hit = ray_shape(Vec3::new(1.0, 10.0, 1.0), Vec3::NEG_Y, shape).unwrap();
        assert!((hit - 8.0).abs() < 0.3, "hit after {hit}");
        assert!(ray_shape(Vec3::new(5.0, 10.0, 1.0), Vec3::NEG_Y, shape).is_none());
        let (min, max) = shape_bounds(shape);
        assert!(min.distance(Vec3::ZERO) < 0.5 && max.distance(Vec3::splat(2.0)) < 0.5);
    }

    #[test]
    fn a_too_fine_voxel_size_is_refused() {
        let algorithm = Algorithm::Voxels {
            voxel_size: 0.001,
            fill: VoxelFill::Solid,
        };
        let baked = bake_one(algorithm, cuboid(Vec3::ZERO, Vec3::splat(2.0)));
        assert!(baked.shapes.is_empty());
        assert_eq!(baked.warnings.len(), 1);
    }

    #[test]
    fn a_fitted_box_matches_the_part() {
        let mesh = cuboid(Vec3::new(1.0, 0.0, 0.0), Vec3::new(3.0, 1.0, 4.0));
        let baked = bake_one(Algorithm::Fit(FitKind::Aabb), mesh);
        let shape = &baked.shapes[0];
        assert_eq!(shape.pose.translation, Vec3::new(2.0, 0.5, 2.0));
        assert_eq!(
            shape.geometry,
            BakedGeometry::Box {
                size: Vec3::new(2.0, 1.0, 4.0)
            }
        );
    }

    #[test]
    fn disabled_and_missing_parts_give_no_shapes() {
        let mut def = ColliderAssetDef::new("model.glb".into(), 0);
        let rule = |mesh, enabled| PartRule {
            part: PartKey { mesh, ..key() },
            enabled,
            algorithm: Algorithm::ConvexHull,
        };
        def.parts = vec![rule(0, false), rule(7, true)];
        let parts = [part(cuboid(Vec3::ZERO, Vec3::ONE))];
        let baked = bake(&def, &parts, &AtomicBool::new(false)).unwrap();
        assert!(baked.shapes.is_empty());
        assert_eq!(baked.warnings.len(), 1);
        assert_eq!(
            bake(&def, &parts, &AtomicBool::new(true)).unwrap_err(),
            Cancelled
        );
    }

    #[test]
    fn the_stamp_follows_the_content() {
        assert_eq!(stamp(b"abc"), stamp(b"abc"));
        assert_ne!(stamp(b"abc"), stamp(b"abd"));
        assert_eq!(stamp(b"abc").len, 3);
    }
}
