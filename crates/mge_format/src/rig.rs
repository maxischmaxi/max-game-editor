//! What a model's skeleton means: which bone is which body part, and its ik chains.
//!
//! A file next to the model. Games read it for ik chains and to play clips of other models.

use bevy_math::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// Body part a bone stands for, the common ground between two skeletons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HumanBone {
    Hips,
    Spine,
    Chest,
    UpperChest,
    Neck,
    Head,
    LeftShoulder,
    LeftUpperArm,
    LeftLowerArm,
    LeftHand,
    RightShoulder,
    RightUpperArm,
    RightLowerArm,
    RightHand,
    LeftUpperLeg,
    LeftLowerLeg,
    LeftFoot,
    LeftToes,
    RightUpperLeg,
    RightLowerLeg,
    RightFoot,
    RightToes,
}

impl HumanBone {
    pub const ALL: [HumanBone; 22] = [
        HumanBone::Hips,
        HumanBone::Spine,
        HumanBone::Chest,
        HumanBone::UpperChest,
        HumanBone::Neck,
        HumanBone::Head,
        HumanBone::LeftShoulder,
        HumanBone::LeftUpperArm,
        HumanBone::LeftLowerArm,
        HumanBone::LeftHand,
        HumanBone::RightShoulder,
        HumanBone::RightUpperArm,
        HumanBone::RightLowerArm,
        HumanBone::RightHand,
        HumanBone::LeftUpperLeg,
        HumanBone::LeftLowerLeg,
        HumanBone::LeftFoot,
        HumanBone::LeftToes,
        HumanBone::RightUpperLeg,
        HumanBone::RightLowerLeg,
        HumanBone::RightFoot,
        HumanBone::RightToes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HumanBone::Hips => "hips",
            HumanBone::Spine => "spine",
            HumanBone::Chest => "chest",
            HumanBone::UpperChest => "upper chest",
            HumanBone::Neck => "neck",
            HumanBone::Head => "head",
            HumanBone::LeftShoulder => "left shoulder",
            HumanBone::LeftUpperArm => "left upper arm",
            HumanBone::LeftLowerArm => "left lower arm",
            HumanBone::LeftHand => "left hand",
            HumanBone::RightShoulder => "right shoulder",
            HumanBone::RightUpperArm => "right upper arm",
            HumanBone::RightLowerArm => "right lower arm",
            HumanBone::RightHand => "right hand",
            HumanBone::LeftUpperLeg => "left upper leg",
            HumanBone::LeftLowerLeg => "left lower leg",
            HumanBone::LeftFoot => "left foot",
            HumanBone::LeftToes => "left toes",
            HumanBone::RightUpperLeg => "right upper leg",
            HumanBone::RightLowerLeg => "right lower leg",
            HumanBone::RightFoot => "right foot",
            HumanBone::RightToes => "right toes",
        }
    }
}

/// Bones that turn together so the last of them reaches a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IkChainDef {
    pub name: String,
    /// Bone that is put on the target.
    pub tip: String,
    /// How many bones above the tip turn, 2 for an arm or a leg.
    pub length: u32,
    /// Bone the middle of a chain of two bends towards.
    #[serde(default)]
    pub pole: Option<String>,
    /// How much of a target the chain takes on at most.
    #[serde(default = "one")]
    pub weight: f32,
    /// The tip turns the way a target faces, when the target says so.
    #[serde(default)]
    pub rotate_tip: bool,
}

fn one() -> f32 {
    1.0
}

impl IkChainDef {
    pub fn new(name: impl Into<String>, tip: impl Into<String>, length: u32) -> Self {
        Self {
            name: name.into(),
            tip: tip.into(),
            length,
            pole: None,
            weight: 1.0,
            rotate_tip: false,
        }
    }
}

