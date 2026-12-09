//! Reflection probes: what a place mirrors and is lit by from all around.

use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

/// A box in which surfaces mirror what is seen from its middle, in place of
/// the sky. For rooms, and for what shines in the open next to something
/// large. The runtime takes the picture itself once the map is there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct ReflectionProbeDef {
    /// Metres along the axes of the entity, the entity is not scaled. Inside
    /// this box surfaces mirror what is seen from its middle.
    #[reflect(@crate::inspect::Min(0.1), @crate::inspect::Speed(0.1))]
    pub size: Vec3,
    /// How much of the box, from its walls inwards, fades over to what is
    /// around it. 0 is a hard edge, 1 fades from the middle on.
    #[reflect(@crate::inspect::Slider(0.0, 1.0))]
    pub falloff: f32,
    /// What the picture is multiplied by, 1 is as bright as it was seen from the middle.
    #[reflect(@crate::inspect::Slider(0.0, 4.0))]
    pub intensity: f32,
    /// Side of the picture in pixels. Higher mirrors sharper and takes longer
    /// to take; the picture is taken when the map loads and when the probe or
    /// the time of day changes.
    #[reflect(@crate::inspect::Choices(&[16, 32, 64, 128]))]
    pub resolution: u32,
}

impl Default for ReflectionProbeDef {
    fn default() -> Self {
        Self {
            size: Vec3::new(10.0, 5.0, 10.0),
            falloff: 0.2,
            intensity: 1.0,
            resolution: 32,
        }
    }
}

impl ReflectionProbeDef {
    /// The side the picture is kept at.
    pub fn side(&self) -> u32 {
        self.resolution.clamp(16, 128).next_power_of_two().min(128)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_side_is_a_power_of_two_in_range() {
        let side = |resolution| {
            ReflectionProbeDef {
                resolution,
                ..Default::default()
            }
            .side()
        };
        assert_eq!(side(0), 16);
        assert_eq!(side(32), 32);
        assert_eq!(side(40), 64);
        assert_eq!(side(100), 128);
        assert_eq!(side(4000), 128);
    }
}
