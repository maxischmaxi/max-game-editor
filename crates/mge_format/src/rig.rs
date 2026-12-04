//! What a model's skeleton means: which bone is which body part, and its ik chains.
//!
//! A file next to the model, only the editor reads it. Games get the clips made with it.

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
}

impl RigDef {
    pub fn new(model: AssetRef, scene: u32) -> Self {
        Self {
            model,
            scene,
            humanoid: Vec::new(),
            ik_chains: Vec::new(),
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
        rig.ik_chains.push(IkChainDef {
            name: "left leg".to_owned(),
            tip: "mixamorig:LeftFoot".to_owned(),
            length: 2,
            pole: None,
        });
        assert_eq!(rig.humanoid[0].0, HumanBone::Hips);
        assert_eq!(RigDef::from_ron(&rig.to_ron().unwrap()).unwrap(), rig);
        assert_eq!(RigDef::from_bytes(&rig.to_bytes().unwrap()).unwrap(), rig);
        rig.set_human(HumanBone::Head, "");
        assert_eq!(rig.human(HumanBone::Head), None);
    }
}
