//! Reads BVH motion capture files: a skeleton and one motion for it.

use std::path::Path;

use bevy::math::{Quat, Vec3};
use mge_format::{AnimClipDef, BoneTrackDef};

use crate::{
    fbx::{positions, rotations},
    glb_write::{Imported, Node},
    project::Result,
};

/// Skeletons taller than this are taken to be in centimeters.
const TALLEST_IN_METERS: f32 = 10.0;

#[derive(Clone, Copy)]
enum Channel {
    Position(usize),
    Rotation(Vec3),
}

struct Joint {
    node: usize,
    channels: Vec<Channel>,
}

pub fn read(path: &Path) -> Result<Imported> {
    let text = std::fs::read_to_string(path)?;
    let name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse(&text, &name)
}

fn parse(text: &str, name: &str) -> Result<Imported> {
    let mut words = text.split_whitespace();
    let number = |words: &mut std::str::SplitWhitespace| -> Result<f32> {
        let word = words.next().ok_or("the file ends too early")?;
        Ok(word
            .parse::<f32>()
            .map_err(|_| format!("{word} is not a number"))?)
    };

    let mut model = Imported::default();
    let mut joints: Vec<Joint> = Vec::new();
    // joints the next one is a child of, none for an end site
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut pending: Option<String> = None;
    let mut found = false;
    while let Some(word) = words.next() {
        match word {
            "HIERARCHY" => {}
            "ROOT" | "JOINT" => {
                pending = Some(words.next().ok_or("a joint without a name")?.to_owned());
            }
            "End" => {
                // "End Site"
                words.next();
                pending = None;
            }
            "{" => {
                let Some(name) = pending.take() else {
                    open.push(None);
                    continue;
                };
                let parent = open.iter().rev().find_map(|joint| *joint);
                open.push(Some(joints.len()));
                joints.push(Joint {
                    node: model.nodes.len(),
                    channels: Vec::new(),
                });
                model.nodes.push(Node {
                    name,
                    parent: parent.map(|joint| joints[joint].node),
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                    mesh: None,
                    skin: None,
                });
            }
            "}" => {
                open.pop();
            }
            "OFFSET" => {
                let offset = Vec3::new(
                    number(&mut words)?,
                    number(&mut words)?,
                    number(&mut words)?,
                );
                if let Some(Some(joint)) = open.last() {
                    model.nodes[joints[*joint].node].translation = offset;
                }
            }
            "CHANNELS" => {
                let count = number(&mut words)? as usize;
                for _ in 0..count {
                    let channel = match words.next().ok_or("the file ends too early")? {
                        "Xposition" => Channel::Position(0),
                        "Yposition" => Channel::Position(1),
                        "Zposition" => Channel::Position(2),
                        "Xrotation" => Channel::Rotation(Vec3::X),
                        "Yrotation" => Channel::Rotation(Vec3::Y),
                        "Zrotation" => Channel::Rotation(Vec3::Z),
                        other => return Err(format!("unknown channel {other}").into()),
                    };
                    if let Some(Some(joint)) = open.last() {
                        joints[*joint].channels.push(channel);
                    }
                }
            }
            "MOTION" => {
                found = true;
                break;
            }
            other => return Err(format!("unexpected {other} in the skeleton").into()),
        }
    }
    if !found || joints.is_empty() {
        return Err("no skeleton with a motion in it".into());
    }

    let mut frames = 0;
    let step = loop {
        match words.next() {
            Some("Frames:") => frames = number(&mut words)? as usize,
            Some("Frame") => {
                // "Frame Time:"
                words.next();
                break number(&mut words)?;
            }
            _ => return Err("the motion has no frame time".into()),
        }
    };
    if step <= 0.0 {
        return Err("the motion has no frame time".into());
    }

    // height of the skeleton tells the unit
    let mut heights = vec![0.0f32; model.nodes.len()];
    let mut low = f32::MAX;
    let mut high = f32::MIN;
    for (index, node) in model.nodes.iter().enumerate() {
        let below = node.parent.map_or(0.0, |parent| heights[parent]);
        heights[index] = below + node.translation.y;
        low = low.min(heights[index]);
        high = high.max(heights[index]);
    }
    let unit = if high - low > TALLEST_IN_METERS {
        0.01
    } else {
        1.0
    };
    for node in &mut model.nodes {
        node.translation *= unit;
    }

    let mut moved: Vec<Vec<(f32, Vec3)>> = vec![Vec::new(); joints.len()];
    let mut turned: Vec<Vec<(f32, Quat)>> = vec![Vec::new(); joints.len()];
    for frame in 0..frames {
        let time = frame as f32 * step;
        for (index, joint) in joints.iter().enumerate() {
            let mut position = model.nodes[joint.node].translation;
            let mut rotation = Quat::IDENTITY;
            let mut places = false;
            for channel in &joint.channels {
                let value = number(&mut words)?;
                match channel {
                    Channel::Position(axis) => {
                        position[*axis] = value * unit;
                        places = true;
                    }
                    // applied in the order they are listed
                    Channel::Rotation(axis) => {
                        rotation *= Quat::from_axis_angle(*axis, value.to_radians());
                    }
                }
            }
            if places {
                moved[index].push((time, position));
            }
            turned[index].push((time, rotation.normalize()));
        }
    }

    let mut clip = AnimClipDef::new(frames.saturating_sub(1) as f32 * step);
    clip.frame_rate = (1.0 / step).round();
    for (index, joint) in joints.iter().enumerate() {
        let node = &model.nodes[joint.node];
        let track = BoneTrackDef {
            translation: positions(std::mem::take(&mut moved[index]), node.translation),
            rotation: rotations(std::mem::take(&mut turned[index]), node.rotation),
            ..BoneTrackDef::new(&node.name)
        };
        if !track.is_rest() {
            clip.tracks.push(track);
        }
    }
    if !clip.tracks.is_empty() {
        let name = if name.is_empty() { "clip" } else { name };
        model.clips.push((name.to_owned(), clip));
    }
    Ok(model)
}

