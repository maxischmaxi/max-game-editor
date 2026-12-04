//! Turns what an animator plays into one pose, layer upon layer.

use bevy_math::{Quat, Vec3};
use mge_format::{AnimClipDef, AnimatorDef};

use crate::{
    BoneTransform, ClipBinding, ClipInfo, Machine, Sample, root_pose, root_track, sample_track,
};

/// Per layer the bones it may move, none for all of them.
///
/// Bones have to come with the one above them first.
pub fn layer_masks<S: AsRef<str>>(
    def: &AnimatorDef,
    names: &[S],
    parents: &[Option<usize>],
) -> Vec<Option<Vec<bool>>> {
    def.layers
        .iter()
        .map(|layer| {
            if layer.mask.is_empty() {
                return None;
            }
            let mut mask = vec![false; names.len()];
            for bone in 0..mask.len() {
                let named = layer.mask.iter().any(|name| name == names[bone].as_ref());
                mask[bone] =
                    named || parents[bone].is_some_and(|above| above < bone && mask[above]);
            }
            Some(mask)
        })
        .collect()
}

/// Puts what a clip adds to the rest pose on top of a pose.
fn added(base: BoneTransform, pose: BoneTransform, rest: BoneTransform, by: f32) -> BoneTransform {
    let turn = Quat::IDENTITY.slerp((rest.rotation.inverse() * pose.rotation).normalize(), by);
    let grown = Vec3::ONE.lerp(pose.scale / rest.scale, by);
    BoneTransform {
        translation: base.translation + (pose.translation - rest.translation) * by,
        rotation: (base.rotation * turn).normalize(),
        scale: base.scale * if grown.is_finite() { grown } else { Vec3::ONE },
    }
}

/// Buffers [`pose_layers`] works in, kept to save their allocation.
#[derive(Default)]
pub struct PoseScratch {
    samples: Vec<Sample>,
    /// Pose of the layer at hand.
    layer: Vec<BoneTransform>,
    /// How much of the layer each bone got from clips.
    cover: Vec<f32>,
}

/// The pose of everything a machine plays.
///
/// `clip` hands out a clip of the animator with its bones, none while it is not there.
/// The travel of a root motion bone is left out, it belongs to whatever carries the model.
#[allow(clippy::too_many_arguments)]
pub fn pose_layers<'a>(
    def: &AnimatorDef,
    machine: &Machine,
    infos: &[ClipInfo],
    clip: &dyn Fn(u32) -> Option<(&'a AnimClipDef, &'a ClipBinding)>,
    rest: &[BoneTransform],
    masks: &[Option<Vec<bool>>],
    scratch: &mut PoseScratch,
    pose: &mut Vec<BoneTransform>,
) {
    let bones = rest.len();
    pose.clear();
    pose.extend_from_slice(rest);

    for (index, layer) in def.layers.iter().enumerate() {
        let Some(state) = machine.layers.get(index) else {
            break;
        };
        let amount = match index {
            0 => 1.0,
            _ => state.weight.clamp(0.0, 1.0),
        };
        if amount <= 0.0 {
            continue;
        }
        scratch.samples.clear();
        machine.samples(def, infos, index, &mut scratch.samples);
        scratch.layer.clear();
        scratch.layer.extend_from_slice(rest);
        scratch.cover.clear();
        scratch.cover.resize(bones, 0.0);

        for sample in &scratch.samples {
            if sample.weight <= 0.0 {
                continue;
            }
            let Some((clip, binding)) = clip(sample.clip) else {
                continue;
            };
            let root = root_track(clip);
            for (track, (def, bone)) in clip.tracks.iter().zip(&binding.bones).enumerate() {
                let Some(bone) = bone.filter(|bone| *bone < bones) else {
                    continue;
                };
                let mut sampled = sample_track(def, sample.time, rest[bone]);
                if root == Some(track) {
                    let start = sample_track(def, 0.0, rest[bone]);
                    sampled = root_pose(clip.root_motion.mode, sampled, start);
                }
                let had = scratch.cover[bone];
                scratch.layer[bone] = match had > 0.0 {
                    true => {
                        scratch.layer[bone].blend(sampled, sample.weight / (had + sample.weight))
                    }
                    false => sampled,
                };
                scratch.cover[bone] = had + sample.weight;
            }
        }

        let mask = masks.get(index).and_then(Option::as_ref);
        for bone in 0..bones {
            if mask.is_some_and(|mask| !mask.get(bone).copied().unwrap_or(false)) {
                continue;
            }
            let cover = scratch.cover[bone].min(1.0);
            if index == 0 {
                // what no clip moves goes back to rest
                pose[bone] = rest[bone].blend(scratch.layer[bone], cover);
            } else if cover > 0.0 {
                let by = amount * cover;
                pose[bone] = match layer.additive {
                    true => added(pose[bone], scratch.layer[bone], rest[bone], by),
                    false => pose[bone].blend(scratch.layer[bone], by),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mge_format::{LayerDef, MotionDef, NamedRef, StateDef, Vec3Channel};

    use super::*;

    fn clip(bone: &str, to: Vec3) -> AnimClipDef {
        let mut clip = AnimClipDef::new(1.0);
        clip.track_mut(bone).translation = Vec3Channel::Sampled(vec![(0.0, to), (1.0, to)]);
        clip
    }

    fn named(name: &str) -> NamedRef {
        NamedRef {
            name: name.into(),
            path: "".into(),
        }
    }

    #[test]
    fn a_mask_takes_the_bones_below_the_ones_it_names() {
        let mut def = AnimatorDef::of_clips(vec![named("a")]);
        def.layers.push(LayerDef::new("top"));
        def.layers[1].mask = vec!["spine".into()];
        let masks = layer_masks(
            &def,
            &["hips", "spine", "head", "leg"],
            &[None, Some(0), Some(1), Some(0)],
        );
        assert_eq!(masks[0], None);
        assert_eq!(masks[1], Some(vec![false, true, true, false]));
    }

    #[test]
    fn a_layer_covers_the_one_below_by_its_weight() {
        let mut def = AnimatorDef::of_clips(vec![named("a"), named("b")]);
        def.layers[0].states.truncate(1);
        let mut top = LayerDef::new("top");
        top.states = vec![StateDef::new("b", MotionDef::Clip(1))];
        top.weight = 0.5;
        def.layers.push(top);

        let clips = [clip("hips", Vec3::X), clip("hips", Vec3::Y)];
        let names = ["hips", "head"];
        let bindings = [
            ClipBinding::new(&clips[0], &names),
            ClipBinding::new(&clips[1], &names),
        ];
        let infos = [ClipInfo {
            duration: 1.0,
            looping: true,
        }; 2];
        let machine = Machine::new(&def);
        let rest = [BoneTransform::IDENTITY; 2];
        let masks = layer_masks(&def, &names, &[None, Some(0)]);
        let mut pose = Vec::new();
        pose_layers(
            &def,
            &machine,
            &infos,
            &|index| Some((&clips[index as usize], &bindings[index as usize])),
            &rest,
            &masks,
            &mut PoseScratch::default(),
            &mut pose,
        );
        assert!((pose[0].translation - Vec3::new(0.5, 0.5, 0.0)).length() < 1e-5);
        assert_eq!(pose[1], BoneTransform::IDENTITY);
    }
}
