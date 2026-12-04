//! Guesses which bone of a skeleton is which body part, from the names rigs commonly use.

use mge_format::HumanBone;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// Side and plain name of a bone: "mixamorig:LeftUpLeg" and "thigh_l" give left "upleg", "thigh".
fn plain(name: &str) -> (Option<Side>, String) {
    let name = name.rsplit([':', '|']).next().unwrap_or(name);
    let mut words: Vec<String> = vec![String::new()];
    let mut lower = false;
    for letter in name.chars() {
        let breaks = !letter.is_alphanumeric() || (letter.is_uppercase() && lower);
        if breaks && words.last().is_some_and(|word| !word.is_empty()) {
            words.push(String::new());
        }
        lower = letter.is_lowercase();
        if letter.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(letter.to_lowercase());
        }
    }
    words.retain(|word| !word.is_empty());
    // what some tools put in front of every bone
    if words.len() > 1 && ["def", "bip01", "bip001", "bip"].contains(&words[0].as_str()) {
        words.remove(0);
    }
    let mut side = None;
    words.retain(|word| {
        let found = match word.as_str() {
            "left" | "l" => Some(Side::Left),
            "right" | "r" => Some(Side::Right),
            _ => None,
        };
        if found.is_some() && side.is_none() {
            side = found;
            return false;
        }
        true
    });
    (side, words.concat())
}

const FINGERS: [(&str, &str); 6] = [
    ("thumb", "thumb"),
    ("index", "index"),
    ("middle", "middle"),
    ("ring", "ring"),
    ("pinky", "pinky"),
    ("little", "pinky"),
];

/// What a bone that is no body part goes by in any skeleton: its side and its plain name,
/// with the joints of fingers named one way. "mixamorig:LeftHandIndex1" and "index_01_l"
/// are both "l index 1".
pub(crate) fn extra_name(name: &str) -> String {
    let (side, plain) = plain(name);
    let side = match side {
        Some(Side::Left) => "l",
        Some(Side::Right) => "r",
        None => "",
    };
    let base = plain.trim_end_matches(|letter: char| letter.is_ascii_digit());
    let finger = FINGERS.iter().find(|(known, _)| base.ends_with(known));
    match (finger, plain[base.len()..].parse::<u32>()) {
        (Some((_, finger)), Ok(joint)) => format!("{side} {finger} {joint}"),
        _ => format!("{side} {plain}"),
    }
}

const HIPS: [&str; 3] = ["hips", "hip", "pelvis"];
/// Names of the parts a body has twice, the left one of each.
const SIDED: [(HumanBone, &[&str]); 8] = [
    (HumanBone::LeftShoulder, &["shoulder", "clavicle", "collar"]),
    (HumanBone::LeftUpperArm, &["arm", "upperarm", "uparm"]),
    (HumanBone::LeftLowerArm, &["forearm", "lowerarm"]),
    (HumanBone::LeftHand, &["hand", "wrist"]),
    (HumanBone::LeftUpperLeg, &["upleg", "upperleg", "thigh"]),
    (
        HumanBone::LeftLowerLeg,
        &["leg", "lowerleg", "calf", "shin"],
    ),
    (HumanBone::LeftFoot, &["foot", "ankle"]),
    (HumanBone::LeftToes, &["toebase", "toe", "toes", "ball"]),
];

/// The right part to a left one.
fn mirrored(part: HumanBone) -> HumanBone {
    match part {
        HumanBone::LeftShoulder => HumanBone::RightShoulder,
        HumanBone::LeftUpperArm => HumanBone::RightUpperArm,
        HumanBone::LeftLowerArm => HumanBone::RightLowerArm,
        HumanBone::LeftHand => HumanBone::RightHand,
        HumanBone::LeftUpperLeg => HumanBone::RightUpperLeg,
        HumanBone::LeftLowerLeg => HumanBone::RightLowerLeg,
        HumanBone::LeftFoot => HumanBone::RightFoot,
        HumanBone::LeftToes => HumanBone::RightToes,
        other => other,
    }
}