#[cfg(test)]
mod tests {
    use mge_format::{RotChannel, Vec3Channel};

    use super::*;

    const WAVE: &str = "HIERARCHY
ROOT Hips
{
  OFFSET 0.0 90.0 0.0
  CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
  JOINT Arm
  {
    OFFSET 20.0 50.0 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
    End Site
    {
      OFFSET 30.0 0.0 0.0
    }
  }
  JOINT Leg
  {
    OFFSET 10.0 -90.0 0.0
    CHANNELS 3 Zrotation Xrotation Yrotation
  }
}
MOTION
Frames: 3
Frame Time: 0.5
0 90 0 0 0 0  0 0 0  0 0 0
0 90 100 0 0 0  90 0 0  0 0 0
0 90 200 0 0 0  0 0 90  0 0 0
";

    #[test]
    fn a_motion_becomes_a_clip_in_meters() {
        let model = parse(WAVE, "wave").unwrap();
        assert!(!model.has_geometry());
        let names: Vec<_> = model.nodes.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["Hips", "Arm", "Leg"]);
        assert_eq!(model.nodes[2].parent, Some(0));
        assert!(
            model.nodes[1]
                .translation
                .abs_diff_eq(Vec3::new(0.2, 0.5, 0.0), 1e-6)
        );

        let (name, clip) = &model.clips[0];
        assert_eq!(name, "wave");
        assert_eq!(clip.duration, 1.0);
        assert_eq!(clip.frame_rate, 2.0);
        // the leg never leaves its rest pose
        assert_eq!(clip.tracks.len(), 2);

        let hips = clip.track("Hips").unwrap();
        let Vec3Channel::Sampled(keys) = &hips.translation else {
            panic!("the hips move");
        };
        assert!(keys[2].1.abs_diff_eq(Vec3::new(0.0, 0.9, 2.0), 1e-6));
        assert_eq!(hips.rotation, RotChannel::Rest);

        let arm = clip.track("Arm").unwrap();
        assert_eq!(arm.translation, Vec3Channel::Rest);
        let RotChannel::Sampled(keys) = &arm.rotation else {
            panic!("the arm turns");
        };
        assert!((keys[1].1 * Vec3::X).abs_diff_eq(Vec3::Y, 1e-5));
        assert!((keys[2].1 * Vec3::X).abs_diff_eq(-Vec3::Z, 1e-5));
    }

    #[test]
    fn a_file_without_a_motion_is_an_error() {
        assert!(parse("HIERARCHY ROOT Hips { OFFSET 0 0 0 }", "x").is_err());
        assert!(parse("", "x").is_err());
    }
}
