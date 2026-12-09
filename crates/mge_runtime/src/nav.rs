//! Finding ways over the navigation mesh the editor baked for a map.
//!
//! The mesh sits on the map root as [`NavMesh`] once it is loaded. Ask
//! [`Nav`] for a way, or give an entity a [`NavAgent`] and send it off:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! fn send(mut workers: Query<&mut NavAgent>) {
//!     for mut worker in &mut workers {
//!         worker.go_to(Vec3::new(4.0, 0.0, 2.0));
//!     }
//! }
//!
//! fn there(event: On<Arrived>) {
//!     info!("{} is there", event.entity);
//! }
//! ```
//!
//! An agent with a character controller walks by its `MoveIntent`, one
//! without is moved directly. The mesh is in world space, a map that
//! was spawned moved away does not take it along.
//!
//! A [`NavObstacle`] cuts its box out of the mesh while the game runs.
//! Nothing is baked anew for it: the polygons under the box are cut along
//! its edges and what lies inside is left out, so a door that shuts or a
//! crate that is pushed into a corridor closes the way.
//!
//! The search is an A* over the polygons with a funnel on top, written
//! here instead of taken from `polyanya`: it has to pick between floors
//! lying over each other and to weigh areas, and it is short.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use mge_format::NO_NEIGHBOUR;
pub use mge_format::{NavAgentDef, NavMeshDef, NavObstacleDef};

use crate::assets::{MgeLoadError, read_document};
use crate::controller::{CharacterTick, MoveIntent, yaw_towards};

/// How far off the mesh the ends of a way may lie.
pub const SNAP: f32 = 2.0;
/// Ways searched in one tick, the other agents wait for the next.
pub const SEARCHES: usize = 8;
/// Seconds after which a walking agent looks for its way anew.
pub const REPATH: f32 = 1.0;
/// How close a corner has to be to head for the next.
pub const CORNER: f32 = 0.3;
/// Inside this distance to the goal an agent slows down.
pub const SLOW: f32 = 1.0;
/// How much keeping apart counts against heading for the goal.
pub const PUSH: f32 = 0.5;
/// How much stepping out of the way of someone counts against heading for the goal.
pub const AVOID: f32 = 1.5;
/// Seconds between two times the obstacles are cut out of the mesh.
pub const CARVE: f32 = 0.2;
/// How far a corner of an obstacle has to move for the mesh to be cut anew.
const MOVED: f32 = 0.05;
/// Closer than this to a line is on it.
const EDGE: f32 = 1e-3;
/// No agent is taken to be faster than this, in metres a second.
const FASTEST: f32 = 20.0;

/// A loaded navigation mesh document.
#[derive(Asset, TypePath, Debug)]
pub struct MgeNavMesh {
    pub def: NavMeshDef,
}

#[derive(TypePath, Default)]
pub struct MgeNavMeshLoader;

impl AssetLoader for MgeNavMeshLoader {
    type Asset = MgeNavMesh;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _ctx: &mut LoadContext<'_>,
    ) -> Result<MgeNavMesh, MgeLoadError> {
        let def: NavMeshDef = read_document(reader).await?;
        if let Some(problem) = def.problem() {
            warn!("a navigation mesh is broken: {problem}");
            return Ok(MgeNavMesh {
                def: NavMeshDef::default(),
            });
        }
        Ok(MgeNavMesh { def })
    }

    fn extensions(&self) -> &[&str] {
        &["nav"]
    }
}

/// The mesh file of a map, on the map root.
#[derive(Component, Debug, Clone)]
pub(crate) struct NavSource(pub Handle<MgeNavMesh>);

/// A way over the mesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavPath {
    /// From the start to the goal, both snapped onto the mesh.
    pub points: Vec<Vec3>,
    pub length: f32,
}

/// Which side of the line from `a` to `b` a point is on, seen from
/// above. Negative inside a polygon for each of its edges.
fn side(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    (b.x - a.x) * (p.z - a.z) - (b.z - a.z) * (p.x - a.x)
}

fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

/// Polygons by the square of ground they touch.
#[derive(Debug, Default, Clone)]
struct Grid {
    min: Vec2,
    cell: f32,
    width: usize,
    height: usize,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn range(&self, min: Vec2, max: Vec2) -> (usize, usize, usize, usize) {
        let at = |v: f32, size: usize| {
            ((v / self.cell).floor().max(0.0) as usize).min(size.saturating_sub(1))
        };
        (
            at(min.x - self.min.x, self.width),
            at(max.x - self.min.x, self.width),
            at(min.y - self.min.y, self.height),
            at(max.y - self.min.y, self.height),
        )
    }
}

#[derive(Debug, Default, Clone)]
struct NavData {
    vertices: Vec<Vec3>,
    polygons: Vec<Vec<u32>>,
    neighbours: Vec<Vec<u32>>,
    costs: Vec<f32>,
    /// Polygons that reach each other share a number.
    islands: Vec<u32>,
    cheapest: f32,
    grid: Grid,
}

/// The navigation mesh of a map, on its root.
#[derive(Component, Debug, Clone)]
pub struct NavMesh(Arc<NavData>);

struct Open(f32, u32);

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    // the cheapest comes first out of the heap
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0)
    }
}

impl NavMesh {
    /// Takes `by` from every place of the mesh, the origin of the scene moved.
    pub(crate) fn shift(&mut self, by: Vec3) {
        if by == Vec3::ZERO {
            return;
        }
        let data = Arc::make_mut(&mut self.0);
        for vertex in &mut data.vertices {
            *vertex -= by;
        }
        data.grid.min -= flat(by);
    }

    pub fn new(def: NavMeshDef) -> Self {
        let NavMeshDef {
            vertices,
            mut polygons,
            areas,
            mut neighbours,
            costs,
        } = def;
        neighbours.resize(polygons.len(), Vec::new());
        for (polygon, behind) in polygons.iter_mut().zip(&mut neighbours) {
            let count = polygon.len();
            behind.resize(count, NO_NEIGHBOUR);
            let at = |i: usize| vertices[polygon[i % count] as usize];
            let area: f32 = (0..count)
                .map(|i| at(i).x * at(i + 1).z - at(i + 1).x * at(i).z)
                .sum();
            if area > 0.0 {
                polygon.reverse();
                let old = behind.clone();
                for (j, slot) in behind.iter_mut().enumerate() {
                    *slot = old[(2 * count - 2 - j) % count];
                }
            }
        }
        let cost = |polygon: usize| {
            let area = areas.get(polygon).copied().unwrap_or(0) as usize;
            costs.get(area).copied().unwrap_or(1.0).max(0.01)
        };
        let costs: Vec<f32> = (0..polygons.len()).map(cost).collect();
        Self(Arc::new(NavData::finish(
            vertices, polygons, neighbours, costs,
        )))
    }
}

