//! Bakes the navigation mesh of a map: what can be stood on is
//! gathered from the terrain and the static colliders, cut into cells
//! and merged into polygons by `rerecast`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::math::{Affine3A, UVec3, Vec3A};
use bevy::prelude::*;
use mge_format::{
    AssetRef, BakedGeometry, BodyKind, ColliderAssetDef, ColliderDef, ColliderShape, ComponentDef,
    EntityDef, EntityId, NO_NEIGHBOUR, NavEffect, NavMeshDef, NavSettingsDef,
};
use mge_runtime::with_overrides;
use rerecast::{AreaType, BuildContoursFlags, ConvexVolume, HeightfieldBuilder, TriMesh};

use crate::jobs::Progress;
use crate::project::{MapDoc, Project};

/// Entities with this tag are left out, with all below them.
pub const SKIP_TAG: &str = "no_nav";
/// Round shapes are cut into this many sides.
const SIDES: usize = 12;
/// How deep prefabs in prefabs are followed.
const DEPTH: usize = 8;
/// Above this many cells a bake takes long, the panel says so.
pub const MANY_CELLS: u64 = 4000 * 4000;
/// Above this many cells a bake is refused.
const TOO_MANY_CELLS: u64 = 4 * MANY_CELLS;

/// Everything a bake reads, taken off the project so the bake can run
/// on a thread of its own.
#[derive(Debug, Clone, Default)]
pub struct NavInput {
    /// In world space.
    pub vertices: Vec<Vec3>,
    pub indices: Vec<u32>,
    /// Boxes nobody walks in: where they stand and their edge lengths.
    pub blockers: Vec<(Transform, Vec3)>,
    /// Boxes whose ground belongs to an area.
    pub areas: Vec<(Transform, Vec3, u8)>,
    pub settings: NavSettingsDef,
    /// Colliders that take their shape from a model directly, their
    /// geometry is not known here.
    pub skipped: usize,
}

impl NavInput {
    /// Adds a triangle list in the space of `matrix`.
    fn mesh(
        &mut self,
        matrix: Affine3A,
        vertices: &[Vec3],
        triangles: impl Iterator<Item = [u32; 3]>,
    ) {
        let base = self.vertices.len() as u32;
        (self.vertices).extend(
            vertices
                .iter()
                .map(|vertex| matrix.transform_point3(*vertex)),
        );
        // a mirrored mesh would face inwards
        let mirrored = matrix.matrix3.determinant() < 0.0;
        for [a, b, c] in triangles {
            let (b, c) = if mirrored { (c, b) } else { (b, c) };
            self.indices.extend([base + a, base + b, base + c]);
        }
    }

    /// Adds a triangle of a convex shape, turned to face away from
    /// its middle.
    fn outward(&mut self, middle: Vec3, [a, b, c]: [Vec3; 3]) {
        let normal = (b - a).cross(c - a);
        if normal.length_squared() < 1e-12 {
            return;
        }
        let base = self.vertices.len() as u32;
        let (b, c) = if normal.dot(a - middle) < 0.0 {
            (c, b)
        } else {
            (b, c)
        };
        self.vertices.extend([a, b, c]);
        self.indices.extend([base, base + 1, base + 2]);
    }

