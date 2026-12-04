use bevy_math::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

/// Motion of the bones of a model over time.
///
/// Bones are addressed by name, so a clip fits every model whose skeleton uses
/// the same names. A bone without a track keeps its rest pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimClipDef {
    /// Model the clip was made on, the editor shows it on this one.
    #[serde(default)]
    pub model: Option<AssetRef>,
    /// Length in seconds.
    pub duration: f32,
    /// Frames per second the timeline snaps to.
    #[serde(default = "default_frame_rate")]
    pub frame_rate: f32,
    #[serde(default = "default_looping")]
    pub looping: bool,
    #[serde(default)]
    pub tracks: Vec<BoneTrackDef>,
    /// Markers a game is told about, sorted by time.
    #[serde(default)]
    pub events: Vec<AnimEventDef>,
    #[serde(default)]
    pub root_motion: RootMotionDef,
    /// Weights of morph targets over time.
    #[serde(default)]
    pub morphs: Vec<MorphTrackDef>,
}

/// How far one morph target of a mesh is in, from 0 to 1.
///
/// Targets go by name as bones do, so a clip fits every model that names them alike.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MorphTrackDef {
    /// Name of the node that carries the mesh, empty for every mesh with such a target.
    #[serde(default)]
    pub mesh: String,
    pub target: String,
    pub weight: ScalarCurve,
}

fn default_frame_rate() -> f32 {
    30.0
}

fn default_looping() -> bool {
    true
}

impl AnimClipDef {
    pub fn new(duration: f32) -> Self {
        Self {
            model: None,
            duration,
            frame_rate: default_frame_rate(),
            looping: default_looping(),
            tracks: Vec::new(),
            events: Vec::new(),
            root_motion: RootMotionDef::default(),
            morphs: Vec::new(),
        }
    }

    pub fn morph(&self, mesh: &str, target: &str) -> Option<&MorphTrackDef> {
        self.morphs
            .iter()
            .find(|track| track.mesh == mesh && track.target == target)
    }

    /// The track of a morph target, added when the target has none yet.
    pub fn morph_mut(&mut self, mesh: &str, target: &str) -> &mut MorphTrackDef {
        let found = self
            .morphs
            .iter()
            .position(|track| track.mesh == mesh && track.target == target);
        let index = match found {
            Some(index) => index,
            None => {
                self.morphs.push(MorphTrackDef {
                    mesh: mesh.to_owned(),
                    target: target.to_owned(),
                    weight: ScalarCurve::default(),
                });
                self.morphs.len() - 1
            }
        };
        &mut self.morphs[index]
    }

    pub fn track(&self, bone: &str) -> Option<&BoneTrackDef> {
        self.tracks.iter().find(|track| track.bone == bone)
    }

    /// The track of a bone, added when the bone has none yet.
    pub fn track_mut(&mut self, bone: &str) -> &mut BoneTrackDef {
        let index = match self.tracks.iter().position(|track| track.bone == bone) {
            Some(index) => index,
            None => {
                self.tracks.push(BoneTrackDef::new(bone));
                self.tracks.len() - 1
            }
        };
        &mut self.tracks[index]
    }
}

impl Document for AnimClipDef {
    const KIND: DocumentKind = DocumentKind::Anim;

    // key lists are long, what is nested deeply stays on one line
    fn to_ron(&self) -> Result<String, crate::FormatError> {
        crate::io::to_ron_with_depth(self, 5)
    }
}

/// Keys of one bone. A channel at rest keeps the value of the rest pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoneTrackDef {
    pub bone: String,
    #[serde(default)]
    pub translation: Vec3Channel,
    #[serde(default)]
    pub rotation: RotChannel,
    #[serde(default)]
    pub scale: Vec3Channel,
}

impl BoneTrackDef {
    pub fn new(bone: impl Into<String>) -> Self {
        Self {
            bone: bone.into(),
            translation: Vec3Channel::Rest,
            rotation: RotChannel::Rest,
            scale: Vec3Channel::Rest,
        }
    }

