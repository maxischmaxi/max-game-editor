//! Reads BVH motion capture files: a skeleton and one motion for it.

use std::path::Path;

use bevy::math::{Quat, Vec3};
use mge_format::{AnimClipDef, BoneTrackDef};

use crate::{
    fbx::{positions, rotations},
    glb_write::{Imported, Node},
    project::Result,
};

/// Meters, centimeters, inches and the unit of the CMU motion capture files.
pub const UNITS: [f32; 4] = [1.0, 0.01, 0.0254, 0.0254 / 0.45];
pub const UNIT_NAMES: [&str; 4] = ["meters", "centimeters", "inches", "cmu units"];
/// Height a skeleton is expected to have, the file does not name its unit.
const EXPECTED_HEIGHT: f32 = 1.5;

/// Meters per unit of a skeleton of that height, the one that makes it the size of a person.
/// A skeleton that is no person may be guessed wrong.
fn unit_of(height: f32) -> f32 {
    if !height.is_finite() || height <= 0.0 {
        return 1.0;
    }
    let off = |unit: f32| (height * unit / EXPECTED_HEIGHT).ln().abs();
    UNITS
        .into_iter()
        .min_by(|a, b| off(*a).total_cmp(&off(*b)))
        .unwrap_or(1.0)
}

#[derive(Clone, Copy)]
enum Channel {
    Position(usize),
    Rotation(Vec3),
}

struct Joint {
    node: usize,
    channels: Vec<Channel>,
}

/// How a motion comes in, what the file leaves open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Options {
    /// Meters per unit of the file, guessed from the skeleton when none.
    pub unit: Option<f32>,
    /// Moves the take so its root starts above the origin.
    pub at_origin: bool,
    /// Frames per second to keep, all of the file when none or more than it has.
    pub frame_rate: Option<f32>,
}

/// What a file says before its motion is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Meters per unit as guessed from the height of the skeleton.
    pub unit: f32,
    pub frame_rate: f32,
}

/// Reads the skeleton only, for the import dialog.
pub fn look(path: &Path) -> Result<Look> {
    let text = std::fs::read_to_string(path)?;
    let head = head(&mut text.split_whitespace())?;
    Ok(Look {
        unit: head.unit,
        frame_rate: (1.0 / head.step).round(),
    })
}

pub fn read(path: &Path, options: Options) -> Result<Imported> {
    let text = std::fs::read_to_string(path)?;
    let name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    parse(&text, &name, options)
}

type Words<'a> = std::str::SplitWhitespace<'a>;

fn number(words: &mut Words) -> Result<f32> {
    let word = words.next().ok_or("the file ends too early")?;
    Ok(word
        .parse::<f32>()
        .map_err(|_| format!("{word} is not a number"))?)
}

/// The skeleton of a file, in its own unit.
struct Head {
    model: Imported,
    joints: Vec<Joint>,
    frames: usize,
    /// Seconds between two frames.
    step: f32,
    unit: f32,
}