    fn cuboid(&mut self, matrix: Affine3A, centre: Vec3, size: Vec3) {
        let half = size * 0.5;
        let corner = |bits: u32| {
            let sign = |bit: u32| if bits & bit == 0 { -1.0 } else { 1.0 };
            matrix.transform_point3(centre + half * Vec3::new(sign(1), sign(2), sign(4)))
        };
        let middle = matrix.transform_point3(centre);
        // the four corners of each side, around it
        for [a, b, c, d] in [
            [0, 1, 3, 2],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 3, 7, 5],
        ] {
            self.outward(middle, [corner(a), corner(b), corner(c)]);
            self.outward(middle, [corner(a), corner(c), corner(d)]);
        }
    }

    /// A shape turned around the y axis, `profile` holds radius and
    /// height from the top to the bottom.
    fn turned(&mut self, matrix: Affine3A, profile: &[(f32, f32)]) {
        let at = |(radius, y): (f32, f32), side: usize| {
            let angle = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            matrix.transform_point3(Vec3::new(radius * angle.cos(), y, radius * angle.sin()))
        };
        let middle = matrix.transform_point3(Vec3::ZERO);
        for pair in profile.windows(2) {
            for side in 0..SIDES {
                let (a, b) = (at(pair[0], side), at(pair[0], side + 1));
                let (c, d) = (at(pair[1], side + 1), at(pair[1], side));
                self.outward(middle, [a, b, c]);
                self.outward(middle, [a, c, d]);
            }
        }
    }

    fn capsule(&mut self, matrix: Affine3A, radius: f32, height: f32) {
        let straight = (height * 0.5 - radius).max(0.0);
        let rings = SIDES / 4;
        let mut profile = Vec::new();
        for ring in 0..=rings {
            let angle = ring as f32 / rings as f32 * std::f32::consts::FRAC_PI_2;
            profile.push((radius * angle.sin(), straight + radius * angle.cos()));
        }
        for ring in (0..=rings).rev() {
            let angle = ring as f32 / rings as f32 * std::f32::consts::FRAC_PI_2;
            profile.push((radius * angle.sin(), -straight - radius * angle.cos()));
        }
        self.turned(matrix, &profile);
    }

    fn hull(&mut self, matrix: Affine3A, points: &[Vec3], triangles: &[[u32; 3]]) {
        if points.is_empty() {
            return;
        }
        let at = |index: u32| {
            points
                .get(index as usize)
                .map(|point| matrix.transform_point3(*point))
        };
        let middle = matrix.transform_point3(points.iter().sum::<Vec3>() / points.len() as f32);
        for [a, b, c] in triangles {
            if let (Some(a), Some(b), Some(c)) = (at(*a), at(*b), at(*c)) {
                self.outward(middle, [a, b, c]);
            }
        }
    }

    fn geometry(&mut self, matrix: Affine3A, geometry: &BakedGeometry) {
        match geometry {
            BakedGeometry::Box { size } => self.cuboid(matrix, Vec3::ZERO, *size),
            BakedGeometry::Sphere { radius } => self.capsule(matrix, *radius, radius * 2.0),
            BakedGeometry::Capsule { radius, height } => self.capsule(matrix, *radius, *height),
            BakedGeometry::Cylinder { radius, height } => {
                let half = height * 0.5;
                self.turned(
                    matrix,
                    &[(0.0, half), (*radius, half), (*radius, -half), (0.0, -half)],
                );
            }
            BakedGeometry::Hull { points, indices } => self.hull(matrix, points, indices),
            BakedGeometry::Trimesh { vertices, indices } => {
                let count = vertices.len() as u32;
                let whole = |triangle: &&[u32; 3]| triangle.iter().all(|index| *index < count);
                self.mesh(matrix, vertices, indices.iter().filter(whole).copied());
            }
            BakedGeometry::Voxels {
                size,
                origin,
                cells,
            } => {
                for cell in cells {
                    let centre = *origin + (cell.as_vec3() + 0.5) * *size;
                    self.cuboid(matrix, centre, Vec3::splat(*size));
                }
            }
        }
    }

    fn collider(&mut self, matrix: Affine3A, collider: &ColliderDef, files: &Files) {
        let matrix = matrix * affine(&collider.offset);
        let geometry = match &collider.shape {
            ColliderShape::Box { size } => BakedGeometry::Box { size: *size },
            ColliderShape::Sphere { radius } => BakedGeometry::Sphere { radius: *radius },
            ColliderShape::Capsule { radius, height } => BakedGeometry::Capsule {
                radius: *radius,
                height: *height,
            },
            ColliderShape::Cylinder { radius, height } => BakedGeometry::Cylinder {
                radius: *radius,
                height: *height,
            },
            ColliderShape::Baked { asset } => {
                for shape in (files.collider)(asset).iter().flat_map(|file| &file.baked) {
                    self.geometry(matrix * affine(&shape.pose), &shape.geometry);
                }
                return;
            }
            ColliderShape::ConvexHull { .. } | ColliderShape::Trimesh { .. } => {
                self.skipped += 1;
                return;
            }
            // flat shapes are not walked on
            ColliderShape::Rect { .. }
            | ColliderShape::Circle { .. }
            | ColliderShape::Capsule2d { .. }
            | ColliderShape::Polygon { .. } => return,
        };
        self.geometry(matrix, &geometry);
    }

    /// Adds what a list of entities gives. `body` is the body the
    /// entities without a parent hang on.
    fn entities(
        &mut self,
        entities: &[EntityDef],
        root: Affine3A,
        body: Option<BodyKind>,
        files: &Files,
        depth: usize,
    ) {
        let known: HashMap<EntityId, usize> = entities
            .iter()
            .enumerate()
            .map(|(index, entity)| (entity.id, index))
            .collect();
        let mut children: HashMap<Option<EntityId>, Vec<usize>> = HashMap::new();
        for (index, entity) in entities.iter().enumerate() {
            // an entity whose parent is gone stands on its own
            let parent = entity.parent.filter(|parent| known.contains_key(parent));
            children.entry(parent).or_default().push(index);
        }
        let mut open: Vec<(usize, Affine3A, Option<BodyKind>)> =
            (children.get(&None).into_iter().flatten())
                .map(|index| (*index, root, body))
                .collect();
        // a loop of parents is never reached from the top, so this ends
        while let Some((index, parent, body)) = open.pop() {
            let entity = &entities[index];
            if entity.tags.iter().any(|tag| tag == SKIP_TAG) {
                continue;
            }
            let matrix = parent * affine(&entity.transform);
            let mut body = body;
            let mut walks = false;
            for component in &entity.components {
                match component {
                    ComponentDef::RigidBody(def) => body = Some(def.kind),
                    ComponentDef::CharacterController(_) => walks = true,
                    _ => {}
                }
            }
            // what moves is not part of the ground
            let still = !walks && body.is_none_or(|kind| kind == BodyKind::Static);
            for component in &entity.components {
                match component {
                    ComponentDef::Collider(collider) if still && !collider.sensor => {
                        self.collider(matrix, collider, files);
                    }
                    ComponentDef::NavModifier(modifier) => {
                        let place = Transform::from_matrix(Mat4::from(matrix));
                        match modifier.effect {
                            NavEffect::Block => self.blockers.push((place, modifier.size)),
                            NavEffect::Area(area) => self.areas.push((place, modifier.size, area)),
                        }
                    }
                    ComponentDef::PrefabInstance(instance) if depth < DEPTH => {
                        if let Some(prefab) = (files.prefab)(&instance.prefab) {
                            let inner = with_overrides(prefab, instance);
                            self.entities(&inner, matrix, body, files, depth + 1);
                        }
                    }
                    _ => {}
                }
            }
            for child in children.get(&Some(entity.id)).into_iter().flatten() {
                open.push((*child, matrix, body));
            }
        }
    }

    /// How many cells the bake cuts the world into.
    pub fn cells(&self) -> u64 {
        let Some(first) = self.vertices.first() else {
            return 0;
        };
        let (min, max) = (self.vertices.iter()).fold((*first, *first), |(min, max), vertex| {
            (min.min(*vertex), max.max(*vertex))
        });
        let size = (max - min) / self.settings.cell_size.max(0.01);
        (size.x.ceil().max(1.0) as u64) * (size.z.ceil().max(1.0) as u64)
    }
}

