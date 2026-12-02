use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, SourceStamp};

/// Detail levels of a model: which ones exist and at what distance they take over.
///
/// The original model is level 0, `levels` follow it. Generated geometry lives
/// in a [`LodMeshesDef`] next to this file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodAssetDef {
    /// Model the levels belong to.
    pub source: AssetRef,
    #[serde(default)]
    pub scene: u32,
    /// Identifies the model file the generated levels are based on.
    #[serde(default)]
    pub source_stamp: SourceStamp,
    /// Levels after the original, nearest first.
    #[serde(default)]
    pub levels: Vec<LodLevelDef>,
    #[serde(default)]
    pub crossfade: CrossfadeDef,
    /// Distance the model disappears at, 0 draws it at any distance.
    #[serde(default)]
    pub cull_distance: f32,
}

impl LodAssetDef {
    pub fn new(source: AssetRef, scene: u32) -> Self {
        Self {
            source,
            scene,
            source_stamp: SourceStamp::default(),
            levels: Vec::new(),
            crossfade: CrossfadeDef::default(),
            cull_distance: 0.0,
        }
    }

    /// Lod file that belongs to a model, "models/tree.glb" -> "models/tree.lod.ron".
    pub fn path_for(model: &AssetRef) -> AssetRef {
        let path = model.as_str();
        let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
        let stem = match path[name_start..].rfind('.') {
            Some(dot) if dot > 0 => &path[..name_start + dot],
            _ => path,
        };
        AssetRef(format!("{stem}.lod.ron"))
    }

    /// Generated geometry of a lod file, "models/tree.lod.ron" -> "models/tree.lodmesh.bin".
    pub fn meshes_path(lod: &AssetRef) -> AssetRef {
        let path = lod.as_str();
        let stem = path
            .strip_suffix(".lod.ron")
            .or_else(|| path.strip_suffix(".lod.bin"))
            .unwrap_or(path);
        AssetRef(format!("{stem}.lodmesh.bin"))
    }

    /// Whether any level needs generated geometry.
    pub fn has_generated(&self) -> bool {
        self.levels
            .iter()
            .any(|level| matches!(level.source, LodSource::Auto(_)))
    }

    /// Level drawn at a distance, 0 is the original. `None` when the model is culled.
    pub fn level_at(&self, distance: f32) -> Option<u8> {
        if self.cull_distance > 0.0 && distance >= self.cull_distance {
            return None;
        }
        let level = self
            .levels
            .iter()
            .take_while(|level| distance >= level.distance)
            .count();
        Some(level.min(u8::MAX as usize) as u8)
    }
}

impl Document for LodAssetDef {
    const KIND: DocumentKind = DocumentKind::Lod;
    const OLDEST_BINARY: u32 = 2;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodLevelDef {
    /// Camera distance this level takes over at.
    pub distance: f32,
    pub source: LodSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LodSource {
    /// Simplified from the original model.
    Auto(SimplifyDef),
    /// A hand made model.
    Model { source: AssetRef, scene: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimplifyDef {
    /// Share of the original triangles to keep, 0 to 1.
    pub ratio: f32,
    /// How far the surface may move, relative to the size of the mesh.
    pub max_error: f32,
    /// Keeps open edges in place, for meshes that must line up with others.
    pub lock_border: bool,
}

impl Default for SimplifyDef {
    fn default() -> Self {
        Self {
            ratio: 0.5,
            max_error: 0.05,
            lock_border: false,
        }
    }
}

/// Blend between two levels instead of a hard switch.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrossfadeDef {
    pub enabled: bool,
    /// Length of the blend as a fraction of the switch distance.
    pub width: f32,
}

impl Default for CrossfadeDef {
    fn default() -> Self {
        Self {
            enabled: true,
            width: 0.1,
        }
    }
}

/// Points an entity with a model at the detail levels of that model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LodDef {
    pub asset: AssetRef,
}

/// Generated geometry of the levels of a [`LodAssetDef`], only stored as binary.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LodMeshesDef {
    pub source_stamp: SourceStamp,
    /// One entry per level, empty for hand made levels.
    pub levels: Vec<Vec<LodPartMesh>>,
}

impl Document for LodMeshesDef {
    const KIND: DocumentKind = DocumentKind::LodMeshes;
    const OLDEST_BINARY: u32 = 2;
}

/// A simplified primitive, stored as a selection of the vertices of the original.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LodPartMesh {
    pub mesh: u32,
    pub primitive: u32,
    /// Vertex count of the original primitive, guards against a changed model.
    pub source_vertices: u32,
    /// Original vertices that are kept, in their new order.
    pub keep: Vec<u32>,
    /// Triangles, as indices into `keep`.
    pub indices: Vec<u32>,
}