/// Bone name per body part, for the parts a bone was found for. The first bone of a kind wins,
/// so `names` should come parents first.
pub fn guess_humanoid<S: AsRef<str>>(names: &[S]) -> Vec<(HumanBone, String)> {
    let mut found: Vec<(HumanBone, String)> = Vec::new();
    let mut spine: Vec<&str> = Vec::new();
    for name in names {
        let name = name.as_ref();
        let (side, plain) = plain(name);
        let base = plain.trim_end_matches(|letter: char| letter.is_ascii_digit());
        let part = match side {
            Some(side) => SIDED
                .iter()
                .find(|(_, known)| known.contains(&base))
                .map(|(part, _)| match side {
                    Side::Left => *part,
                    Side::Right => mirrored(*part),
                }),
            None if HIPS.contains(&base) => Some(HumanBone::Hips),
            None if base == "neck" => Some(HumanBone::Neck),
            None if base == "head" => Some(HumanBone::Head),
            None if plain == "chest" => Some(HumanBone::Chest),
            None if plain == "upperchest" => Some(HumanBone::UpperChest),
            None if base == "spine" => {
                spine.push(name);
                None
            }
            None => None,
        };
        if let Some(part) = part
            && found.iter().all(|(each, _)| *each != part)
        {
            found.push((part, name.to_owned()));
        }
    }
    // a row of spine bones is spine, chest and upper chest from the bottom up
    let row = [HumanBone::Spine, HumanBone::Chest, HumanBone::UpperChest];
    let mut spine = spine.into_iter();
    for part in row {
        if found.iter().any(|(each, _)| *each == part) {
            continue;
        }
        if let Some(name) = spine.next() {
            found.push((part, name.to_owned()));
        }
    }
    found.sort_by_key(|(part, _)| HumanBone::ALL.iter().position(|each| each == part));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(found: &[(HumanBone, String)], part: HumanBone) -> Option<&str> {
        found
            .iter()
            .find(|(each, _)| *each == part)
            .map(|(_, name)| name.as_str())
    }

    #[test]
    fn fingers_go_by_one_name() {
        assert_eq!(extra_name("mixamorig:LeftHandIndex1"), "l index 1");
        assert_eq!(extra_name("index_01_l"), "l index 1");
        assert_eq!(extra_name("f_pinky.02.R"), "r pinky 2");
        assert_eq!(extra_name("RightHandLittle2"), "r pinky 2");
        assert_eq!(extra_name("mixamorig1:LeftForeArmRoll"), "l forearmroll");
        assert_ne!(extra_name("LeftHandRing1"), extra_name("RightHandRing1"));
    }

    #[test]
    fn mixamo_bones_are_all_found() {
        let names: Vec<String> = [
            "Hips",
            "Spine",
            "Spine1",
            "Spine2",
            "Neck",
            "Head",
            "HeadTop_End",
            "LeftShoulder",
            "LeftArm",
            "LeftForeArm",
            "LeftHand",
            "LeftHandIndex1",
            "RightShoulder",
            "RightArm",
            "RightForeArm",
            "RightHand",
            "LeftUpLeg",
            "LeftLeg",
            "LeftFoot",
            "LeftToeBase",
            "LeftToe_End",
            "RightUpLeg",
            "RightLeg",
            "RightFoot",
            "RightToeBase",
        ]
        .iter()
        .map(|name| format!("mixamorig:{name}"))
        .collect();
        let found = guess_humanoid(&names);
        assert_eq!(found.len(), HumanBone::ALL.len());
        assert_eq!(part(&found, HumanBone::Chest), Some("mixamorig:Spine1"));
        assert_eq!(
            part(&found, HumanBone::UpperChest),
            Some("mixamorig:Spine2")
        );
        assert_eq!(
            part(&found, HumanBone::LeftLowerArm),
            Some("mixamorig:LeftForeArm")
        );
        assert_eq!(
            part(&found, HumanBone::RightUpperLeg),
            Some("mixamorig:RightUpLeg")
        );
        assert_eq!(
            part(&found, HumanBone::RightLowerLeg),
            Some("mixamorig:RightLeg")
        );
        assert_eq!(
            part(&found, HumanBone::LeftHand),
            Some("mixamorig:LeftHand")
        );
        assert_eq!(
            part(&found, HumanBone::LeftToes),
            Some("mixamorig:LeftToeBase")
        );
        assert_eq!(part(&found, HumanBone::Head), Some("mixamorig:Head"));
    }

    #[test]
    fn other_ways_to_name_bones_are_read_too() {
        let unreal = [
            "root",
            "pelvis",
            "spine_01",
            "spine_02",
            "spine_03",
            "clavicle_l",
            "upperarm_l",
            "lowerarm_l",
            "lowerarm_twist_01_l",
            "hand_l",
            "neck_01",
            "head",
            "thigh_r",
            "calf_r",
            "foot_r",
            "ball_r",
        ];
        let found = guess_humanoid(&unreal);
        assert_eq!(part(&found, HumanBone::Hips), Some("pelvis"));
        assert_eq!(part(&found, HumanBone::Chest), Some("spine_02"));
        assert_eq!(part(&found, HumanBone::LeftLowerArm), Some("lowerarm_l"));
        assert_eq!(part(&found, HumanBone::Neck), Some("neck_01"));
        assert_eq!(part(&found, HumanBone::RightToes), Some("ball_r"));
        assert_eq!(part(&found, HumanBone::LeftUpperLeg), None);

        let blender = [
            "DEF-spine",
            "chest",
            "DEF-upper_arm.L",
            "forearm.L",
            "shin.R",
            "Bip01 R Foot",
        ];
        let found = guess_humanoid(&blender);
        assert_eq!(part(&found, HumanBone::Spine), Some("DEF-spine"));
        assert_eq!(part(&found, HumanBone::Chest), Some("chest"));
        assert_eq!(
            part(&found, HumanBone::LeftUpperArm),
            Some("DEF-upper_arm.L")
        );
        assert_eq!(part(&found, HumanBone::LeftLowerArm), Some("forearm.L"));
        assert_eq!(part(&found, HumanBone::RightLowerLeg), Some("shin.R"));
        assert_eq!(part(&found, HumanBone::RightFoot), Some("Bip01 R Foot"));
    }
}