    pub fn is_rest(&self) -> bool {
        self.translation == Vec3Channel::Rest
            && self.rotation == RotChannel::Rest
            && self.scale == Vec3Channel::Rest
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum Vec3Channel {
    #[default]
    Rest,
    /// Dense keys as they come out of an import, blended linearly. Sorted by time.
    Sampled(Vec<(f32, Vec3)>),
    /// One curve per axis, the form the curve editor works on.
    Curves([ScalarCurve; 3]),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum RotChannel {
    #[default]
    Rest,
    /// Dense keys as they come out of an import, blended along the shortest arc.
    Sampled(Vec<(f32, Quat)>),
    /// Euler angles in radians, applied in the order y, x, z.
    Euler([ScalarCurve; 3]),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ScalarCurve {
    /// Sorted by time.
    pub keys: Vec<ScalarKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScalarKey {
    pub t: f32,
    pub v: f32,
    /// How the curve runs from this key to the next.
    #[serde(default)]
    pub interp: Interp,
    #[serde(default)]
    pub tangent: TangentMode,
    /// Slope arriving at the key, in value per second.
    #[serde(default)]
    pub tan_in: f32,
    /// Slope leaving the key, in value per second.
    #[serde(default)]
    pub tan_out: f32,
}

impl ScalarKey {
    pub fn new(t: f32, v: f32) -> Self {
        Self {
            t,
            v,
            interp: Interp::default(),
            tangent: TangentMode::default(),
            tan_in: 0.0,
            tan_out: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Interp {
    Step,
    Linear,
    #[default]
    Cubic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TangentMode {
    /// Slopes follow the neighbouring keys.
    #[default]
    Auto,
    Flat,
    /// Set by hand, both sides share one slope.
    Free,
    /// Set by hand, each side has its own slope.
    Broken,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimEventDef {
    pub time: f32,
    pub name: String,
    #[serde(default)]
    pub value: EventValue,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum EventValue {
    #[default]
    None,
    Float(f32),
    Int(i32),
    Text(String),
}

/// Turns the travel of one bone into movement of the whole character.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RootMotionDef {
    /// Bone whose travel is taken out of the pose, usually the hips.
    pub bone: String,
    pub mode: RootMotionMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RootMotionMode {
    #[default]
    Off,
    /// Travel on the ground plane.
    Planar,
    /// Travel on the ground plane and turning around the up axis.
    PlanarYaw,
    /// Travel and turning on all axes.
    Full,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::References;

    fn sample() -> AnimClipDef {
        let mut clip = AnimClipDef::new(1.0);
        clip.model = Some("assets/models/hero.glb".into());
        let hips = clip.track_mut("hips");
        hips.translation = Vec3Channel::Sampled(vec![(0.0, Vec3::ZERO), (1.0, Vec3::Z)]);
        hips.rotation = RotChannel::Sampled(vec![
            (0.0, Quat::IDENTITY),
            (1.0, Quat::from_rotation_y(1.0)),
        ]);
        let arm = clip.track_mut("arm");
        let mut key = ScalarKey::new(0.5, 1.0);
        key.interp = Interp::Linear;
        key.tangent = TangentMode::Broken;
        key.tan_out = 2.0;
        arm.rotation = RotChannel::Euler([
            ScalarCurve {
                keys: vec![ScalarKey::new(0.0, 0.0), key],
            },
            ScalarCurve::default(),
            ScalarCurve::default(),
        ]);
        clip.events = vec![AnimEventDef {
            time: 0.25,
            name: "step".into(),
            value: EventValue::Int(1),
        }];
        clip.root_motion = RootMotionDef {
            bone: "hips".into(),
            mode: RootMotionMode::Planar,
        };
        clip.morph_mut("face", "smile").weight = ScalarCurve {
            keys: vec![ScalarKey::new(0.0, 0.0), ScalarKey::new(1.0, 1.0)],
        };
        clip
    }

    #[test]
    fn a_clip_from_before_morphs_still_reads() {
        let old = "(model: None, duration: 2.0, tracks: [], events: [])";
        let clip: AnimClipDef = ron::from_str(old).unwrap();
        assert!(clip.morphs.is_empty());
        let mut clip = sample();
        assert_eq!(clip.morph("face", "smile").unwrap().weight.keys.len(), 2);
        assert!(clip.morph("", "smile").is_none());
        clip.morph_mut("face", "smile");
        assert_eq!(clip.morphs.len(), 1);
    }

    #[test]
    fn clips_survive_both_round_trips() {
        let clip = sample();
        let text = clip.to_ron().unwrap();
        assert_eq!(AnimClipDef::from_ron(&text).unwrap(), clip);
        assert_eq!(
            AnimClipDef::from_bytes(&clip.to_bytes().unwrap()).unwrap(),
            clip
        );
    }

    #[test]
    fn a_key_takes_one_line() {
        let text = sample().to_ron().unwrap();
        let line = text.lines().find(|line| line.contains("0.5")).unwrap();
        assert!(line.contains("Linear"), "{text}");
    }

    #[test]
    fn a_short_clip_loads_with_defaults() {
        let text = r#"(version: 4, data: (
            duration: 2.0,
            tracks: [(bone: "hips", rotation: Euler(((keys: [(t: 0.0, v: 1.0)]), (keys: []), (keys: []))))],
        ))"#;
        let clip = AnimClipDef::from_ron(text).unwrap();
        assert!(clip.looping);
        assert_eq!(clip.frame_rate, 30.0);
        assert_eq!(clip.tracks[0].translation, Vec3Channel::Rest);
        let RotChannel::Euler(curves) = &clip.tracks[0].rotation else {
            panic!("not euler");
        };
        assert_eq!(curves[0].keys[0].interp, Interp::Cubic);
        assert_eq!(clip.root_motion.mode, RootMotionMode::Off);
    }

    #[test]
    fn a_track_is_added_once() {
        let mut clip = AnimClipDef::new(1.0);
        clip.track_mut("a").scale = Vec3Channel::Sampled(vec![(0.0, Vec3::ONE)]);
        clip.track_mut("a");
        assert_eq!(clip.tracks.len(), 1);
        assert!(!clip.tracks[0].is_rest());
        assert!(clip.track("b").is_none());
    }

    #[test]
    fn a_clip_refers_to_its_model() {
        assert_eq!(
            sample().refs(),
            vec![AssetRef::new("assets/models/hero.glb")]
        );
    }

    #[test]
    fn clip_files_are_documents() {
        let path = AssetRef::new("assets/anims/run.anim.ron");
        assert!(path.is_document());
        assert_eq!(path.to_binary().as_str(), "assets/anims/run.anim.bin");
    }
}