/// The files entities point at.
struct Files<'a> {
    prefab: &'a dyn Fn(&AssetRef) -> Option<&'a [EntityDef]>,
    collider: &'a dyn Fn(&AssetRef) -> Option<&'a ColliderAssetDef>,
}

fn affine(def: &mge_format::TransformDef) -> Affine3A {
    Affine3A::from_scale_rotation_translation(def.scale, def.rotation, def.translation)
}

/// Gathers what the bake of a map needs. Runs on the main thread.
pub fn collect(project: &Project, map: &MapDoc) -> NavInput {
    let mut input = NavInput {
        settings: map.def.nav.clone(),
        ..default()
    };
    // these say nothing about the world
    input.settings.enabled = false;
    input.settings.mesh = None;
    input.settings.baked_from = 0;

    let field = &map.field;
    let samples = field.samples();
    let step = field.cell_size();
    for (coord, tile) in field.tiles() {
        let origin = field.origin(coord);
        let vertices: Vec<Vec3> = (0..samples * samples)
            .map(|index| {
                let (x, z) = (index % samples, index / samples);
                let height = tile.heights.get(index as usize).copied().unwrap_or(0.0);
                Vec3::new(
                    origin.x + x as f32 * step,
                    height,
                    origin.y + z as f32 * step,
                )
            })
            .collect();
        let cells = samples - 1;
        let triangles = (0..cells * cells)
            .filter(|cell| !tile.is_hole(*cell as usize))
            .flat_map(|cell| {
                let corner = (cell % cells + cell / cells * samples) as u32;
                let (right, below) = (corner + 1, corner + samples as u32);
                // the diagonal runs like in the mesh and the collider
                [[corner, below, right], [right, below, below + 1]]
            });
        input.mesh(Affine3A::IDENTITY, &vertices, triangles);
    }

    let files = Files {
        prefab: &|path| {
            (project.prefabs.iter())
                .find(|doc| doc.path == *path)
                .map(|doc| doc.def.entities.as_slice())
        },
        collider: &|path| {
            (project.colliders.iter())
                .find(|doc| doc.path == *path)
                .map(|doc| &doc.def)
        },
    };
    input.entities(&map.def.entities, Affine3A::IDENTITY, None, &files, 0);
    input
}

