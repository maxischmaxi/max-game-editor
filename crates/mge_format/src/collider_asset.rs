use bevy_math::{IVec3, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, TransformDef};

/// Collision geometry of a model: the rules it is generated from and the result.
///
/// The runtime only reads `baked`, everything else is there to bake it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColliderAssetDef {
    /// Model the geometry was generated from.
    pub source: AssetRef,
    #[serde(default)]
    pub scene: u32,
    /// Identifies the model file the bake is based on.
    #[serde(default)]
    pub source_stamp: SourceStamp,
    #[serde(default)]
    pub parts: Vec<PartRule>,
    /// Hand placed shapes, in model space.
    #[serde(default)]
    pub manual: Vec<ManualShape>,
    /// Finished shapes, in model space.
    #[serde(default)]
    pub baked: Vec<BakedShape>,
    /// Where every bone a shape follows rests, in model space.
    #[serde(default)]
    pub bones: Vec<BoneRestDef>,
}

impl ColliderAssetDef {
    pub fn new(source: AssetRef, scene: u32) -> Self {
        Self {
            source,
            scene,
            source_stamp: SourceStamp::default(),
            parts: Vec::new(),
            manual: Vec::new(),
            baked: Vec::new(),
            bones: Vec::new(),
        }
    }

    /// Where a bone rests that shapes follow.
    pub fn bone_rest(&self, name: &str) -> Option<&TransformDef> {
        self.bones
            .iter()
            .find(|bone| bone.name == name)
            .map(|bone| &bone.pose)
    }

    /// Collider file that belongs to a model, "models/tree.glb" -> "models/tree.collider.ron".
    pub fn path_for(model: &AssetRef) -> AssetRef {
        let path = model.as_str();
        let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
        let stem = match path[name_start..].rfind('.') {
            Some(dot) if dot > 0 => &path[..name_start + dot],
            _ => path,
        };
        AssetRef(format!("{stem}.collider.ron"))
    }

    pub fn stats(&self) -> ColliderStats {
        let mut stats = ColliderStats::default();
        for shape in &self.baked {
            stats.add(&shape.geometry);
        }
        stats
    }
}

impl Document for ColliderAssetDef {
    const KIND: DocumentKind = DocumentKind::Collider;
    // shapes carry the bone they follow since version 6
    const OLDEST_BINARY: u32 = 6;
}

/// Size and content hash of a file, zero when unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SourceStamp {
    pub len: u64,
    pub hash: u64,
}

/// One drawn mesh of a model: a primitive of a glTF mesh, and which use of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PartKey {
    pub mesh: u32,
    pub primitive: u32,
    /// Counts up when the model uses the same primitive more than once.
    #[serde(default)]
    pub instance: u32,
    /// Only for display, not part of the identity.
    #[serde(default)]
    pub name: String,
}

impl PartKey {
    pub fn same_part(&self, other: &PartKey) -> bool {
        (self.mesh, self.primitive, self.instance) == (other.mesh, other.primitive, other.instance)
    }
}

/// How one part of the model turns into collision shapes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartRule {
    pub part: PartKey,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub algorithm: Algorithm,
    /// Bone or node of the model the shapes of this part move with.
    #[serde(default)]
    pub bone: Option<String>,
}

impl PartRule {
    pub fn new(part: PartKey) -> Self {
        Self {
            part,
            enabled: true,
            algorithm: Algorithm::default(),
            bone: None,
        }
    }
}

/// Rest pose of a bone, the pose the shapes that follow it were made in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoneRestDef {
    pub name: String,
    pub pose: TransformDef,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum Algorithm {
    /// The part does not collide.
    None,
    #[default]
    ConvexHull,
    /// Several convex hulls that follow concave shapes.
    Decomposition(VhacdDef),
    /// Every triangle of the part, only meant for static bodies.
    Trimesh,
    /// Triangle mesh with fewer triangles, only meant for static bodies.
    Simplified {
        /// Upper bound of the triangle count, 0 for no bound.
        target_triangles: u32,
        /// Vertices closer than this are merged, in model units.
        max_error: f32,
    },
    Voxels {
        voxel_size: f32,
        fill: VoxelFill,
    },
    /// A single primitive wrapped around the part.
    Fit(FitKind),
    /// The shapes were taken over into `manual`, nothing is generated anymore.
    Frozen,
    /// One shape per bone of a skinned part, each moves with its bone.
    Bones(BonesDef),
}

/// Settings of the shapes that follow the bones of a skinned part.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BonesDef {
    pub shape: BoneShape,
    /// What a bone moves has to be at least this long, in model units.
    /// Smaller pieces like fingers join the bone above.
    pub min_size: f32,
}

