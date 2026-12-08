//! Questions to the physics: what a ray or a moving shape hits and what lies
//! in a volume.

use avian3d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// What a question looks at.
#[derive(Debug, Clone, PartialEq)]
pub struct CastFilter {
    /// The collision layers that count, a bit each in the order of the project.
    pub layers: u32,
    /// Bodies and colliders that are looked through, the one who asks for example.
    pub ignore: Vec<Entity>,
    /// Sensors are looked through unless this is set.
    pub sensors: bool,
}

impl Default for CastFilter {
    fn default() -> Self {
        Self {
            layers: u32::MAX,
            ignore: Vec::new(),
            sensors: false,
        }
    }
}

impl CastFilter {
    /// Everything but `entity`, a body or a collider.
    pub fn ignoring(entity: Entity) -> Self {
        Self {
            ignore: vec![entity],
            ..default()
        }
    }

    pub fn with_layers(mut self, layers: u32) -> Self {
        self.layers = layers;
        self
    }

    pub fn with_sensors(mut self) -> Self {
        self.sensors = true;
        self
    }
}

/// Where a ray or a shape met something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub collider: Entity,
    /// The body the collider belongs to, the collider itself without one.
    pub body: Entity,
    /// On the surface that was hit.
    pub point: Vec3,
    /// Away from the surface that was hit.
    pub normal: Vec3,
    /// How far the ray or the shape got.
    pub distance: f32,
}

/// Asks the physics of the scene. Needs the physics plugins of avian.
///
/// What was spawned or moved is seen after the next step of the physics.
#[derive(SystemParam)]
pub struct Casts<'w, 's> {
    query: SpatialQuery<'w, 's>,
    holders: Query<'w, 's, &'static ColliderOf>,
    sensors: Query<'w, 's, (), With<Sensor>>,
}

impl Casts<'_, '_> {
    /// The body a collider belongs to, the collider itself without one.
    pub fn body(&self, collider: Entity) -> Entity {
        (self.holders.get(collider)).map_or(collider, |holder| holder.body)
    }

    fn counts(&self, filter: &CastFilter, collider: Entity) -> bool {
        !filter.ignore.contains(&collider)
            && !filter.ignore.contains(&self.body(collider))
            && (filter.sensors || !self.sensors.contains(collider))
    }

    fn hit(&self, collider: Entity, point: Vec3, normal: Vec3, distance: f32) -> Hit {
        Hit {
            collider,
            body: self.body(collider),
            point,
            normal,
            distance,
        }
    }

    /// The first thing a ray meets within `reach`. A ray that starts inside
    /// something hits it at once.
    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Dir3,
        reach: f32,
        filter: &CastFilter,
    ) -> Option<Hit> {
        let layers = SpatialQueryFilter::from_mask(LayerMask(filter.layers));
        let counts = |collider: Entity| self.counts(filter, collider);
        let hit =
            (self.query).cast_ray_predicate(origin, direction, reach, true, &layers, &counts)?;
        let point = origin + direction * hit.distance;
        Some(self.hit(hit.entity, point, hit.normal, hit.distance))
    }

    /// Everything a ray goes through within `reach`, the nearest first. Each
    /// collider is in it once.
    pub fn raycast_all(
        &self,
        origin: Vec3,
        direction: Dir3,
        reach: f32,
        filter: &CastFilter,
    ) -> Vec<Hit> {
        let layers = SpatialQueryFilter::from_mask(LayerMask(filter.layers));
        let mut hits = Vec::new();
        (self.query).ray_hits_callback(origin, direction, reach, true, &layers, |hit| {
            if self.counts(filter, hit.entity) {
                let point = origin + direction * hit.distance;
                hits.push(self.hit(hit.entity, point, hit.normal, hit.distance));
            }
            true
        });
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        hits
    }

    /// The first thing `shape` meets when it moves by `reach` along `direction`.
    pub fn shapecast(
        &self,
        shape: &Collider,
        origin: Vec3,
        rotation: Quat,
        direction: Dir3,
        reach: f32,
        filter: &CastFilter,
    ) -> Option<Hit> {
        let layers = SpatialQueryFilter::from_mask(LayerMask(filter.layers));
        let config = ShapeCastConfig::from_max_distance(reach);
        let counts = |collider: Entity| self.counts(filter, collider);
        let hit = (self.query).cast_shape_predicate(
            shape, origin, rotation, direction, &config, &layers, &counts,
        )?;
        Some(self.hit(hit.entity, hit.point1, hit.normal1, hit.distance))
    }

    /// A ray with a thickness.
    pub fn spherecast(
        &self,
        origin: Vec3,
        radius: f32,
        direction: Dir3,
        reach: f32,
        filter: &CastFilter,
    ) -> Option<Hit> {
        let shape = Collider::sphere(radius);
        self.shapecast(&shape, origin, Quat::IDENTITY, direction, reach, filter)
    }

    /// The bodies that touch `shape` at a place, each one once.
    pub fn overlap(
        &self,
        shape: &Collider,
        centre: Vec3,
        rotation: Quat,
        filter: &CastFilter,
    ) -> Vec<Entity> {
        let layers = SpatialQueryFilter::from_mask(LayerMask(filter.layers));
        let mut bodies = Vec::new();
        (self.query).shape_intersections_callback(shape, centre, rotation, &layers, |collider| {
            let body = self.body(collider);
            if self.counts(filter, collider) && !bodies.contains(&body) {
                bodies.push(body);
            }
            true
        });
        bodies
    }

    /// The bodies within `radius` of a point.
    pub fn overlap_sphere(&self, centre: Vec3, radius: f32, filter: &CastFilter) -> Vec<Entity> {
        self.overlap(&Collider::sphere(radius), centre, Quat::IDENTITY, filter)
    }

    /// The bodies that touch a box of `size`.
    pub fn overlap_box(
        &self,
        centre: Vec3,
        size: Vec3,
        rotation: Quat,
        filter: &CastFilter,
    ) -> Vec<Entity> {
        let shape = Collider::cuboid(size.x, size.y, size.z);
        self.overlap(&shape, centre, rotation, filter)
    }
}