/// A number that changes when the bake would give another mesh.
pub fn hash(input: &NavInput) -> u64 {
    struct Fnv(u64);
    impl Fnv {
        fn word(&mut self, word: u32) {
            for byte in word.to_le_bytes() {
                self.0 = (self.0 ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        fn float(&mut self, value: f32) {
            // -0 and 0 are the same place
            self.word(if value == 0.0 { 0 } else { value.to_bits() });
        }
        fn vec(&mut self, value: Vec3) {
            value
                .to_array()
                .into_iter()
                .for_each(|value| self.float(value));
        }
        fn place(&mut self, place: &Transform, size: Vec3) {
            self.vec(place.translation);
            place
                .rotation
                .to_array()
                .into_iter()
                .for_each(|value| self.float(value));
            self.vec(place.scale);
            self.vec(size);
        }
    }
    let mut fnv = Fnv(0xcbf2_9ce4_8422_2325);
    fnv.word(input.vertices.len() as u32);
    input.vertices.iter().for_each(|vertex| fnv.vec(*vertex));
    input.indices.iter().for_each(|index| fnv.word(*index));
    fnv.word(input.blockers.len() as u32);
    input
        .blockers
        .iter()
        .for_each(|(place, size)| fnv.place(place, *size));
    fnv.word(input.areas.len() as u32);
    for (place, size, area) in &input.areas {
        fnv.place(place, *size);
        fnv.word(*area as u32);
    }
    let settings = &input.settings;
    for value in [
        settings.agent_radius,
        settings.agent_height,
        settings.max_slope,
        settings.step_height,
        settings.cell_size,
    ] {
        fnv.float(value);
    }
    fnv.word(settings.areas.len() as u32);
    settings.areas.iter().for_each(|area| fnv.float(area.cost));
    // 0 means "never baked"
    fnv.0.max(1)
}

/// The ground a box covers, seen from above, and how high it reaches.
fn volume(place: &Transform, size: Vec3, area: AreaType) -> ConvexVolume {
    let half = size * 0.5;
    let corners: Vec<Vec3> = (0..8)
        .map(|bits: u32| {
            let sign = |bit: u32| if bits & bit == 0 { -1.0 } else { 1.0 };
            place.transform_point(half * Vec3::new(sign(1), sign(2), sign(4)))
        })
        .collect();
    let (low, high) = (corners.iter()).fold((f32::MAX, f32::MIN), |(low, high), corner| {
        (low.min(corner.y), high.max(corner.y))
    });
    // the outline around the corners, wrapped like a gift
    let mut points: Vec<Vec2> = corners
        .iter()
        .map(|corner| Vec2::new(corner.x, corner.z))
        .collect();
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup_by(|a, b| a.distance_squared(*b) < 1e-10);
    let mut outline: Vec<Vec2> = Vec::new();
    for pass in [points.clone(), points.iter().rev().copied().collect()] {
        let start = outline.len();
        for point in pass {
            while outline.len() >= start + 2 {
                let (a, b) = (outline[outline.len() - 2], outline[outline.len() - 1]);
                if (b - a).perp_dot(point - b) > 0.0 {
                    break;
                }
                outline.pop();
            }
            outline.push(point);
        }
        outline.pop();
    }
    ConvexVolume {
        vertices: outline,
        min_y: low,
        max_y: high,
        area,
    }
}

/// Turns what was gathered into a navigation mesh. Takes a while, run
/// it off the main thread.
pub fn bake(
    input: &NavInput,
    progress: &Progress,
    cancel: &AtomicBool,
) -> Result<NavMeshDef, String> {
    let settings = &input.settings;
    let stop = |share: f32| {
        progress.set(share);
        match cancel.load(Ordering::Relaxed) {
            true => Err("cancelled".to_string()),
            false => Ok(()),
        }
    };
    stop(0.0)?;
    if input.indices.is_empty() {
        return Err(
            "there is nothing to walk on: the map has no terrain and no static colliders".into(),
        );
    }
    if input.cells() > TOO_MANY_CELLS {
        return Err("the map is too large for this cell size, make the cells larger".into());
    }
    let cell_size = settings.cell_size.max(0.01);
    let cell_height = cell_size * 0.5;
    let height = (settings.agent_height / cell_height).ceil().max(1.0) as u16;
    let climb = (settings.step_height / cell_height).floor().max(0.0) as u16;
    let radius = (settings.agent_radius / cell_size).ceil().max(0.0) as u16;

    let mut soup = TriMesh {
        vertices: input
            .vertices
            .iter()
            .map(|vertex| Vec3A::from(*vertex))
            .collect(),
        indices: (input.indices.chunks_exact(3))
            .map(|triangle| UVec3::new(triangle[0], triangle[1], triangle[2]))
            .collect(),
        area_types: vec![AreaType::NOT_WALKABLE; input.indices.len() / 3],
    };
    soup.mark_walkable_triangles(settings.max_slope.clamp(0.0, 89.0).to_radians());
    let mut aabb = soup.compute_aabb().ok_or("there is nothing to walk on")?;
    // room for someone to stand on the highest spot
    aabb.max.y += settings.agent_height + cell_height;
    let failed = |what: &str, error: &dyn std::fmt::Display| {
        format!("the bake failed while {what}: {error}")
    };
    let mut field = HeightfieldBuilder {
        aabb,
        cell_size,
        cell_height,
    }
    .build()
    .map_err(|error| failed("laying out the cells", &error))?;
    field
        .rasterize_triangles(&soup, climb)
        .map_err(|error| failed("filling the cells", &error))?;
    drop(soup);
    stop(0.3)?;
    field.filter_low_hanging_walkable_obstacles(climb);
    field.filter_ledge_spans(height, climb);
    field.filter_walkable_low_height_spans(height);
    let mut compact = field
        .into_compact(height, climb)
        .map_err(|error| failed("finding the ground", &error))?;
    stop(0.45)?;
    // blocked ground first, so the agent keeps its distance to it too
    for (place, size) in &input.blockers {
        compact.mark_convex_poly_area(&volume(place, *size, AreaType::NOT_WALKABLE));
    }
    compact.erode_walkable_area(radius);
    for (place, size, area) in &input.areas {
        let area = (*area).clamp(1, 254);
        compact.mark_convex_poly_area(&volume(place, *size, AreaType(area)));
    }
    stop(0.55)?;
    compact.build_distance_field();
    compact
        .build_regions(0, 64, 400)
        .map_err(|error| failed("splitting the ground", &error))?;
    stop(0.75)?;
    let edge = (12.0 / cell_size).min(u16::MAX as f32) as u16;
    let contours = compact.build_contours(1.3, edge, BuildContoursFlags::DEFAULT);
    stop(0.85)?;
    let mesh = contours.into_polygon_mesh(6).map_err(|error| match error {
        rerecast::PolygonNavmeshError::TooManyVertices { .. }
        | rerecast::PolygonNavmeshError::TooManyPolygons { .. } => {
            "the map gives more polygons than a mesh holds, make the cells larger".to_string()
        }
        #[allow(unreachable_patterns)]
        error => failed("building the polygons", &error),
    })?;
    stop(0.95)?;

    let low = mesh.aabb.min;
    let mut def = NavMeshDef {
        vertices: (mesh.vertices.iter())
            .map(|vertex| {
                low + Vec3::new(
                    vertex.x as f32 * mesh.cell_size,
                    vertex.y as f32 * mesh.cell_height,
                    vertex.z as f32 * mesh.cell_size,
                )
            })
            .collect(),
        costs: (0..=settings.areas.len())
            .map(|area| settings.cost(area as u8))
            .collect(),
        ..default()
    };
    let most = mesh.max_vertices_per_polygon as usize;
    for (corners, behind) in mesh
        .polygons
        .chunks_exact(most)
        .zip(mesh.polygon_neighbors.chunks_exact(most))
    {
        let count = corners
            .iter()
            .take_while(|corner| **corner != rerecast::PolygonNavmesh::NO_INDEX)
            .count();
        def.polygons.push(
            corners[..count]
                .iter()
                .map(|corner| *corner as u32)
                .collect(),
        );
        let neighbour = |other: &u16| match *other as usize {
            // set bits above the count mark the rim of a tile
            other if other < mesh.polygon_count() => other as u32,
            _ => NO_NEIGHBOUR,
        };
        def.neighbours
            .push(behind[..count].iter().map(neighbour).collect());
    }
    def.areas = (mesh.areas.iter())
        .map(|area| {
            if *area == AreaType::DEFAULT_WALKABLE {
                0
            } else {
                area.0
            }
        })
        .collect();
    if def.polygons.is_empty() {
        return Err(
            "nothing walkable was found, the agent may be too wide or too tall for this map".into(),
        );
    }
    if let Some(problem) = def.problem() {
        return Err(format!("the bake gave a broken mesh: {problem}"));
    }
    progress.set(1.0);
    Ok(def)
}

#[cfg(test)]
mod tests {
    use mge_format::{NavAreaDef, RigidBodyDef, TransformDef};
    use mge_runtime::prelude::NavMesh;

    use super::*;

    const NO_FILES: Files = Files {
        prefab: &|_| None,
        collider: &|_| None,
    };

    /// A floor of 12 by 12 metres around the origin.
    fn floor() -> NavInput {
        let mut input = NavInput::default();
        input.cuboid(
            Affine3A::IDENTITY,
            Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(12.0, 1.0, 12.0),
        );
        input
    }

    fn baked(input: &NavInput) -> NavMeshDef {
        bake(input, &Progress::default(), &AtomicBool::new(false)).unwrap()
    }

    /// Whether someone can stand close to a spot.
    fn walkable(def: &NavMeshDef, spot: Vec3) -> bool {
        NavMesh::new(def.clone()).snap(spot, 0.3).is_some()
    }

    fn entity(id: u64, parent: Option<u64>, at: Vec3, components: Vec<ComponentDef>) -> EntityDef {
        EntityDef {
            id: EntityId(id),
            name: String::new(),
            parent: parent.map(EntityId),
            transform: TransformDef::from_translation(at),
            tags: Vec::new(),
            properties: default(),
            components,
        }
    }

    fn collider(shape: ColliderShape) -> ColliderDef {
        ColliderDef {
            shape,
            offset: default(),
            sensor: false,
            friction: 0.5,
            restitution: 0.0,
            density: 1.0,
            layers: default(),
        }
    }

    fn cube() -> ComponentDef {
        ComponentDef::Collider(collider(ColliderShape::Box { size: Vec3::ONE }))
    }

    fn body(kind: BodyKind) -> ComponentDef {
        ComponentDef::RigidBody(RigidBodyDef { kind, ..default() })
    }

    #[test]
    fn a_flat_floor_becomes_polygons() {
        let def = baked(&floor());
        assert!(!def.polygons.is_empty());
        assert_eq!(def.problem(), None);
        assert!(def.areas.iter().all(|area| *area == 0));
        assert!(walkable(&def, Vec3::ZERO));
        // the mesh lies on the floor, a cell above at most
        assert!(
            def.vertices.iter().all(|vertex| vertex.y.abs() <= 0.25),
            "{:?}",
            def.vertices
        );
    }

    #[test]
    fn an_obstacle_leaves_a_hole() {
        let mut input = floor();
        input.cuboid(
            Affine3A::IDENTITY,
            Vec3::new(0.0, 1.5, 0.0),
            Vec3::new(2.0, 3.0, 2.0),
        );
        let def = baked(&input);
        assert!(!walkable(&def, Vec3::ZERO));
        assert!(walkable(&def, Vec3::new(3.5, 0.0, 0.0)));
        // close to its side there is no room for the agent
        assert!(!walkable(&def, Vec3::new(1.05, 0.0, 0.0)));
    }

    #[test]
    fn the_mesh_keeps_the_agent_radius_from_walls() {
        let mut input = floor();
        // a wall along the right side
        input.cuboid(
            Affine3A::IDENTITY,
            Vec3::new(5.5, 1.5, 0.0),
            Vec3::new(1.0, 3.0, 12.0),
        );
        let def = baked(&input);
        let reach = def
            .vertices
            .iter()
            .map(|vertex| vertex.x)
            .fold(f32::MIN, f32::max);
        let radius = input.settings.agent_radius;
        assert!(
            reach <= 5.0 - radius + input.settings.cell_size,
            "reaches {reach}"
        );
        assert!(
            reach >= 5.0 - radius - 3.0 * input.settings.cell_size,
            "reaches {reach}"
        );
    }

    #[test]
    fn steep_slopes_are_excluded() {
        let ramp = |degrees: f32| {
            let mut input = floor();
            let tilt = Quat::from_rotation_z(degrees.to_radians());
            let matrix = Affine3A::from_rotation_translation(tilt, Vec3::ZERO);
            input.cuboid(matrix, Vec3::new(0.0, -0.25, 0.0), Vec3::new(8.0, 0.5, 4.0));
            baked(&input)
                .vertices
                .iter()
                .map(|vertex| vertex.y)
                .fold(f32::MIN, f32::max)
        };
        assert!(ramp(20.0) > 1.0);
        assert!(ramp(60.0) < 0.5);
    }

    #[test]
    fn a_block_volume_removes_polygons() {
        let mut input = floor();
        assert!(walkable(&baked(&input), Vec3::ZERO));
        let turned = Transform::from_rotation(Quat::from_rotation_y(0.6));
        input.blockers.push((turned, Vec3::new(2.0, 2.0, 2.0)));
        let def = baked(&input);
        assert!(!walkable(&def, Vec3::ZERO));
        assert!(walkable(&def, Vec3::new(3.5, 0.0, 0.0)));
    }

    #[test]
    fn an_area_volume_marks_polygons() {
        let mut input = floor();
        input.settings.areas = vec![NavAreaDef {
            cost: 4.0,
            ..default()
        }];
        input
            .areas
            .push((Transform::IDENTITY, Vec3::new(3.0, 2.0, 3.0), 1));
        let def = baked(&input);
        assert_eq!(def.costs, vec![1.0, 4.0]);
        assert!(def.areas.contains(&1) && def.areas.contains(&0));
    }

    #[test]
    fn neighbours_are_symmetric() {
        let mut input = floor();
        input.cuboid(
            Affine3A::IDENTITY,
            Vec3::new(0.0, 1.5, 0.0),
            Vec3::new(2.0, 3.0, 2.0),
        );
        let def = baked(&input);
        let mut joined = 0;
        for (polygon, behind) in def.neighbours.iter().enumerate() {
            for other in behind.iter().filter(|other| **other != NO_NEIGHBOUR) {
                assert!(def.neighbours[*other as usize].contains(&(polygon as u32)));
                joined += 1;
            }
        }
        assert!(joined > 0);
    }

    #[test]
    fn the_hash_changes_with_the_input() {
        let input = floor();
        let first = hash(&input);
        assert_eq!(first, hash(&input.clone()));
        let mut moved = input.clone();
        moved.vertices[0].y += 0.1;
        assert_ne!(first, hash(&moved));
        let mut wider = input.clone();
        wider.settings.agent_radius += 0.1;
        assert_ne!(first, hash(&wider));
        let mut blocked = input.clone();
        blocked.blockers.push((Transform::IDENTITY, Vec3::ONE));
        assert_ne!(first, hash(&blocked));
        // what the bake itself writes does not count
        let mut again = input.clone();
        again.settings.baked_from = 7;
        again.settings.enabled = true;
        assert_eq!(first, hash(&again));
    }

    #[test]
    fn a_cancelled_bake_stops() {
        let cancel = AtomicBool::new(true);
        assert_eq!(
            bake(&floor(), &Progress::default(), &cancel),
            Err("cancelled".to_string())
        );
        assert!(
            bake(
                &NavInput::default(),
                &Progress::default(),
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }

    #[test]
    fn only_what_stands_still_is_gathered() {
        let entities = vec![
            entity(1, None, Vec3::new(10.0, 0.0, 0.0), vec![cube()]),
            entity(2, Some(1), Vec3::new(0.0, 5.0, 0.0), vec![cube()]),
            entity(3, None, Vec3::ZERO, vec![body(BodyKind::Dynamic), cube()]),
            // hangs on the moving body
            entity(4, Some(3), Vec3::ZERO, vec![cube()]),
            entity(
                5,
                None,
                Vec3::ZERO,
                vec![ComponentDef::Collider(ColliderDef {
                    sensor: true,
                    ..collider(ColliderShape::Box { size: Vec3::ONE })
                })],
            ),
            entity(6, None, Vec3::ZERO, vec![body(BodyKind::Static), cube()]),
        ];
        let mut input = NavInput::default();
        input.entities(&entities, Affine3A::IDENTITY, None, &NO_FILES, 0);
        // three cubes of twelve triangles
        assert_eq!(input.indices.len(), 3 * 12 * 3);
        let highest = input
            .vertices
            .iter()
            .map(|vertex| vertex.y)
            .fold(f32::MIN, f32::max);
        assert_eq!(highest, 5.5);
        assert!(input.vertices.iter().any(|vertex| vertex.x == 10.5));

        let mut tagged = entities.clone();
        tagged[0].tags.push(SKIP_TAG.to_string());
        let mut input = NavInput::default();
        input.entities(&tagged, Affine3A::IDENTITY, None, &NO_FILES, 0);
        assert_eq!(input.indices.len(), 12 * 3);
    }

    #[test]
    fn prefabs_and_modifiers_are_gathered() {
        let inner = vec![entity(1, None, Vec3::new(0.0, 1.0, 0.0), vec![cube()])];
        let instance = mge_format::PrefabInstanceDef {
            prefab: AssetRef("prefabs/hut.prefab".into()),
            overrides: Vec::new(),
        };
        let modifier = mge_format::NavModifierDef {
            size: Vec3::splat(3.0),
            effect: NavEffect::Area(2),
        };
        let entities = vec![
            entity(
                1,
                None,
                Vec3::new(4.0, 0.0, 0.0),
                vec![ComponentDef::PrefabInstance(instance)],
            ),
            entity(
                2,
                None,
                Vec3::new(0.0, 0.0, 7.0),
                vec![ComponentDef::NavModifier(modifier)],
            ),
            entity(
                3,
                None,
                Vec3::ZERO,
                vec![ComponentDef::NavModifier(default())],
            ),
        ];
        let files = Files {
            prefab: &|_| Some(inner.as_slice()),
            collider: &|_| None,
        };
        let mut input = NavInput::default();
        input.entities(&entities, Affine3A::IDENTITY, None, &files, 0);
        assert_eq!(input.indices.len(), 12 * 3);
        let middle = input.vertices.iter().sum::<Vec3>() / input.vertices.len() as f32;
        assert!(middle.distance(Vec3::new(4.0, 1.0, 0.0)) < 1e-4);
        assert_eq!(input.blockers.len(), 1);
        assert_eq!(input.areas.len(), 1);
        assert_eq!(input.areas[0].0.translation, Vec3::new(0.0, 0.0, 7.0));
        assert_eq!(input.areas[0].2, 2);
    }

    #[test]
    fn round_shapes_face_outwards() {
        let mut input = NavInput::default();
        let files = NO_FILES;
        for shape in [
            ColliderShape::Sphere { radius: 1.0 },
            ColliderShape::Capsule {
                radius: 0.5,
                height: 2.0,
            },
            ColliderShape::Cylinder {
                radius: 1.0,
                height: 2.0,
            },
        ] {
            input.collider(Affine3A::IDENTITY, &collider(shape), &files);
        }
        assert!(!input.indices.is_empty());
        for triangle in input.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|corner| input.vertices[triangle[corner] as usize]);
            assert!((b - a).cross(c - a).dot(a + b + c) > 0.0);
        }
        let highest = input
            .vertices
            .iter()
            .map(|vertex| vertex.y)
            .fold(f32::MIN, f32::max);
        assert!((highest - 1.0).abs() < 1e-5);
    }
}
