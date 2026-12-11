//! Reflection probes: what a place mirrors and is lit by from all around.

use bevy_math::{DVec3, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind};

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

/// A box filled with a grid of points that each take in the light coming
/// from all around them, also off walls and floors the sun shines on. Matte
/// surfaces inside are lit by the points near them instead of by the sky, so
/// rooms are darker than the open and colored by what is in them. The runtime
/// takes the light in itself once the map is there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct LightVolumeDef {
    /// Metres along the axes of the entity, the entity is not scaled.
    #[reflect(@crate::inspect::Min(0.1), @crate::inspect::Speed(0.1))]
    pub size: Vec3,
    /// Metres between two points of the grid. Smaller follows the light
    /// closer and takes longer to take in.
    #[reflect(@crate::inspect::Min(0.25), @crate::inspect::Speed(0.05))]
    pub spacing: f32,
    /// How much of the box, from its walls inwards, fades over to what is
    /// around it. 0 is a hard edge, 1 fades from the middle on.
    #[reflect(@crate::inspect::Slider(0.0, 1.0))]
    pub falloff: f32,
    /// What the light is multiplied by, 1 is as bright as it was seen.
    #[reflect(@crate::inspect::Slider(0.0, 4.0))]
    pub intensity: f32,
    /// How often the light bounces off what is in the box, 1 to 3. Each
    /// more takes the grid in once more.
    #[reflect(@crate::inspect::Choices(&[1, 2, 3]))]
    pub bounces: u32,
    /// Keeps taking the light in, a point or two a frame, once it is there:
    /// what moves and lamps that change light the room a little later, and
    /// the time of day does not take it in anew all at once.
    pub live: bool,
    /// The light taken in last, written by the editor. It is used while
    /// the volume, its place and the time of day are what it was taken in
    /// for, instead of taking it in anew when the map loads.
    #[reflect(ignore)]
    pub baked: Option<AssetRef>,
}

impl Default for LightVolumeDef {
    fn default() -> Self {
        Self {
            size: Vec3::new(20.0, 8.0, 20.0),
            spacing: 2.0,
            falloff: 0.2,
            intensity: 1.0,
            bounces: 2,
            live: false,
            baked: None,
        }
    }
}

impl LightVolumeDef {
    /// Points along a side, at least two.
    pub const MIN_CELLS: u32 = 2;
    /// Points along a side, at most.
    pub const MAX_CELLS: u32 = 32;
    /// Points of the whole grid, at most; the spacing grows to stay below.
    pub const MAX_TOTAL: u32 = 4096;

    /// Points of the grid along each axis.
    pub fn cells(&self) -> [u32; 3] {
        let size = self.size.max(Vec3::splat(0.1));
        let mut spacing = if self.spacing.is_finite() {
            self.spacing.max(0.25)
        } else {
            2.0
        };
        loop {
            let along = |length: f32| {
                ((length / spacing).ceil() as u32 + 1).clamp(Self::MIN_CELLS, Self::MAX_CELLS)
            };
            let cells = [along(size.x), along(size.y), along(size.z)];
            if cells.iter().product::<u32>() <= Self::MAX_TOTAL {
                return cells;
            }
            spacing *= 1.1;
        }
    }

    /// The bounces taken, 1 to 3.
    pub fn passes(&self) -> u32 {
        self.bounces.clamp(1, 3)
    }
}

/// A box filled with fog, for a misty valley, a smoky room or a cloud
/// near the ground. The directional lights with shadows and the lights that
/// ask for it shine through it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FogVolumeDef {
    /// Metres along the axes of the entity, the entity is not scaled.
    pub size: Vec3,
    pub color: crate::Rgba,
    /// How much of the light a metre of fog holds back.
    pub density: f32,
    /// How fast the fog thins out going up from the bottom of the box, per
    /// metre, as with the fog of the map. 0 is as thick everywhere.
    pub falloff: f32,
    /// How much of the box, from its sides inwards, fades out, 0 is a hard
    /// edge, 1 fades from the middle on.
    pub edge: f32,
    /// How bright lights make the fog, on top of what it lets through.
    pub glow: f32,
}