/// Keys every `step` seconds, taken from keys that lie closer together.
fn thinned<T: Copy>(keys: &[(f32, T)], step: f32, mix: impl Fn(T, T, f32) -> T) -> Vec<(f32, T)> {
    let Some(last) = keys.last() else {
        return Vec::new();
    };
    let count = (last.0 / step + 1e-3).floor() as usize + 1;
    let mut at = 0;
    (0..count)
        .map(|frame| {
            let time = frame as f32 * step;
            while at + 2 < keys.len() && keys[at + 1].0 <= time {
                at += 1;
            }
            let (from, to) = (keys[at], keys[(at + 1).min(keys.len() - 1)]);
            let span = to.0 - from.0;
            let part = if span > 0.0 {
                ((time - from.0) / span).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (time, mix(from.1, to.1, part))
        })
        .collect()
}

fn head(words: &mut Words) -> Result<Head> {
    let mut model = Imported::default();
    let mut joints: Vec<Joint> = Vec::new();
    // joints the next one is a child of, none for an end site
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut pending: Option<String> = None;
    // node an end site hangs on and how far above it the end is
    let mut ends: Vec<(usize, f32)> = Vec::new();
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
                let offset = Vec3::new(number(words)?, number(words)?, number(words)?);
                match open.last() {
                    Some(Some(joint)) => model.nodes[joints[*joint].node].translation = offset,
                    Some(None) => {
                        if let Some(joint) = open.iter().rev().find_map(|joint| *joint) {
                            ends.push((joints[joint].node, offset.y));
                        }
                    }
                    None => {}
                }
            }
            "CHANNELS" => {
                let count = number(words)? as usize;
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
            Some("Frames:") => frames = number(words)? as usize,
            Some("Frame") => {
                // "Frame Time:"
                words.next();
                break number(words)?;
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
    for (node, above) in ends {
        low = low.min(heights[node] + above);
        high = high.max(heights[node] + above);
    }
    Ok(Head {
        model,
        joints,
        frames,
        step,
        unit: unit_of(high - low),
    })
}

fn parse(text: &str, name: &str, options: Options) -> Result<Imported> {
    let mut words = text.split_whitespace();
    let Head {
        mut model,
        joints,
        frames,
        step,
        unit,
    } = head(&mut words)?;
    let unit = options.unit.filter(|unit| *unit > 0.0).unwrap_or(unit);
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

    if options.at_origin {
        for (index, joint) in joints.iter().enumerate() {
            let start = moved[index].first().map(|(_, start)| *start);
            if let (None, Some(start)) = (model.nodes[joint.node].parent, start) {
                for (_, place) in &mut moved[index] {
                    place.x -= start.x;
                    place.z -= start.z;
                }
            }
        }
    }
    let mut rate = (1.0 / step).round();
    if let Some(wanted) = options
        .frame_rate
        .filter(|wanted| *wanted >= 1.0 && *wanted < rate)
    {
        rate = wanted;
        for keys in &mut moved {
            *keys = thinned(keys, 1.0 / rate, |a: Vec3, b, part| a.lerp(b, part));
        }
        for keys in &mut turned {
            *keys = thinned(keys, 1.0 / rate, |a: Quat, b, part| a.slerp(b, part));
        }
    }

    let mut clip = AnimClipDef::new(frames.saturating_sub(1) as f32 * step);
    clip.frame_rate = rate;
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
        let model = parse(WAVE, "wave", Options::default()).unwrap();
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
    fn the_unit_is_the_one_that_makes_a_person() {
        assert_eq!(unit_of(1.7), 1.0);
        assert_eq!(unit_of(170.0), 0.01);
        assert_eq!(unit_of(67.0), 0.0254);
        assert_eq!(unit_of(24.6), 0.0254 / 0.45);
        assert_eq!(unit_of(0.0), 1.0);
        assert_eq!(unit_of(f32::NAN), 1.0);
    }

    #[test]
    fn a_skeleton_in_the_unit_of_the_cmu_files_comes_out_in_meters() {
        let text = WAVE
            .replace("90.0", "16.0")
            .replace("50.0", "8.0")
            .replace("20.0", "3.0")
            .replace("30.0", "5.0")
            .replace("10.0", "2.0");
        let model = parse(&text, "wave", Options::default()).unwrap();
        let unit = 0.0254 / 0.45;
        assert!(
            model.nodes[0]
                .translation
                .abs_diff_eq(Vec3::new(0.0, 16.0 * unit, 0.0), 1e-5)
        );
    }

    #[test]
    fn the_ends_count_to_the_height() {
        // 0.9 high by its joints, the end above the head makes it 1.7
        let text = "HIERARCHY ROOT Hips { OFFSET 0 0 0 CHANNELS 3 Zrotation Xrotation Yrotation
            JOINT Head { OFFSET 0 0.9 0 CHANNELS 3 Zrotation Xrotation Yrotation
            End Site { OFFSET 0 0.8 0 } } }
            MOTION Frames: 1 Frame Time: 0.1 0 0 0 0 0 0";
        let model = parse(text, "x", Options::default()).unwrap();
        assert_eq!(model.nodes[1].translation.y, 0.9);
        // without the end 0.9 units would be read as 0.9 of the unit nearest to a person
        let short = text.replace("0.8", "0.0").replace("0.9", "40.0");
        let model = parse(&short, "x", Options::default()).unwrap();
        assert!((model.nodes[1].translation.y - 40.0 * 0.0254).abs() < 1e-5);
    }

    #[test]
    fn a_joint_with_a_position_only_gets_a_track_when_it_moves() {
        let text = "HIERARCHY ROOT Hips { OFFSET 0 1 0
            CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
            JOINT Still { OFFSET 0 0.5 0
            CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation }
            JOINT Slides { OFFSET 0.2 0.5 0
            CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation } }
            MOTION Frames: 2 Frame Time: 0.1
            0 1 0 0 0 0  0 0.5 0 0 0 0  0.2 0.5 0 0 0 0
            0 1 0 0 0 0  0 0.5 0 0 0 0  0.4 0.5 0 0 0 0";
        let model = parse(text, "x", Options::default()).unwrap();
        let (_, clip) = &model.clips[0];
        assert!(clip.track("Hips").is_none());
        assert!(clip.track("Still").is_none());
        let slides = clip.track("Slides").unwrap();
        assert!(matches!(slides.translation, Vec3Channel::Sampled(_)));
    }

    /// Prints what a file on disk turns into.
    ///
    /// `MGE_BVH=/path/to.bvh cargo test -p mge_editor bvh::tests::look -- --ignored --nocapture`
    #[test]
    fn a_take_can_come_in_another_way_than_the_file_has_it() {
        // a root that starts away from the origin, ten frames a second
        let mut text = String::from(
            "HIERARCHY ROOT Hips { OFFSET 0 100 0 CHANNELS 6 Xposition Yposition Zposition \
             Zrotation Xrotation Yrotation End Site { OFFSET 0 150 0 } } \
             MOTION Frames: 11 Frame Time: 0.1 ",
        );
        for frame in 0..11 {
            text += &format!("{} 100 -300 0 0 {} ", 500 + frame * 10, frame * 9);
        }
        let plain = parse(&text, "x", Options::default()).unwrap();
        let Vec3Channel::Sampled(keys) = &plain.clips[0].1.track("Hips").unwrap().translation
        else {
            panic!("no translation");
        };
        assert_eq!(keys.len(), 11);
        assert!((keys[0].1 - Vec3::new(5.0, 1.0, -3.0)).length() < 1e-5);

        let options = Options {
            unit: Some(1.0),
            at_origin: true,
            frame_rate: Some(5.0),
        };
        let model = parse(&text, "x", options).unwrap();
        let clip = &model.clips[0].1;
        assert_eq!(clip.frame_rate, 5.0);
        assert!((clip.duration - 1.0).abs() < 1e-5);
        let track = clip.track("Hips").unwrap();
        let Vec3Channel::Sampled(keys) = &track.translation else {
            panic!("no translation");
        };
        assert_eq!(keys.len(), 6);
        // the unit of the file is taken as it is, the height stays
        assert!((keys[0].1 - Vec3::new(0.0, 100.0, 0.0)).length() < 1e-4);
        assert!((keys[5].1 - Vec3::new(100.0, 100.0, 0.0)).length() < 1e-3);
        let RotChannel::Sampled(turns) = &track.rotation else {
            panic!("no rotation");
        };
        assert_eq!(turns.len(), 6);
        let half = Quat::from_rotation_y(36f32.to_radians());
        assert!(turns[2].1.angle_between(half) < 1e-3);

        // more frames than the file has are not made up
        let options = Options {
            frame_rate: Some(60.0),
            ..Options::default()
        };
        assert_eq!(
            parse(&text, "x", options).unwrap().clips[0].1.frame_rate,
            10.0
        );
        let seen = head(&mut text.split_whitespace()).unwrap();
        assert_eq!((seen.unit, seen.step), (0.01, 0.1));
    }

    #[test]
    #[ignore]
    fn look_at_a_file() {
        let file = std::env::var("MGE_BVH").expect("MGE_BVH names the file");
        let model = read(Path::new(&file), Options::default()).unwrap();
        let mut heights = vec![0.0f32; model.nodes.len()];
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for (index, node) in model.nodes.iter().enumerate() {
            heights[index] = node.parent.map_or(0.0, |parent| heights[parent]) + node.translation.y;
            low = low.min(heights[index]);
            high = high.max(heights[index]);
        }
        println!(
            "{} joints, {:.3} m between the lowest and the highest",
            model.nodes.len(),
            high - low
        );
        for (name, clip) in &model.clips {
            let keys: usize = clip
                .tracks
                .iter()
                .map(|track| mge_anim::key_times(track).len())
                .sum();
            println!(
                "  clip {name:?}: {:.3}s at {} fps, {} tracks, {keys} keys",
                clip.duration,
                clip.frame_rate,
                clip.tracks.len()
            );
            for track in &clip.tracks {
                if let Vec3Channel::Sampled(keys) = &track.translation {
                    let low = keys.iter().fold(Vec3::MAX, |low, key| low.min(key.1));
                    let high = keys.iter().fold(Vec3::MIN, |high, key| high.max(key.1));
                    println!("    {} moves within {low:.3}..{high:.3}", track.bone);
                }
            }
            let bad = clip.tracks.iter().any(|track| match &track.rotation {
                RotChannel::Sampled(keys) => keys.iter().any(|key| !key.1.is_finite()),
                _ => false,
            });
            println!("    rotations that are no number: {bad}");
        }
        let bytes = crate::glb_write::write(&model);
        let (document, _, _) = gltf::import_slice(&bytes).unwrap();
        println!(
            "  glb of {} bytes reads back with {} nodes",
            bytes.len(),
            document.nodes().len()
        );
    }

    #[test]
    fn a_file_without_a_motion_is_an_error() {
        assert!(
            parse(
                "HIERARCHY ROOT Hips { OFFSET 0 0 0 }",
                "x",
                Options::default()
            )
            .is_err()
        );
        assert!(parse("", "x", Options::default()).is_err());
    }
}
