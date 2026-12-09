//! What an entity notices of the others around it.

use serde::{Deserialize, Serialize};

/// Lets the entity see entities with certain tags and hear noises.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerceptionDef {
    /// Entities with one of these tags are looked for.
    pub tags: Vec<String>,
    /// Metres it sees, 0 makes it blind.
    pub sight: f32,
    /// Degrees of the cone it sees in, around where it looks. 360 sees all around.
    pub angle: f32,
    /// Closer than this it notices what is behind it too, walls still hide.
    pub near: f32,
    /// How high its eyes are above its origin.
    pub eye: f32,
    /// Times how far a noise carries, 0 makes it deaf.
    pub hearing: f32,
    /// Seconds it still knows of what it no longer sees.
    pub memory: f32,
    /// Key of its behavior tree that gets who it sees, the nearest of them. Unset once it forgot.
    pub target_key: String,
    /// Key of its behavior tree that gets where it last saw or heard something.
    pub place_key: String,
}

impl Default for PerceptionDef {
    fn default() -> Self {
        Self {
            tags: vec!["player".to_owned()],
            sight: 25.0,
            angle: 110.0,
            near: 1.5,
            eye: 1.6,
            hearing: 1.0,
            memory: 4.0,
            target_key: String::new(),
            place_key: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_names_little_gets_the_rest() {
        let def: PerceptionDef = ron::from_str("(sight: 40.0, target_key: \"enemy\")").unwrap();
        assert_eq!(def.sight, 40.0);
        assert_eq!(def.target_key, "enemy");
        assert_eq!(def.angle, PerceptionDef::default().angle);
        assert_eq!(def.tags, ["player"]);
    }
}
