//! Curves drawn into a map, and what moves along them.

use bevy_math::Vec3;
use serde::{Deserialize, Serialize};

use crate::{EntityId, Rgba};

/// How a path gets from point to point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PathCurve {
    /// A round curve through every point.
    #[default]
    Smooth,
    Straight,
}

/// A curve through points, in the space of its entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathDef {
    /// Two at least, fewer make no path.
    pub points: Vec<Vec3>,
    /// Leads from the last point back to the first.
    pub closed: bool,
    pub curve: PathCurve,
    /// What the editor draws it in.
    pub color: Rgba,
}

impl Default for PathDef {
    fn default() -> Self {
        Self {
            points: vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)],
            closed: false,
            curve: PathCurve::Smooth,
            color: Rgba::rgb(1.0, 0.62, 0.1),
        }
    }
}

impl PathDef {
    /// The fewest points a path keeps.
    pub const FEWEST: usize = 2;

    /// Puts a point in before `index`, at the end when it is beyond.
    pub fn insert(&mut self, index: usize, point: Vec3) -> usize {
        let index = index.min(self.points.len());
        self.points.insert(index, point);
        index
    }

    /// Takes a point out. The last two stay.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.points.len() <= Self::FEWEST || index >= self.points.len() {
            return false;
        }
        self.points.remove(index);
        true
    }
}

/// What a follower does where the path ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PathEnd {
    #[default]
    Stop,
    /// Starts over at the other end.
    Loop,
    /// Turns around.
    PingPong,
    /// The follower is gone.
    Despawn,
}

/// How a follower turns to where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PathAlign {
    None,
    /// Stays upright.
    #[default]
    Yaw,
    /// Pitches up and down with the path.
    Full,
}

/// Moves the entity along a path.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PathFollowerDef {
    /// The entity with the path.
    pub path: Option<EntityId>,
    /// Metres a second, negative runs backwards.
    pub speed: f32,
    /// Where it starts, as a share of the length from 0 to 1.
    pub start: f32,
    pub end: PathEnd,
    pub align: PathAlign,
    /// Beside the path: x to the right, y up, z ahead.
    pub offset: Vec3,
    /// Moves as soon as it is there.
    pub autoplay: bool,
}

impl Default for PathFollowerDef {
    fn default() -> Self {
        Self {
            path: None,
            speed: 2.0,
            start: 0.0,
            end: PathEnd::Stop,
            align: PathAlign::Yaw,
            offset: Vec3::ZERO,
            autoplay: true,
        }
    }
}
