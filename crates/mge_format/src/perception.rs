//! What an entity notices of the others around it.

use serde::{Deserialize, Serialize};

/// Lets the entity see entities with certain tags and hear noises.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct PerceptionDef {
    /// Entities with one of these tags are looked for.
    #[reflect(@crate::inspect::Label("looks for"))]
    pub tags: Vec<String>,
    /// Metres it sees, 0 makes it blind.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.1))]
    pub sight: f32,
    /// Degrees of the cone it sees in, around where it looks. 360 sees all around.
    #[reflect(@crate::inspect::Slider(0.0, 360.0), @crate::inspect::Unit { scale: 1.0, suffix: "°" })]
    pub angle: f32,
    /// Closer than this it notices what is behind it too, walls still hide.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.05))]
    pub near: f32,
    /// How high its eyes are above its origin.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Label("eye height"))]
    pub eye: f32,
    /// Times how far a noise carries, 0 makes it deaf.
    #[reflect(@crate::inspect::Min(0.0))]
    pub hearing: f32,
    /// Seconds it still knows of what it no longer sees.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.05))]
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