impl Default for FogVolumeDef {
    fn default() -> Self {
        Self {
            size: Vec3::new(20.0, 6.0, 20.0),
            color: crate::Rgba::WHITE,
            density: 0.15,
            falloff: 0.3,
            edge: 0.3,
            glow: 1.0,
        }
    }
}

impl FogVolumeDef {
    /// The densest a volume may be.
    pub const MAX_DENSITY: f32 = 10.0;

    /// The definition with every value where it may be.
    pub fn clamped(&self) -> Self {
        let finite = |value: f32, or: f32| if value.is_finite() { value } else { or };
        let default = Self::default();
        Self {
            size: Vec3::new(
                finite(self.size.x, default.size.x).clamp(0.1, 10_000.0),
                finite(self.size.y, default.size.y).clamp(0.1, 10_000.0),
                finite(self.size.z, default.size.z).clamp(0.1, 10_000.0),
            ),
            color: self.color,
            density: finite(self.density, default.density).clamp(0.0, Self::MAX_DENSITY),
            falloff: finite(self.falloff, 0.0).clamp(0.0, 10.0),
            edge: finite(self.edge, default.edge).clamp(0.0, 1.0),
            glow: finite(self.glow, 1.0).clamp(0.0, 100.0),
        }
    }
}

/// The light a volume took in, kept in a file next to its map.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LightBakeDef {
    /// The size of the volume it was taken in for.
    pub size: Vec3,
    /// Points along each axis.
    pub cells: [u32; 3],
    /// Where the volume stood in the world, and how it was turned.
    pub place: DVec3,
    pub rotation: Quat,
    /// The bounces it was taken in with.
    pub bounces: u32,
    /// The day and the twilight of the sky then.
    pub day: f32,
    pub twilight: f32,
    /// What the light is multiplied by to be as bright as what was seen.
    pub scale: f32,
    /// Per point whether it lies inside something.
    pub blocked: Vec<bool>,
    /// Per point the light from +x, -x, +y, -y, +z and -z.
    pub cubes: Vec<[Vec3; 6]>,
    /// Per point the metres to the next wall along the axes of the volume,
    /// +x, -x, +y, -y, +z and -z; what lies further is not lit by it.
    /// Empty in files from before, which do not fit any more.
    #[serde(default)]
    pub reach: Vec<[f32; 6]>,
}

impl Document for LightBakeDef {
    const KIND: DocumentKind = DocumentKind::LightBake;
}

impl LightBakeDef {
    /// What is wrong with it, nothing when it can light.
    pub fn problem(&self) -> Option<String> {
        let count = self.cells.iter().map(|n| *n as usize).product::<usize>();
        let reach = self.reach.is_empty() || self.reach.len() == count;
        if count == 0 || self.cubes.len() != count || self.blocked.len() != count || !reach {
            return Some("the points do not match the grid".into());
        }
        let finite = (self.cubes.iter().flatten()).all(|light| light.is_finite())
            && (self.reach.iter().flatten()).all(|reach| reach.is_finite());
        if !finite || !self.scale.is_finite() {
            return Some("the light is not a number".into());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_has_a_grid_within_bounds() {
        let cells = |size: Vec3, spacing: f32| {
            LightVolumeDef {
                size,
                spacing,
                ..Default::default()
            }
            .cells()
        };
        assert_eq!(cells(Vec3::new(20.0, 8.0, 20.0), 2.0), [11, 5, 11]);
        // a flat box keeps two points across
        assert_eq!(cells(Vec3::new(4.0, 0.0, 4.0), 2.0)[1], 2);
        // too fine along one side stops at the most
        assert_eq!(cells(Vec3::new(1000.0, 1.0, 1.0), 2.0)[0], 32);
        // too fine as a whole grows the spacing
        let big = cells(Vec3::splat(100.0), 0.25);
        assert!(big.iter().product::<u32>() <= LightVolumeDef::MAX_TOTAL);
        assert!(big.iter().all(|&n| n >= 2));
        assert_eq!(cells(Vec3::ONE, f32::NAN), [2, 2, 2]);
    }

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