impl Default for BonesDef {
    fn default() -> Self {
        Self {
            shape: BoneShape::default(),
            min_size: 0.12,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BoneShape {
    #[default]
    Capsule,
    /// Box turned to wrap the piece tightly.
    Box,
    Hull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VoxelFill {
    /// Only the surface of the mesh.
    Surface,
    /// The surface and everything it encloses.
    #[default]
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Axis {
    X,
    #[default]
    Y,
    Z,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FitKind {
    /// Box along the model axes.
    Aabb,
    /// Box turned to wrap the part tightly.
    #[default]
    Obb,
    Sphere,
    /// `None` picks the longest axis of the part.
    Capsule {
        axis: Option<Axis>,
    },
    Cylinder {
        axis: Option<Axis>,
    },
}

/// Settings of the approximate convex decomposition.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VhacdDef {
    /// Voxels along the longest axis, more follows the shape closer and takes longer.
    pub resolution: u32,
    /// How concave a hull may stay, 0 to 1. Lower gives more hulls.
    pub concavity: f32,
    pub max_hulls: u32,
    /// Bias towards cuts along symmetry planes, 0 to 1.
    pub alpha: f32,
    /// Bias towards cuts along revolution axes, 0 to 1.
    pub beta: f32,
    /// Higher tests fewer cut planes, faster and coarser.
    pub plane_downsampling: u32,
    /// Higher uses fewer points per hull, faster and coarser.
    pub hull_downsampling: u32,
    pub fill: VoxelFill,
}

impl Default for VhacdDef {
    fn default() -> Self {
        Self {
            resolution: 64,
            concavity: 0.01,
            max_hulls: 16,
            alpha: 0.05,
            beta: 0.05,
            plane_downsampling: 4,
            hull_downsampling: 4,
            fill: VoxelFill::Solid,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManualShape {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub pose: TransformDef,
    pub geometry: BakedGeometry,
    /// Bone or node of the model the shape moves with.
    #[serde(default)]
    pub bone: Option<String>,
}

/// Where a baked shape comes from, as an index into `parts` or `manual`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeOrigin {
    Part(u32),
    Manual(u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BakedShape {
    pub origin: ShapeOrigin,
    /// In model space, for a shape that follows a bone while the bone rests.
    #[serde(default)]
    pub pose: TransformDef,
    pub geometry: BakedGeometry,
    /// Bone the shape moves with, its rest pose is in the `bones` of the file.
    #[serde(default)]
    pub bone: Option<String>,
}

/// Collision geometry ready to use. Sizes are full extents, not half extents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum BakedGeometry {
    Box {
        size: Vec3,
    },
    Sphere {
        radius: f32,
    },
    /// Capsule along the local y axis, `height` includes the two caps.
    Capsule {
        radius: f32,
        height: f32,
    },
    Cylinder {
        radius: f32,
        height: f32,
    },
    /// Convex hull, `indices` are its faces.
    Hull {
        points: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
    },
    Trimesh {
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
    },
    /// Cubes of edge length `size`, cell `c` spans `origin + c * size` to `origin + (c + 1) * size`.
    Voxels {
        size: f32,
        origin: Vec3,
        cells: Vec<IVec3>,
    },
}

impl BakedGeometry {
    /// Whether every index points at a corner there is, a damaged file can
    /// hold others and the physics would fail on them.
    pub fn indices_fit(&self) -> bool {
        let fit = |corners: &[Vec3], indices: &[[u32; 3]]| {
            (indices.iter().flatten()).all(|index| (*index as usize) < corners.len())
        };
        match self {
            Self::Hull { points, indices } => fit(points, indices),
            Self::Trimesh { vertices, indices } => fit(vertices, indices),
            _ => true,
        }
    }

    /// Whether it can go into a compound shape together with others.
    pub fn is_convex(&self) -> bool {
        !matches!(self, Self::Trimesh { .. } | Self::Voxels { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ColliderStats {
    pub shapes: usize,
    pub primitives: usize,
    pub hulls: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub voxels: usize,
}

impl ColliderStats {
    pub fn add(&mut self, geometry: &BakedGeometry) {
        self.shapes += 1;
        match geometry {
            BakedGeometry::Hull { points, indices } => {
                self.hulls += 1;
                self.vertices += points.len();
                self.triangles += indices.len();
            }
            BakedGeometry::Trimesh { vertices, indices } => {
                self.vertices += vertices.len();
                self.triangles += indices.len();
            }
            BakedGeometry::Voxels { cells, .. } => self.voxels += cells.len(),
            _ => self.primitives += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::References;

    fn sample() -> ColliderAssetDef {
        let mut def = ColliderAssetDef::new("models/car.glb".into(), 0);
        def.source_stamp = SourceStamp { len: 12, hash: 34 };
        def.parts = vec![
            PartRule {
                part: PartKey {
                    mesh: 0,
                    primitive: 0,
                    instance: 0,
                    name: "body".into(),
                },
                enabled: true,
                algorithm: Algorithm::Decomposition(VhacdDef::default()),
                bone: None,
            },
            PartRule {
                part: PartKey {
                    mesh: 1,
                    primitive: 0,
                    instance: 1,
                    name: "wheel".into(),
                },
                enabled: false,
                algorithm: Algorithm::Fit(FitKind::Cylinder {
                    axis: Some(Axis::X),
                }),
                bone: Some("wheel_fl".into()),
            },
        ];
        def.manual = vec![ManualShape {
            name: "bumper".into(),
            pose: TransformDef::from_translation(Vec3::Z),
            geometry: BakedGeometry::Box { size: Vec3::ONE },
            bone: Some("bumper".into()),
        }];
        def.bones = vec![BoneRestDef {
            name: "bumper".into(),
            pose: TransformDef::from_translation(Vec3::Y),
        }];
        def.baked = vec![
            BakedShape {
                origin: ShapeOrigin::Part(0),
                pose: TransformDef::IDENTITY,
                geometry: BakedGeometry::Hull {
                    points: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
                    indices: vec![[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]],
                },
                bone: None,
            },
            BakedShape {
                origin: ShapeOrigin::Part(0),
                pose: TransformDef::IDENTITY,
                geometry: BakedGeometry::Voxels {
                    size: 0.5,
                    origin: Vec3::ZERO,
                    cells: vec![IVec3::ZERO, IVec3::new(1, -2, 3)],
                },
                bone: None,
            },
            BakedShape {
                origin: ShapeOrigin::Manual(0),
                pose: TransformDef::from_translation(Vec3::Z),
                geometry: BakedGeometry::Box { size: Vec3::ONE },
                bone: Some("bumper".into()),
            },
        ];
        def
    }

    #[test]
    fn a_collider_survives_both_round_trips() {
        let def = sample();
        let back = ColliderAssetDef::from_ron(&def.to_ron().unwrap()).unwrap();
        assert_eq!(back, def);
        let back = ColliderAssetDef::from_bytes(&def.to_bytes().unwrap()).unwrap();
        assert_eq!(back, def);
    }

    #[test]
    fn a_short_collider_file_loads_with_defaults() {
        let text = r#"(version: 2, data: (
            source: "models/car.glb",
            parts: [(part: (mesh: 0, primitive: 0))],
        ))"#;
        let def = ColliderAssetDef::from_ron(text).unwrap();
        assert!(def.parts[0].enabled);
        assert_eq!(def.parts[0].algorithm, Algorithm::ConvexHull);
        assert!(def.baked.is_empty());
        assert!(def.parts[0].bone.is_none() && def.bones.is_empty());
    }

    #[test]
    fn a_shape_finds_the_rest_of_its_bone() {
        let def = sample();
        assert_eq!(
            def.bone_rest("bumper"),
            Some(&TransformDef::from_translation(Vec3::Y))
        );
        assert!(def.bone_rest("roof").is_none());
    }

    #[test]
    fn the_collider_of_a_model_sits_next_to_it() {
        let path = ColliderAssetDef::path_for(&"models/old.car/car.v2.glb".into());
        assert_eq!(path.as_str(), "models/old.car/car.v2.collider.ron");
        assert!(path.is_document());
        assert_eq!(
            path.to_binary().as_str(),
            "models/old.car/car.v2.collider.bin"
        );
        assert_eq!(
            ColliderAssetDef::path_for(&"car".into()).as_str(),
            "car.collider.ron"
        );
    }

    #[test]
    fn stats_count_what_was_baked() {
        let stats = sample().stats();
        assert_eq!(stats.shapes, 3);
        assert_eq!((stats.hulls, stats.vertices, stats.triangles), (1, 4, 4));
        assert_eq!((stats.voxels, stats.primitives), (2, 1));
    }

    #[test]
    fn a_collider_refers_to_its_model() {
        assert_eq!(sample().refs(), vec![AssetRef::new("models/car.glb")]);
    }

    #[test]
    fn indices_past_the_corners_do_not_fit() {
        let corners = vec![Vec3::ZERO, Vec3::X, Vec3::Y];
        let fits = BakedGeometry::Trimesh {
            vertices: corners.clone(),
            indices: vec![[0, 1, 2]],
        };
        assert!(fits.indices_fit());
        let past = BakedGeometry::Hull {
            points: corners,
            indices: vec![[0, 1, 3]],
        };
        assert!(!past.indices_fit());
        assert!(BakedGeometry::Sphere { radius: 1.0 }.indices_fit());
    }
}