impl NavData {
    /// Works out what the searches need of polygons wound the right way.
    fn finish(
        vertices: Vec<Vec3>,
        polygons: Vec<Vec<u32>>,
        neighbours: Vec<Vec<u32>>,
        costs: Vec<f32>,
    ) -> Self {
        let cheapest = costs.iter().copied().fold(f32::INFINITY, f32::min).min(1.0);

        let mut islands = vec![u32::MAX; polygons.len()];
        let mut next = 0;
        for start in 0..polygons.len() {
            if islands[start] != u32::MAX {
                continue;
            }
            let mut open = vec![start];
            islands[start] = next;
            while let Some(polygon) = open.pop() {
                for &behind in &neighbours[polygon] {
                    if let Some(island) = islands.get_mut(behind as usize)
                        && *island == u32::MAX
                    {
                        *island = next;
                        open.push(behind as usize);
                    }
                }
            }
            next += 1;
        }

        let mut grid = Grid {
            cell: 2.0,
            ..default()
        };
        if !vertices.is_empty() {
            let min = vertices.iter().map(|v| flat(*v)).fold(Vec2::MAX, Vec2::min);
            let max = vertices.iter().map(|v| flat(*v)).fold(Vec2::MIN, Vec2::max);
            let size = (max - min).max(Vec2::splat(0.01));
            grid.cell = (size.max_element() / 256.0).max(2.0);
            grid.min = min;
            grid.width = (size.x / grid.cell).ceil().max(1.0) as usize;
            grid.height = (size.y / grid.cell).ceil().max(1.0) as usize;
            grid.cells = vec![Vec::new(); grid.width * grid.height];
            for (index, polygon) in polygons.iter().enumerate() {
                let corners = || polygon.iter().map(|v| flat(vertices[*v as usize]));
                let low = corners().fold(Vec2::MAX, Vec2::min);
                let high = corners().fold(Vec2::MIN, Vec2::max);
                let (x0, x1, z0, z1) = grid.range(low, high);
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        grid.cells[z * grid.width + x].push(index as u32);
                    }
                }
            }
        }
        Self {
            vertices,
            polygons,
            neighbours,
            costs,
            islands,
            cheapest,
            grid,
        }
    }
}