impl LodPartMesh {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::References;

    fn sample() -> LodAssetDef {
        let mut def = LodAssetDef::new("models/tree.glb".into(), 0);
        def.source_stamp = SourceStamp { len: 12, hash: 34 };
        def.levels = vec![
            LodLevelDef {
                distance: 20.0,
                source: LodSource::Auto(SimplifyDef::default()),
            },
            LodLevelDef {
                distance: 60.0,
                source: LodSource::Model {
                    source: "models/tree_far.glb".into(),
                    scene: 0,
                },
            },
        ];
        def.cull_distance = 200.0;
        def
    }

    #[test]
    fn lod_documents_survive_both_round_trips() {
        let def = sample();
        let back = LodAssetDef::from_ron(&def.to_ron().unwrap()).unwrap();
        assert_eq!(back, def);
        let back = LodAssetDef::from_bytes(&def.to_bytes().unwrap()).unwrap();
        assert_eq!(back, def);

        let meshes = LodMeshesDef {
            source_stamp: def.source_stamp,
            levels: vec![
                vec![LodPartMesh {
                    mesh: 0,
                    primitive: 1,
                    source_vertices: 4,
                    keep: vec![0, 2, 3],
                    indices: vec![0, 1, 2],
                }],
                Vec::new(),
            ],
        };
        let back = LodMeshesDef::from_bytes(&meshes.to_bytes().unwrap()).unwrap();
        assert_eq!(back, meshes);
    }

    #[test]
    fn a_short_lod_file_loads_with_defaults() {
        let text = r#"(version: 2, data: (
            source: "models/tree.glb",
            levels: [(distance: 10.0, source: Auto(()))],
        ))"#;
        let def = LodAssetDef::from_ron(text).unwrap();
        assert_eq!(
            def.levels[0].source,
            LodSource::Auto(SimplifyDef::default())
        );
        assert!(def.crossfade.enabled);
        assert_eq!(def.cull_distance, 0.0);
    }

    #[test]
    fn the_lod_files_of_a_model_sit_next_to_it() {
        let path = LodAssetDef::path_for(&"models/old.tree/tree.v2.glb".into());
        assert_eq!(path.as_str(), "models/old.tree/tree.v2.lod.ron");
        assert!(path.is_document());
        assert_eq!(path.to_binary().as_str(), "models/old.tree/tree.v2.lod.bin");
        let meshes = LodAssetDef::meshes_path(&path);
        assert_eq!(meshes.as_str(), "models/old.tree/tree.v2.lodmesh.bin");
        assert_eq!(LodAssetDef::meshes_path(&path.to_binary()), meshes);
        assert!(meshes.is_document());
        assert_eq!(meshes.to_binary(), meshes);
    }

    #[test]
    fn the_level_follows_the_distance() {
        let def = sample();
        assert_eq!(def.level_at(0.0), Some(0));
        assert_eq!(def.level_at(19.9), Some(0));
        assert_eq!(def.level_at(20.0), Some(1));
        assert_eq!(def.level_at(150.0), Some(2));
        assert_eq!(def.level_at(200.0), None);
        assert!(def.has_generated());
    }

    #[test]
    fn a_lod_refers_to_its_models() {
        assert_eq!(
            sample().refs(),
            vec![
                AssetRef::new("models/tree.glb"),
                AssetRef::new("models/tree_far.glb")
            ]
        );
    }
}
