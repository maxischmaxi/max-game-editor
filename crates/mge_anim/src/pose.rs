use bevy_math::{Quat, Vec3};
use mge_format::AnimClipDef;

/// Local transform of a bone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoneTransform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl BoneTransform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// Blend towards `other`, `weight` of 0 keeps this transform.
    pub fn blend(self, other: Self, weight: f32) -> Self {
        Self {
            translation: self.translation.lerp(other.translation, weight),
            rotation: self.rotation.slerp(other.rotation, weight),
            scale: self.scale.lerp(other.scale, weight),
        }
    }
}

impl Default for BoneTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Which bone each track of a clip moves, for one skeleton.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClipBinding {
    /// Bone index per track, `None` when the skeleton has no bone of that name.
    pub bones: Vec<Option<usize>>,
}

impl ClipBinding {
    /// Matches the tracks of a clip to bones by name, the first bone of a name wins.
    pub fn new<S: AsRef<str>>(clip: &AnimClipDef, names: &[S]) -> Self {
        let bones = clip
            .tracks
            .iter()
            .map(|track| names.iter().position(|name| name.as_ref() == track.bone))
            .collect();
        Self { bones }
    }

    /// Number of tracks that found their bone.
    pub fn bound(&self) -> usize {
        self.bones.iter().flatten().count()
    }
}