/// A bone of the model as it stands at rest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RigBone {
    pub name: String,
    /// Index into the bones, always one that comes before.
    pub parent: Option<u32>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RigDef {
    pub model: AssetRef,
    #[serde(default)]
    pub scene: u32,
    /// Bone name per body part, parts the skeleton lacks are left out.
    #[serde(default)]
    pub humanoid: Vec<(HumanBone, String)>,
    #[serde(default)]
    pub ik_chains: Vec<IkChainDef>,
    /// The bones of the model, parents first. Written by the editor, so games can play clips
    /// of another model without reading the model of the clip.
    #[serde(default)]
    pub skeleton: Vec<RigBone>,
    /// Rotations that put the bones into a T pose, for a model that rests in another pose.
    #[serde(default)]
    pub t_pose: Vec<(String, Quat)>,
}

impl RigDef {
    pub fn new(model: AssetRef, scene: u32) -> Self {
        Self {
            model,
            scene,
            humanoid: Vec::new(),
            ik_chains: Vec::new(),
            skeleton: Vec::new(),
            t_pose: Vec::new(),
        }
    }

    /// Rig file that belongs to a model, "models/hero.glb" -> "models/hero.rig.ron".
    pub fn path_for(model: &AssetRef) -> AssetRef {
        let path = model.as_str();
        let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
        let stem = match path[name_start..].rfind('.') {
            Some(dot) if dot > 0 => &path[..name_start + dot],
            _ => path,
        };
        AssetRef(format!("{stem}.rig.ron"))
    }

    /// Name of the bone that stands for a body part.
    pub fn human(&self, part: HumanBone) -> Option<&str> {
        self.humanoid
            .iter()
            .find(|(each, _)| *each == part)
            .map(|(_, bone)| bone.as_str())
    }

    /// Says which bone a body part is, an empty name forgets the part.
    pub fn set_human(&mut self, part: HumanBone, bone: &str) {
        self.humanoid.retain(|(each, _)| *each != part);
        if !bone.is_empty() {
            self.humanoid.push((part, bone.to_owned()));
            self.humanoid
                .sort_by_key(|(part, _)| HumanBone::ALL.iter().position(|each| each == part));
        }
    }
}

impl Document for RigDef {
    const KIND: DocumentKind = DocumentKind::Rig;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rig_file_sits_next_to_its_model() {
        let path = RigDef::path_for(&AssetRef::new("assets/models/hero.glb"));
        assert_eq!(path.as_str(), "assets/models/hero.rig.ron");
    }

    #[test]
    fn a_rig_survives_both_encodings() {
        let mut rig = RigDef::new(AssetRef::new("assets/models/hero.glb"), 0);
        rig.set_human(HumanBone::Head, "mixamorig:Head");
        rig.set_human(HumanBone::Hips, "mixamorig:Hips");
        rig.skeleton.push(RigBone {
            name: "mixamorig:Hips".to_owned(),
            parent: None,
            translation: Vec3::Y,
            rotation: Quat::from_rotation_x(0.5),
            scale: Vec3::ONE,
        });
        rig.t_pose
            .push(("mixamorig:LeftArm".to_owned(), Quat::from_rotation_z(0.7)));
        rig.ik_chains
            .push(IkChainDef::new("left leg", "mixamorig:LeftFoot", 2));
        assert_eq!(rig.humanoid[0].0, HumanBone::Hips);
        assert_eq!(RigDef::from_ron(&rig.to_ron().unwrap()).unwrap(), rig);
        assert_eq!(RigDef::from_bytes(&rig.to_bytes().unwrap()).unwrap(), rig);
        rig.set_human(HumanBone::Head, "");
        assert_eq!(rig.human(HumanBone::Head), None);
    }

    #[test]
    fn a_chain_saved_before_it_had_a_weight_takes_all_of_a_target() {
        let text = r#"(name: "arm", tip: "hand", length: 2)"#;
        let chain: IkChainDef = ron::from_str(text).unwrap();
        assert_eq!(chain, IkChainDef::new("arm", "hand", 2));
    }
}