fn side2(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

/// The ground an obstacle takes, seen from above.
#[derive(Debug, Clone, PartialEq)]
struct Cut {
    /// The corners of what it covers, it bulges nowhere inwards.
    outline: Vec<Vec2>,
    low: f32,
    high: f32,
}

impl Cut {
    fn of(obstacle: &NavObstacle, place: &GlobalTransform) -> Option<Self> {
        let (scale, ..) = place.to_scale_rotation_translation();
        // the margin is in metres however the entity is scaled
        let margin = Vec3::splat(obstacle.margin.max(0.0)) / scale.abs().max(Vec3::splat(1e-3));
        let half = obstacle.size.abs() * 0.5 + margin;
        let mut points = Vec::with_capacity(8);
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for corner in 0..8 {
            let sign = |bit: u32| if corner & bit == 0 { -1.0 } else { 1.0 };
            let point = place.transform_point(half * Vec3::new(sign(1), sign(2), sign(4)));
            low = low.min(point.y);
            high = high.max(point.y);
            points.push(flat(point));
        }
        // the hull of the corners, one chain there and one back
        points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        let mut outline: Vec<Vec2> = Vec::new();
        for pass in 0..2 {
            let start = outline.len();
            for step in 0..points.len() {
                let point = points[if pass == 0 {
                    step
                } else {
                    points.len() - 1 - step
                }];
                while outline.len() >= start + 2
                    && side2(
                        outline[outline.len() - 2],
                        outline[outline.len() - 1],
                        point,
                    ) <= 1e-9
                {
                    outline.pop();
                }
                outline.push(point);
            }
            outline.pop();
        }
        let area: f32 = (0..outline.len())
            .map(|i| outline[i].perp_dot(outline[(i + 1) % outline.len()]))
            .sum();
        (outline.len() >= 3 && area.abs() > 1e-4).then_some(Self { outline, low, high })
    }

    /// Whether it is where `other` is, near enough.
    fn same(&self, other: &Self) -> bool {
        self.outline.len() == other.outline.len()
            && (self.outline.iter().zip(&other.outline)).all(|(a, b)| a.distance(*b) <= MOVED)
            && (self.low - other.low).abs() <= MOVED
            && (self.high - other.high).abs() <= MOVED
    }

    /// A point on each edge and the way out of the outline across it.
    fn lines(&self) -> Vec<(Vec2, Vec2)> {
        let count = self.outline.len();
        let centre = self.outline.iter().sum::<Vec2>() / count as f32;
        (0..count)
            .map(|i| {
                let (a, b) = (self.outline[i], self.outline[(i + 1) % count]);
                let out = (b - a).perp().normalize_or_zero();
                (a, if out.dot(centre - a) > 0.0 { -out } else { out })
            })
            .collect()
    }

    /// Whether it lies on a polygon, more than by touching it.
    fn touches(&self, lines: &[(Vec2, Vec2)], corners: &[Vec3]) -> bool {
        let low = corners.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
        let high = corners
            .iter()
            .map(|c| c.y)
            .fold(f32::NEG_INFINITY, f32::max);
        if high < self.low || low > self.high {
            return false;
        }
        // two shapes without dents are apart when an edge of one has the other beyond it
        if (lines.iter()).any(|(at, out)| corners.iter().all(|c| out.dot(flat(*c) - *at) > -EDGE)) {
            return false;
        }
        !(0..corners.len()).any(|i| {
            let (a, b) = (flat(corners[i]), flat(corners[(i + 1) % corners.len()]));
            let length = a.distance(b).max(1e-9);
            (self.outline.iter()).all(|point| side2(a, b, *point) / length > -EDGE)
        })
    }
}

/// A corner of a polygon that is being cut, and whether the edge that
/// starts at it may have a polygon behind it.
type Corner = (u32, bool);

/// Cuts polygons along lines. Two polygons that share an edge get the
/// same new corner on it, so they still fit together afterwards.
#[derive(Default)]
struct Cutter {
    vertices: Vec<Vec3>,
    /// The corner a line made on an edge.
    made: HashMap<(u32, u32, u32), u32>,
    /// The corner an edge was split at, for the polygons that were not cut.
    splits: HashMap<(u32, u32), u32>,
}

impl Cutter {
    fn middle(&mut self, a: (u32, f32), b: (u32, f32), line: u32) -> u32 {
        let (low, high) = if a.0 < b.0 { (a, b) } else { (b, a) };
        let (vertices, splits) = (&mut self.vertices, &mut self.splits);
        *self.made.entry((low.0, high.0, line)).or_insert_with(|| {
            let along = low.1 / (low.1 - high.1);
            let point = vertices[low.0 as usize].lerp(vertices[high.0 as usize], along);
            vertices.push(point);
            let index = vertices.len() as u32 - 1;
            splits.insert((low.0, high.0), index);
            index
        })
    }

    /// Puts in the corners other polygons made on the edges of this one.
    fn refine(&self, corners: &mut Vec<Corner>) {
        let mut at = 0;
        while at < corners.len() {
            let (a, open) = corners[at];
            let b = corners[(at + 1) % corners.len()].0;
            match self.splits.get(&(a.min(b), a.max(b))) {
                Some(&middle) => corners.insert(at + 1, (middle, open)),
                None => at += 1,
            }
        }
    }

    /// What of a polygon lies beyond a line and what before it.
    fn split(
        &mut self,
        corners: &[Corner],
        line: u32,
        at: Vec2,
        out: Vec2,
    ) -> (Vec<Corner>, Vec<Corner>) {
        let far: Vec<f32> = (corners.iter())
            .map(|(vertex, _)| out.dot(flat(self.vertices[*vertex as usize]) - at))
            .collect();
        let where_is = |far: f32| match far {
            far if far > EDGE => 1,
            far if far < -EDGE => -1,
            _ => 0,
        };
        let (mut beyond, mut before) = (Vec::new(), Vec::new());
        for index in 0..corners.len() {
            let next = (index + 1) % corners.len();
            let (vertex, open) = corners[index];
            let (a, b) = (where_is(far[index]), where_is(far[next]));
            // an edge that leaves its side goes on along the cut, which is open
            if a >= 0 {
                beyond.push((vertex, open || (a == 0 && b < 0)));
            }
            if a <= 0 {
                before.push((vertex, open || (a == 0 && b > 0)));
            }
            if a * b < 0 {
                let middle = self.middle((vertex, far[index]), (corners[next].0, far[next]), line);
                if a > 0 {
                    beyond.push((middle, true));
                    before.push((middle, open));
                } else {
                    before.push((middle, true));
                    beyond.push((middle, open));
                }
            }
        }
        (beyond, before)
    }

    /// Whether corners make a polygon one can stand on.
    fn solid(&self, corners: &[Corner]) -> bool {
        let at = |i: usize| flat(self.vertices[corners[i % corners.len()].0 as usize]);
        corners.len() >= 3
            && (0..corners.len())
                .map(|i| at(i).perp_dot(at(i + 1)))
                .sum::<f32>()
                .abs()
                > 1e-6
    }
}

impl NavMesh {
    /// The polygons with corners at the same place made the same corner.
    fn welded(&self) -> Vec<Vec<u32>> {
        let data = &*self.0;
        let mut first: HashMap<[u32; 3], u32> = HashMap::new();
        let one: Vec<u32> = (data.vertices.iter().enumerate())
            .map(|(index, vertex)| {
                let bits = vertex.to_array().map(|v| (v + 0.0).to_bits());
                *first.entry(bits).or_insert(index as u32)
            })
            .collect();
        (data.polygons.iter())
            .map(|polygon| polygon.iter().map(|v| one[*v as usize]).collect())
            .collect()
    }

    /// This mesh without what the cuts cover. `welded` is [`Self::welded`] of it.
    fn carved(&self, welded: &[Vec<u32>], cuts: &[Cut]) -> NavMesh {
        let data = &*self.0;
        let mut cutter = Cutter {
            vertices: data.vertices.clone(),
            ..default()
        };
        let mut work: Vec<(Vec<Corner>, f32)> = (welded.iter().zip(&data.neighbours))
            .zip(&data.costs)
            .map(|((polygon, behind), cost)| {
                let corners = (polygon.iter().zip(behind))
                    .map(|(vertex, behind)| (*vertex, *behind != NO_NEIGHBOUR))
                    .collect();
                (corners, *cost)
            })
            .collect();
        let mut line = 0;
        let mut places = Vec::new();
        for cut in cuts {
            let lines = cut.lines();
            // what is cut off is added behind and not looked at again for this cut
            for index in 0..work.len() {
                places.clear();
                places.extend((work[index].0.iter()).map(|c| cutter.vertices[c.0 as usize]));
                if places.is_empty() || !cut.touches(&lines, &places) {
                    continue;
                }
                let (mut rest, cost) = std::mem::take(&mut work[index]);
                cutter.refine(&mut rest);
                for (number, (at, out)) in lines.iter().enumerate() {
                    let (beyond, before) = cutter.split(&rest, line + number as u32, *at, *out);
                    if cutter.solid(&beyond) {
                        work.push((beyond, cost));
                    }
                    rest = before;
                    if !cutter.solid(&rest) {
                        break;
                    }
                }
                // what is left lies under the obstacle
            }
            line += lines.len() as u32;
        }

        let (mut polygons, mut open, mut costs) = (Vec::new(), Vec::new(), Vec::new());
        for (mut corners, cost) in work {
            if corners.is_empty() {
                continue;
            }
            cutter.refine(&mut corners);
            polygons.push(corners.iter().map(|c| c.0).collect::<Vec<u32>>());
            open.push(corners.iter().map(|c| c.1).collect::<Vec<bool>>());
            costs.push(cost);
        }
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for (index, polygon) in polygons.iter().enumerate() {
            for (edge, &from) in polygon.iter().enumerate() {
                if open[index][edge] {
                    edges.insert((from, polygon[(edge + 1) % polygon.len()]), index as u32);
                }
            }
        }
        let neighbours = (polygons.iter().zip(&open))
            .map(|(polygon, open)| {
                (0..polygon.len())
                    .map(|edge| {
                        let back = (polygon[(edge + 1) % polygon.len()], polygon[edge]);
                        match edges.get(&back) {
                            Some(&behind) if open[edge] => behind,
                            _ => NO_NEIGHBOUR,
                        }
                    })
                    .collect()
            })
            .collect();
        NavMesh(Arc::new(NavData::finish(
            cutter.vertices,
            polygons,
            neighbours,
            costs,
        )))
    }

    pub fn is_empty(&self) -> bool {
        self.0.polygons.is_empty()
    }

    /// The corners of every polygon, to draw them.
    pub fn polygons(&self) -> impl Iterator<Item = Vec<Vec3>> + '_ {
        let data = &self.0;
        (data.polygons.iter())
            .map(|polygon| polygon.iter().map(|v| data.vertices[*v as usize]).collect())
    }

    fn corner(&self, polygon: usize, index: usize) -> Vec3 {
        let corners = &self.0.polygons[polygon];
        self.0.vertices[corners[index % corners.len()] as usize]
    }

    /// How high the polygon is over a spot inside it.
    fn height(&self, polygon: usize, spot: Vec3) -> f32 {
        let count = self.0.polygons[polygon].len();
        let a = self.corner(polygon, 0);
        let mut best = (f32::NEG_INFINITY, a.y);
        for i in 1..count - 1 {
            let (b, c) = (self.corner(polygon, i), self.corner(polygon, i + 1));
            let whole = side(a, b, c);
            if whole.abs() < 1e-9 {
                continue;
            }
            let (u, v) = (side(spot, b, c) / whole, side(a, spot, c) / whole);
            let w = 1.0 - u - v;
            let inside = u.min(v).min(w);
            if inside > best.0 {
                let (u, v, w) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0), w.clamp(0.0, 1.0));
                best = (
                    inside,
                    (a.y * u + b.y * v + c.y * w) / (u + v + w).max(1e-6),
                );
            }
        }
        best.1
    }

    /// The point of a polygon closest to `point`, seen from above.
    fn closest(&self, polygon: usize, point: Vec3) -> Vec3 {
        let count = self.0.polygons[polygon].len();
        let edges = || (0..count).map(|i| (self.corner(polygon, i), self.corner(polygon, i + 1)));
        if edges().all(|(a, b)| side(a, b, point) <= 1e-6) {
            return Vec3::new(point.x, self.height(polygon, point), point.z);
        }
        let mut best = (f32::INFINITY, point);
        for (a, b) in edges() {
            let along = flat(b - a);
            let t =
                (flat(point - a).dot(along) / along.length_squared().max(1e-12)).clamp(0.0, 1.0);
            let near = a.lerp(b, t);
            let distance = flat(near - point).length_squared();
            if distance < best.0 {
                best = (distance, near);
            }
        }
        best.1
    }

    /// The polygon closest to a point and the point on it.
    fn locate(&self, point: Vec3, reach: f32) -> Option<(usize, Vec3)> {
        let grid = &self.0.grid;
        if grid.cells.is_empty() {
            return None;
        }
        let (x0, x1, z0, z1) = grid.range(flat(point) - reach, flat(point) + reach);
        let mut best: Option<(f32, usize, Vec3)> = None;
        for z in z0..=z1 {
            for x in x0..=x1 {
                for &polygon in &grid.cells[z * grid.width + x] {
                    let polygon = polygon as usize;
                    if self.0.polygons[polygon].len() < 3 {
                        continue;
                    }
                    let near = self.closest(polygon, point);
                    let distance = near.distance(point);
                    if distance <= reach && best.is_none_or(|(least, ..)| distance < least) {
                        best = Some((distance, polygon, near));
                    }
                }
            }
        }
        best.map(|(_, polygon, near)| (polygon, near))
    }

    /// The point on the mesh closest to `point`, if one is that near.
    pub fn snap(&self, point: Vec3, max_distance: f32) -> Option<Vec3> {
        self.locate(point, max_distance).map(|(_, near)| near)
    }

    /// Whether there is a way between two points.
    pub fn reachable(&self, from: Vec3, to: Vec3) -> bool {
        match (self.locate(from, SNAP), self.locate(to, SNAP)) {
            (Some((a, _)), Some((b, _))) => self.0.islands[a] == self.0.islands[b],
            _ => false,
        }
    }

    /// A point on the mesh at most `radius` from `around`. The seed is
    /// moved on, the same seed gives the same point.
    pub fn random_point(&self, around: Vec3, radius: f32, seed: &mut u32) -> Option<Vec3> {
        let mut roll = || {
            let mut x = (*seed).max(1);
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *seed = x;
            (x >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..8 {
            let angle = roll() * std::f32::consts::TAU;
            let far = radius * roll().sqrt();
            let spot = around + Vec3::new(angle.cos(), 0.0, angle.sin()) * far;
            if let Some(found) = self.snap(spot, SNAP.min(radius.max(0.1)))
                && flat(found - around).length() <= radius + 1e-3
            {
                return Some(found);
            }
        }
        None
    }

    /// Whether the straight line between two points stays on the mesh
    /// and on ground that costs no more than `dearest`. In doubt it
    /// does not.
    fn sees(&self, a: Vec3, b: Vec3, dearest: f32) -> bool {
        const SLACK: f32 = 1e-4;
        let data = &*self.0;
        let along = Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or_zero();
        let Some((mut polygon, _)) = self.locate(a + along * 1e-3, 0.05) else {
            return false;
        };
        for _ in 0..data.polygons.len() {
            if data.costs[polygon] > dearest {
                return false;
            }
            let count = data.polygons[polygon].len();
            let mut leaves: Option<(f32, usize)> = None;
            let mut outside = false;
            for edge in 0..count {
                let (c, d) = (self.corner(polygon, edge), self.corner(polygon, edge + 1));
                let (start, end) = (side(c, d, a), side(c, d, b));
                if end <= SLACK {
                    continue;
                }
                outside = true;
                let t = start / (start - end);
                // edges in one line are all left at the same time, it is the
                // one the crossing lies on that leads on
                let (crossing, span) = (flat(a.lerp(b, t) - c), flat(d - c));
                let on = crossing.dot(span) / span.length_squared().max(1e-12);
                if !(-SLACK..=1.0 + SLACK).contains(&on) {
                    continue;
                }
                if leaves.is_none_or(|(least, _)| t < least) {
                    leaves = Some((t, edge));
                }
            }
            let Some((_, edge)) = leaves else {
                // inside every edge: the end lies in this polygon
                return !outside;
            };
            let next = data.neighbours[polygon][edge] as usize;
            if next >= data.polygons.len() {
                return false;
            }
            polygon = next;
        }
        false
    }

    /// The polygons to cross from one to another, each with the edge it
    /// is left by.
    fn chain(&self, from: (usize, Vec3), to: (usize, Vec3)) -> Option<Vec<(usize, usize)>> {
        let data = &*self.0;
        let (start, goal) = (from.0, to.0);
        if data.islands[start] != data.islands[goal] {
            return None;
        }
        let count = data.polygons.len();
        let mut best = vec![f32::INFINITY; count];
        let mut entry = vec![Vec3::ZERO; count];
        let mut before = vec![(u32::MAX, 0u32); count];
        let mut closed = vec![false; count];
        let mut open = BinaryHeap::new();
        best[start] = 0.0;
        entry[start] = from.1;
        open.push(Open(0.0, start as u32));
        while let Some(Open(_, polygon)) = open.pop() {
            let polygon = polygon as usize;
            if std::mem::replace(&mut closed[polygon], true) {
                continue;
            }
            if polygon == goal {
                break;
            }
            for (edge, &behind) in data.neighbours[polygon].iter().enumerate() {
                let next = behind as usize;
                if next >= count || closed[next] {
                    continue;
                }
                let middle = (self.corner(polygon, edge) + self.corner(polygon, edge + 1)) * 0.5;
                let cost = best[polygon] + entry[polygon].distance(middle) * data.costs[polygon];
                if cost < best[next] {
                    best[next] = cost;
                    entry[next] = middle;
                    before[next] = (polygon as u32, edge as u32);
                    open.push(Open(cost + middle.distance(to.1) * data.cheapest, behind));
                }
            }
        }
        if !closed[goal] {
            return None;
        }
        let mut chain = Vec::new();
        let mut at = goal;
        while at != start {
            let (polygon, edge) = before[at];
            chain.push((polygon as usize, edge as usize));
            at = polygon as usize;
        }
        chain.reverse();
        Some(chain)
    }

    /// The way from one point to another, both at most [`SNAP`] off the mesh.
    pub fn path(&self, from: Vec3, to: Vec3) -> Option<NavPath> {
        let start = self.locate(from, SNAP)?;
        let goal = self.locate(to, SNAP)?;
        let chain = self.chain(start, goal)?;
        let (from_polygon, to_polygon) = (start.0, goal.0);
        let (start, goal) = (start.1, goal.1);
        let mut portals = vec![(start, start)];
        portals.extend(
            chain.iter().map(|&(polygon, edge)| {
                (self.corner(polygon, edge), self.corner(polygon, edge + 1))
            }),
        );
        portals.push((goal, goal));

        // the funnel: pull the way tight through the edges it crosses
        let same = |a: Vec3, b: Vec3| flat(a - b).length_squared() < 1e-10;
        let mut points = vec![start];
        let (mut apex, mut left, mut right) = (start, start, start);
        let (mut left_at, mut right_at) = (0, 0);
        let mut i = 1;
        while i < portals.len() {
            let (l, r) = portals[i];
            if side(apex, right, r) >= 0.0 {
                if same(apex, right) || side(apex, left, r) < 0.0 {
                    right = r;
                    right_at = i;
                } else {
                    points.push(left);
                    apex = left;
                    right = apex;
                    right_at = left_at;
                    i = left_at + 1;
                    continue;
                }
            }
            if side(apex, left, l) <= 0.0 {
                if same(apex, left) || side(apex, right, l) > 0.0 {
                    left = l;
                    left_at = i;
                } else {
                    points.push(right);
                    apex = right;
                    left = apex;
                    left_at = right_at;
                    i = right_at + 1;
                    continue;
                }
            }
            i += 1;
        }
        points.push(goal);
        points.dedup_by(|a, b| same(*a, *b));
        if points.len() < 2 {
            points.push(goal);
        }
        // the polygons crossed need not hold the straight line, so
        // corners that can see past each other are left out
        let dearest = (chain.iter().map(|(polygon, _)| *polygon))
            .chain([from_polygon, to_polygon])
            .map(|polygon| self.0.costs[polygon])
            .fold(0.0, f32::max);
        let mut at = 0;
        while at + 2 < points.len() {
            let seen = (at + 2..points.len())
                .rev()
                .find(|&far| self.sees(points[at], points[far], dearest));
            if let Some(far) = seen {
                points.drain(at + 1..far);
            }
            at += 1;
        }
        let length = points
            .windows(2)
            .map(|pair| pair[0].distance(pair[1]))
            .sum();
        Some(NavPath { points, length })
    }
}

/// Asks the navigation mesh of the map that is there.
#[derive(SystemParam)]
pub struct Nav<'w, 's> {
    meshes: Query<'w, 's, &'static NavMesh>,
}

impl Nav<'_, '_> {
    fn mesh(&self) -> Option<&NavMesh> {
        self.meshes.iter().next()
    }

    /// Whether a mesh is loaded. Before that every question fails.
    pub fn ready(&self) -> bool {
        self.mesh().is_some()
    }

    /// See [`NavMesh::path`].
    pub fn path(&self, from: Vec3, to: Vec3) -> Option<NavPath> {
        self.mesh()?.path(from, to)
    }

    /// See [`NavMesh::snap`].
    pub fn snap(&self, point: Vec3, max_distance: f32) -> Option<Vec3> {
        self.mesh()?.snap(point, max_distance)
    }

    /// See [`NavMesh::random_point`].
    pub fn random_point(&self, around: Vec3, radius: f32, seed: &mut u32) -> Option<Vec3> {
        self.mesh()?.random_point(around, radius, seed)
    }

    /// See [`NavMesh::reachable`].
    pub fn reachable(&self, from: Vec3, to: Vec3) -> bool {
        self.mesh().is_some_and(|mesh| mesh.reachable(from, to))
    }
}

/// Walks the entity to where it is sent.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(Transform)]
pub struct NavAgent {
    /// Metres a second, unused with a character controller.
    pub speed: f32,
    /// How close to the goal counts as there.
    pub stop_distance: f32,
    /// How far it keeps away from other agents.
    pub separation: f32,
    /// Seconds it looks ahead to step out of the way of others, 0 for not at all.
    pub avoidance: f32,
    /// Where it was a tick ago, and how fast it went since, seen from above.
    last: Option<Vec3>,
    velocity: Vec2,
    goal: Option<Vec3>,
    /// The goal it stands at.
    reached: Option<Vec3>,
    path: Vec<Vec3>,
    corner: usize,
    searched: bool,
    age: f32,
    remaining: f32,
    halt: bool,
}

impl Default for NavAgent {
    fn default() -> Self {
        Self::new(NavAgentDef::default())
    }
}

impl NavAgent {
    /// Takes `by` from every place it remembers, the origin of the scene moved.
    pub(crate) fn shift(&mut self, by: Vec3) {
        self.goal = self.goal.map(|goal| goal - by);
        self.reached = self.reached.map(|reached| reached - by);
        self.last = self.last.map(|last| last - by);
        for point in &mut self.path {
            *point -= by;
        }
    }

    pub fn new(def: NavAgentDef) -> Self {
        Self {
            speed: def.speed,
            stop_distance: def.stop_distance,
            separation: def.separation,
            avoidance: def.avoidance,
            last: None,
            velocity: Vec2::ZERO,
            goal: None,
            reached: None,
            path: Vec::new(),
            corner: 0,
            searched: false,
            age: 0.0,
            remaining: 0.0,
            halt: false,
        }
    }

    /// Sends it off. [`Arrived`] or [`PathFailed`] tells how it ended.
    pub fn go_to(&mut self, point: Vec3) {
        self.goal = Some(point);
        self.reached = None;
        self.searched = false;
        self.age = 0.0;
    }

    pub fn stop(&mut self) {
        self.halt = self.goal.is_some();
        self.goal = None;
        self.reached = None;
        self.path.clear();
        self.remaining = 0.0;
    }

    pub fn destination(&self) -> Option<Vec3> {
        self.goal
    }

    /// Metres still to walk, 0 before the way is known.
    pub fn remaining(&self) -> f32 {
        self.remaining
    }

    pub fn moving(&self) -> bool {
        self.goal.is_some()
    }

    /// Whether it stands where it was sent last.
    pub fn arrived(&self) -> bool {
        self.reached.is_some()
    }

    /// The corners still ahead, to draw them.
    pub fn corners(&self) -> &[Vec3] {
        self.path.get(self.corner..).unwrap_or_default()
    }

    fn end(&mut self, reached: Option<Vec3>) {
        self.goal = None;
        self.reached = reached;
        self.path.clear();
        self.remaining = 0.0;
    }
}

/// The agent is where it was sent.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq)]
pub struct Arrived {
    pub entity: Entity,
}

/// There is no way to where the agent was sent. It stands still.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq)]
pub struct PathFailed {
    pub entity: Entity,
}

/// A box nobody walks through, cut out of the navigation mesh where it
/// stands. It may move and go away, the mesh follows within [`CARVE`] seconds.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(Transform)]
pub struct NavObstacle {
    /// Edge lengths, the entity is in the middle.
    pub size: Vec3,
    /// How far around the box nobody walks.
    pub margin: f32,
}

impl NavObstacle {
    pub fn new(def: NavObstacleDef) -> Self {
        Self {
            size: def.size,
            margin: def.margin,
        }
    }
}

impl Default for NavObstacle {
    fn default() -> Self {
        Self::new(NavObstacleDef::default())
    }
}

/// The mesh of a map as it was baked and what is cut out of it now, on the map root.
#[derive(Component, Debug, Clone)]
pub(crate) struct NavCuts {
    base: NavMesh,
    welded: Vec<Vec<u32>>,
    cuts: Vec<Cut>,
    /// Seconds until it may be cut again.
    wait: f32,
}

impl NavCuts {
    /// Takes `by` from every place, the origin of the scene moved.
    pub(crate) fn shift(&mut self, by: Vec3) {
        self.base.shift(by);
        for cut in &mut self.cuts {
            for point in &mut cut.outline {
                *point -= flat(by);
            }
            cut.low -= by.y;
            cut.high -= by.y;
        }
    }
}

/// Cuts the obstacles out of the mesh when one of them came, went or moved.
fn carve(
    time: Res<Time>,
    obstacles: Query<(Entity, &NavObstacle, &GlobalTransform)>,
    mut roots: Query<(Entity, &mut NavMesh, Option<&mut NavCuts>)>,
    mut agents: Query<&mut NavAgent>,
    mut commands: Commands,
) {
    if roots.is_empty() {
        return;
    }
    let mut found: Vec<(Entity, Cut)> = obstacles
        .iter()
        .filter_map(|(entity, obstacle, place)| Some((entity, Cut::of(obstacle, place)?)))
        .collect();
    found.sort_by_key(|(entity, _)| *entity);
    let cuts: Vec<Cut> = found.into_iter().map(|(_, cut)| cut).collect();
    let mut cut_anew = false;
    for (entity, mut mesh, state) in &mut roots {
        match state {
            Some(mut state) => {
                state.wait -= time.delta_secs();
                let same = state.cuts.len() == cuts.len()
                    && state.cuts.iter().zip(&cuts).all(|(a, b)| a.same(b));
                if same || state.wait > 0.0 {
                    continue;
                }
                *mesh = match cuts.is_empty() {
                    true => state.base.clone(),
                    false => state.base.carved(&state.welded, &cuts),
                };
                state.cuts = cuts.clone();
                state.wait = CARVE;
            }
            None if cuts.is_empty() => continue,
            None => {
                let base = mesh.clone();
                let welded = base.welded();
                *mesh = base.carved(&welded, &cuts);
                commands.entity(entity).insert(NavCuts {
                    base,
                    welded,
                    cuts: cuts.clone(),
                    wait: CARVE,
                });
            }
        }
        cut_anew = true;
    }
    if cut_anew {
        // the way an agent knows may lead through what is closed now
        for mut agent in &mut agents {
            if agent.goal.is_some() && agent.searched {
                agent.age = REPATH;
            }
        }
    }
}

/// The agents are steered in it, in [`FixedUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NavTick;

pub(crate) fn plugin(app: &mut App) {
    app.init_asset::<MgeNavMesh>()
        .init_asset_loader::<MgeNavMeshLoader>()
        .add_systems(PreUpdate, build)
        .add_systems(PostUpdate, carve.after(TransformSystems::Propagate))
        .add_systems(FixedUpdate, steer.in_set(NavTick).before(CharacterTick));
}

/// Puts the mesh on the map root once its file is read, and again when
/// the file changed.
fn build(
    mut changes: MessageReader<AssetEvent<MgeNavMesh>>,
    meshes: Res<Assets<MgeNavMesh>>,
    roots: Query<(Entity, &NavSource, Has<NavMesh>)>,
    origin: Res<crate::origin::WorldOrigin>,
    mut commands: Commands,
) {
    let changed: Vec<_> = changes
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect();
    for (entity, source, built) in &roots {
        if built && !changed.contains(&source.0.id()) {
            continue;
        }
        if let Some(mesh) = meshes.get(&source.0) {
            // the file knows nothing of an origin that moved
            let mut built = NavMesh::new(mesh.def.clone());
            built.shift(origin.offset().as_vec3());
            // the obstacles are cut out of the new one
            commands.entity(entity).insert(built).remove::<NavCuts>();
        }
    }
}

fn steer(
    time: Res<Time>,
    nav: Nav,
    mut agents: Query<(
        Entity,
        &mut NavAgent,
        &mut Transform,
        Option<&mut MoveIntent>,
    )>,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    let mut others: Vec<(Entity, Vec3, Option<Vec3>, Vec2)> = Vec::new();
    for (entity, mut agent, transform, _) in &mut agents {
        let at = transform.translation;
        let moved = agent
            .last
            .map_or(Vec2::ZERO, |last| flat(at - last) / dt.max(1e-4));
        let agent = agent.bypass_change_detection();
        agent.last = Some(at);
        agent.velocity = moved.clamp_length_max(FASTEST);
        others.push((entity, at, agent.reached, agent.velocity));
    }
    let mut searches = SEARCHES;
    for (entity, mut agent, mut transform, mut intent) in &mut agents {
        let rest = |intent: &mut Option<Mut<MoveIntent>>| {
            if let Some(intent) = intent {
                intent.direction = Vec3::ZERO;
            }
        };
        let Some(goal) = agent.goal else {
            if std::mem::take(&mut agent.halt) {
                rest(&mut intent);
            }
            continue;
        };
        let at = transform.translation;
        agent.age += dt;
        if !agent.searched || agent.age >= REPATH {
            // the mesh may still be on its way
            if nav.ready() && searches > 0 {
                searches -= 1;
                match nav.path(at, goal) {
                    Some(path) => {
                        agent.path = path.points;
                        agent.corner = 1;
                        agent.searched = true;
                        agent.age = 0.0;
                    }
                    None => {
                        agent.end(None);
                        rest(&mut intent);
                        commands.trigger(PathFailed { entity });
                        continue;
                    }
                }
            }
            if !agent.searched {
                rest(&mut intent);
                continue;
            }
        }

        let last = agent.path.len() - 1;
        while agent.corner < last && flat(agent.path[agent.corner] - at).length() < CORNER {
            agent.corner += 1;
        }
        let target = agent.path[agent.corner];
        let ahead: f32 = agent.path[agent.corner..]
            .windows(2)
            .map(|pair| pair[0].distance(pair[1]))
            .sum();
        let remaining = flat(target - at).length() + ahead;
        agent.remaining = remaining;

        // someone who stands at the same goal is as good as the goal
        let reach = agent.separation * 1.2;
        let taken = others.iter().any(|(other, place, reached, _)| {
            *other != entity
                && reached.is_some_and(|reached| reached.distance(goal) < 0.1)
                && flat(*place - at).length() < reach
        });
        if taken || flat(agent.path[last] - at).length() <= agent.stop_distance.max(0.01) {
            agent.end(Some(goal));
            rest(&mut intent);
            commands.trigger(Arrived { entity });
            continue;
        }

        let mut heading =
            flat(target - at).normalize_or_zero() * (remaining / SLOW).clamp(0.2, 1.0);
        if agent.separation > 0.0 {
            for (other, place, ..) in &others {
                let apart = flat(at - *place);
                let distance = apart.length();
                if *other == entity || distance >= agent.separation {
                    continue;
                }
                let away = if distance > 1e-4 {
                    apart / distance
                } else {
                    // exactly on each other: each picks its own way out
                    Vec2::from_angle(entity.to_bits() as f32)
                };
                heading += away * (1.0 - distance / agent.separation) * PUSH;
            }
        }
        let along = flat(target - at).normalize_or_zero();
        if agent.avoidance > 0.0 && along != Vec2::ZERO {
            // where it and the others are when they are closest, if all walk on as now
            let pace = match agent.velocity.length() {
                pace if pace > 0.1 => pace,
                _ => agent.speed,
            };
            let mine = along * pace;
            let room = agent.separation.max(0.3);
            let right = -along.perp();
            for (other, place, _, theirs) in &others {
                let to = flat(*place - at);
                let closing = mine - *theirs;
                let speed = closing.length_squared();
                if *other == entity || speed < 1e-6 {
                    continue;
                }
                let when = to.dot(closing) / speed;
                // whom it would only meet where it stops anyway is not in its way
                if when <= 0.0 || when > agent.avoidance || when * pace > remaining - room {
                    continue;
                }
                let miss = to - closing * when;
                let gap = miss.length();
                if gap >= room {
                    continue;
                }
                // to the side it would pass on anyway, head on everyone keeps right
                let pass = -miss.dot(right);
                let turn = if pass.abs() > 1e-3 {
                    pass.signum()
                } else {
                    1.0
                };
                let urgent = (1.0 - when / agent.avoidance) * (1.0 - gap / room);
                heading += right * turn * urgent * AVOID;
            }
        }
        let heading = heading.clamp_length_max(1.0);
        let direction = Vec3::new(heading.x, 0.0, heading.y);
        match &mut intent {
            Some(intent) => intent.direction = direction,
            None => {
                let next = at + direction * agent.speed * dt;
                transform.translation = nav.snap(next, 1.0).unwrap_or(next);
                if let Some(yaw) = yaw_towards(direction) {
                    transform.rotation = Quat::from_rotation_y(yaw);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unit squares in a grid, without the ones named. `area` gives the
    /// area of a square, `height` how high a corner lies.
    fn squares(
        width: u32,
        depth: u32,
        holes: &[(u32, u32)],
        area: impl Fn(u32, u32) -> u8,
        costs: Vec<f32>,
    ) -> NavMeshDef {
        let mut def = NavMeshDef { costs, ..default() };
        for z in 0..=depth {
            for x in 0..=width {
                def.vertices.push(Vec3::new(x as f32, 0.0, z as f32));
            }
        }
        let there = |x: u32, z: u32| x < width && z < depth && !holes.contains(&(x, z));
        let number = |x: u32, z: u32| {
            let before = (0..z * width + x)
                .filter(|i| there(i % width, i / width))
                .count();
            if there(x, z) {
                before as u32
            } else {
                NO_NEIGHBOUR
            }
        };
        let corner = |x: u32, z: u32| z * (width + 1) + x;
        for z in 0..depth {
            for x in 0..width {
                if !there(x, z) {
                    continue;
                }
                def.polygons.push(vec![
                    corner(x, z),
                    corner(x, z + 1),
                    corner(x + 1, z + 1),
                    corner(x + 1, z),
                ]);
                def.neighbours.push(vec![
                    if x > 0 {
                        number(x - 1, z)
                    } else {
                        NO_NEIGHBOUR
                    },
                    number(x, z + 1),
                    number(x + 1, z),
                    if z > 0 {
                        number(x, z - 1)
                    } else {
                        NO_NEIGHBOUR
                    },
                ]);
                def.areas.push(area(x, z));
            }
        }
        assert_eq!(def.problem(), None);
        def
    }

    fn plain(width: u32, depth: u32, holes: &[(u32, u32)]) -> NavMesh {
        NavMesh::new(squares(width, depth, holes, |_, _| 0, vec![1.0]))
    }

    fn near(found: Vec3, wanted: Vec3) {
        assert!(found.distance(wanted) < 1e-3, "{found} is not {wanted}");
    }

    #[test]
    fn a_straight_path_has_two_points() {
        let mesh = plain(6, 6, &[]);
        let (from, to) = (Vec3::new(0.5, 0.0, 0.5), Vec3::new(5.5, 0.0, 4.2));
        let path = mesh.path(from, to).unwrap();
        assert_eq!(path.points, vec![from, to]);
        assert!((path.length - from.distance(to)).abs() < 1e-4);
        // the other way round too
        assert_eq!(mesh.path(to, from).unwrap().points, vec![to, from]);
    }

    #[test]
    fn a_path_goes_around_a_hole() {
        let holes = [(2, 1), (2, 2), (2, 3), (3, 1), (3, 2), (3, 3)];
        let mesh = plain(6, 5, &holes);
        let (from, to) = (Vec3::new(0.5, 0.0, 2.5), Vec3::new(5.5, 0.0, 2.5));
        let path = mesh.path(from, to).unwrap();
        // around two corners of the hole, on either side
        assert_eq!(path.points.len(), 4, "{:?}", path.points);
        let z = path.points[1].z;
        assert!(z == 1.0 || z == 4.0);
        near(path.points[1], Vec3::new(2.0, 0.0, z));
        near(path.points[2], Vec3::new(4.0, 0.0, z));
        // never through the hole
        for pair in path.points.windows(2) {
            for step in 0..=20 {
                let spot = pair[0].lerp(pair[1], step as f32 / 20.0);
                let inside = spot.x > 2.01 && spot.x < 3.99 && spot.z > 1.01 && spot.z < 3.99;
                assert!(!inside, "{spot} is in the hole");
            }
        }
    }

    #[test]
    fn points_off_the_mesh_are_snapped() {
        let mesh = plain(4, 4, &[]);
        near(
            mesh.snap(Vec3::new(-1.0, 0.5, 2.0), 2.0).unwrap(),
            Vec3::new(0.0, 0.0, 2.0),
        );
        near(
            mesh.snap(Vec3::new(5.0, 0.0, 5.0), 2.0).unwrap(),
            Vec3::new(4.0, 0.0, 4.0),
        );
        assert_eq!(mesh.snap(Vec3::new(-3.0, 0.0, 2.0), 2.0), None);
        let path = mesh
            .path(Vec3::new(-1.0, 0.0, 2.0), Vec3::new(2.0, 0.0, 5.0))
            .unwrap();
        near(path.points[0], Vec3::new(0.0, 0.0, 2.0));
        near(*path.points.last().unwrap(), Vec3::new(2.0, 0.0, 4.0));
        assert_eq!(mesh.path(Vec3::new(-9.0, 0.0, 2.0), Vec3::ONE), None);
    }

    #[test]
    fn separate_islands_are_unreachable() {
        let mesh = plain(5, 2, &[(2, 0), (2, 1)]);
        let (left, right) = (Vec3::new(0.5, 0.0, 0.5), Vec3::new(4.5, 0.0, 0.5));
        assert!(!mesh.reachable(left, right));
        assert_eq!(mesh.path(left, right), None);
        assert!(mesh.reachable(left, Vec3::new(1.5, 0.0, 1.5)));
    }

    #[test]
    fn cheap_areas_are_preferred() {
        // straight on lies a strip of area 1, the way around is free
        let strip = |x: u32, z: u32| u8::from(x == 2 && z < 3);
        let (from, to) = (Vec3::new(0.5, 0.0, 0.5), Vec3::new(4.5, 0.0, 0.5));
        let costly = NavMesh::new(squares(5, 4, &[], strip, vec![1.0, 20.0]));
        let around = costly.path(from, to).unwrap();
        assert!(
            around.points.iter().any(|point| point.z >= 3.0),
            "{:?}",
            around.points
        );
        let cheap = NavMesh::new(squares(5, 4, &[], strip, vec![1.0, 1.0]));
        assert_eq!(cheap.path(from, to).unwrap().points.len(), 2);
    }

    #[test]
    fn the_upper_floor_is_chosen_by_height() {
        let mut def = squares(2, 1, &[], |_, _| 0, vec![1.0]);
        // the second square lies over the first, three metres up
        for corner in def.polygons[1].clone() {
            def.vertices
                .push(def.vertices[corner as usize] + Vec3::new(-1.0, 3.0, 0.0));
        }
        def.polygons[1] = vec![6, 7, 8, 9];
        def.neighbours = vec![vec![NO_NEIGHBOUR; 4]; 2];
        let mesh = NavMesh::new(def);
        near(
            mesh.snap(Vec3::new(0.5, 0.4, 0.5), 2.0).unwrap(),
            Vec3::new(0.5, 0.0, 0.5),
        );
        near(
            mesh.snap(Vec3::new(0.5, 2.6, 0.5), 2.0).unwrap(),
            Vec3::new(0.5, 3.0, 0.5),
        );
        assert!(!mesh.reachable(Vec3::new(0.5, 0.0, 0.5), Vec3::new(0.5, 3.0, 0.5)));
    }

    #[test]
    fn the_height_follows_a_slope() {
        let mut def = squares(1, 1, &[], |_, _| 0, vec![1.0]);
        for vertex in &mut def.vertices {
            vertex.y = vertex.x * 2.0;
        }
        let mesh = NavMesh::new(def);
        near(
            mesh.snap(Vec3::new(0.25, 0.0, 0.7), 2.0).unwrap(),
            Vec3::new(0.25, 0.5, 0.7),
        );
    }

    #[test]
    fn a_mesh_wound_the_other_way_works_too() {
        let mut def = squares(
            6,
            5,
            &[(2, 1), (2, 2), (2, 3), (3, 1), (3, 2), (3, 3)],
            |_, _| 0,
            vec![1.0],
        );
        for (polygon, behind) in def.polygons.iter_mut().zip(&mut def.neighbours) {
            polygon.reverse();
            // edge i now is what edge 2 - i was, the last stays
            behind.swap(0, 2);
        }
        let mesh = NavMesh::new(def);
        let path = mesh
            .path(Vec3::new(0.5, 0.0, 2.5), Vec3::new(5.5, 0.0, 2.5))
            .unwrap();
        assert_eq!(path.points.len(), 4, "{:?}", path.points);
    }

    fn boxed(at: Vec3, size: Vec3, turn: f32) -> Cut {
        let place = Transform::from_translation(at).with_rotation(Quat::from_rotation_y(turn));
        let obstacle = NavObstacle { size, margin: 0.0 };
        Cut::of(&obstacle, &GlobalTransform::from(place)).unwrap()
    }

    /// The ground a mesh covers. Fails when two polygons do not agree on
    /// being behind each other, or one has a dent.
    fn ground_of(mesh: &NavMesh) -> f32 {
        let data = &*mesh.0;
        let mut ground = 0.0;
        for (index, polygon) in data.polygons.iter().enumerate() {
            let count = polygon.len();
            assert_eq!(data.neighbours[index].len(), count);
            for edge in 0..count {
                let (a, b) = (mesh.corner(index, edge), mesh.corner(index, edge + 1));
                for other in 0..count {
                    assert!(
                        side(a, b, mesh.corner(index, other)) <= 1e-3,
                        "{index} has a dent"
                    );
                }
                ground -= flat(a).perp_dot(flat(b)) * 0.5;
                let behind = data.neighbours[index][edge] as usize;
                if behind >= data.polygons.len() {
                    continue;
                }
                let back = (0..data.polygons[behind].len()).find(|&back| {
                    mesh.corner(behind, back).distance(b) < 1e-4
                        && mesh.corner(behind, back + 1).distance(a) < 1e-4
                });
                let back = back.unwrap_or_else(|| panic!("{behind} has no edge to {index}"));
                assert_eq!(data.neighbours[behind][back], index as u32);
            }
        }
        ground
    }

    #[test]
    fn an_obstacle_is_cut_out() {
        let mesh = plain(6, 5, &[]);
        let welded = mesh.welded();
        // not along the edges of the squares, and across several of them
        let cut = boxed(Vec3::new(3.1, 0.5, 2.4), Vec3::new(1.7, 1.0, 2.5), 0.0);
        let carved = mesh.carved(&welded, &[cut]);
        assert!((ground_of(&mesh) - 30.0).abs() < 1e-3);
        assert!((ground_of(&carved) - (30.0 - 1.7 * 2.5)).abs() < 1e-3);
        let (from, to) = (Vec3::new(0.5, 0.0, 2.5), Vec3::new(5.5, 0.0, 2.5));
        assert_eq!(mesh.path(from, to).unwrap().points.len(), 2);
        let path = carved.path(from, to).unwrap();
        // around a corner of it, and so longer than straight across
        assert!(path.points.len() >= 3, "{:?}", path.points);
        assert!(path.length > 5.2, "{}", path.length);
        for pair in path.points.windows(2) {
            for step in 0..=20 {
                let spot = pair[0].lerp(pair[1], step as f32 / 20.0);
                let inside = (spot.x - 3.1).abs() < 0.84 && (spot.z - 2.4).abs() < 1.24;
                assert!(!inside, "{spot} is in the obstacle");
            }
        }
        // nobody stands in it
        let snapped = carved.snap(Vec3::new(3.1, 0.0, 2.4), 2.0).unwrap();
        assert!((snapped.x - 3.1).abs() >= 0.85 - 1e-3 || (snapped.z - 2.4).abs() >= 1.25 - 1e-3);
    }

    #[test]
    fn turned_and_several_obstacles_leave_a_sound_mesh() {
        let mesh = plain(8, 8, &[]);
        let welded = mesh.welded();
        let cuts = [
            boxed(Vec3::new(2.3, 0.0, 2.6), Vec3::new(1.5, 1.0, 1.0), 0.6),
            boxed(Vec3::new(5.6, 0.0, 5.2), Vec3::new(2.0, 1.0, 0.7), -1.1),
            // right on the lines between squares
            boxed(Vec3::new(6.0, 0.0, 2.0), Vec3::new(2.0, 1.0, 2.0), 0.0),
        ];
        let carved = mesh.carved(&welded, &cuts);
        let left = 64.0 - 1.5 - 1.4 - 4.0;
        assert!(
            (ground_of(&carved) - left).abs() < 1e-2,
            "{}",
            ground_of(&carved)
        );
        // everything still hangs together
        let corner = Vec3::new(0.2, 0.0, 0.2);
        for spot in [
            Vec3::new(7.8, 0.0, 7.8),
            Vec3::new(7.8, 0.0, 0.2),
            Vec3::new(4.0, 0.0, 4.0),
        ] {
            assert!(carved.reachable(corner, spot), "{spot}");
            assert!(carved.path(corner, spot).is_some(), "{spot}");
        }
        // the same cuts in another order cover the same ground
        let other = [cuts[2].clone(), cuts[0].clone(), cuts[1].clone()];
        assert!((ground_of(&mesh.carved(&welded, &other)) - left).abs() < 1e-2);
    }

    #[test]
    fn obstacles_that_overlap_are_cut_once() {
        let mesh = plain(6, 6, &[]);
        let welded = mesh.welded();
        let cuts = [
            boxed(Vec3::new(2.5, 0.0, 3.0), Vec3::new(2.0, 1.0, 2.0), 0.0),
            boxed(Vec3::new(3.5, 0.0, 3.0), Vec3::new(2.0, 1.0, 2.0), 0.0),
        ];
        let carved = mesh.carved(&welded, &cuts);
        assert!((ground_of(&carved) - (36.0 - 6.0)).abs() < 1e-3);
    }

    #[test]
    fn an_obstacle_across_a_corridor_closes_it() {
        let mesh = plain(6, 2, &[]);
        let welded = mesh.welded();
        let (left, right) = (Vec3::new(0.5, 0.0, 1.0), Vec3::new(5.5, 0.0, 1.0));
        let door = boxed(Vec3::new(3.0, 1.0, 1.0), Vec3::new(0.4, 2.0, 3.0), 0.0);
        let shut = mesh.carved(&welded, &[door]);
        assert!(!shut.reachable(left, right));
        assert_eq!(shut.path(left, right), None);
        // a door that does not reach the wall leaves a gap
        let ajar = boxed(Vec3::new(3.0, 1.0, 0.5), Vec3::new(0.4, 2.0, 2.0), 0.0);
        assert!(mesh.carved(&welded, &[ajar]).reachable(left, right));
    }

    #[test]
    fn an_obstacle_cuts_only_the_floor_it_stands_on() {
        let mut def = squares(2, 1, &[], |_, _| 0, vec![1.0]);
        for corner in def.polygons[1].clone() {
            def.vertices
                .push(def.vertices[corner as usize] + Vec3::new(-1.0, 3.0, 0.0));
        }
        def.polygons[1] = vec![6, 7, 8, 9];
        def.neighbours = vec![vec![NO_NEIGHBOUR; 4]; 2];
        let mesh = NavMesh::new(def);
        let cut = boxed(Vec3::new(0.5, 0.5, 0.5), Vec3::new(0.5, 1.0, 0.5), 0.0);
        let carved = mesh.carved(&mesh.welded(), &[cut]);
        assert!((ground_of(&carved) - 1.75).abs() < 1e-3);
        near(
            carved.snap(Vec3::new(0.5, 3.0, 0.5), 0.1).unwrap(),
            Vec3::new(0.5, 3.0, 0.5),
        );
        assert_eq!(carved.snap(Vec3::new(0.5, 0.0, 0.5), 0.1), None);
    }

    #[test]
    fn a_cut_keeps_the_height_of_a_slope() {
        let mut def = squares(4, 4, &[], |_, _| 0, vec![1.0]);
        for vertex in &mut def.vertices {
            vertex.y = vertex.x * 0.5;
        }
        let mesh = NavMesh::new(def);
        let cut = boxed(Vec3::new(2.0, 1.0, 2.0), Vec3::new(1.3, 4.0, 1.3), 0.3);
        let carved = mesh.carved(&mesh.welded(), &[cut]);
        for vertex in &carved.0.vertices {
            assert!((vertex.y - vertex.x * 0.5).abs() < 1e-4, "{vertex}");
        }
    }

    #[test]
    fn random_points_lie_on_the_mesh() {
        let mesh = plain(4, 4, &[]);
        let centre = Vec3::new(2.0, 0.0, 2.0);
        let mut seed = 7;
        let first = mesh.random_point(centre, 1.5, &mut seed).unwrap();
        assert!(first.distance(centre) <= 1.5 + 1e-3);
        assert_ne!(mesh.random_point(centre, 1.5, &mut seed), Some(first));
        let mut again = 7;
        assert_eq!(mesh.random_point(centre, 1.5, &mut again), Some(first));
        assert_eq!(
            mesh.random_point(Vec3::new(50.0, 0.0, 50.0), 1.0, &mut seed),
            None
        );
    }
}
