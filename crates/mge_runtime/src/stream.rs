//! Scenery of big maps that comes and goes with the cameras.

use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use mge_format::{
    BodyKind, ComponentDef, EntityDef, EntityId, LightKind, MapDef, MapKind, StreamingDef,
};

/// Scenery is spawned around entities with this instead of around the cameras.
#[derive(Component, Debug, Default, Clone, Copy, Reflect)]
#[reflect(Component)]
pub struct StreamAnchor;

/// What of a map is always there and what comes and goes.
#[derive(Debug, Clone)]
pub struct StreamPlan {
    pub def: StreamingDef,
    /// Maps in 2d lie in xy, others in xz.
    flat_xy: bool,
    /// Entities the game may look for or that act on their own.
    pub always: Vec<EntityDef>,
    /// Scenery by the square its topmost entity stands in.
    pub cells: HashMap<IVec2, Vec<EntityDef>>,
    /// Every entity in `cells`.
    pub streamed: HashSet<EntityId>,
}

impl StreamPlan {
    /// None if the map does not stream.
    pub fn of(map: &MapDef) -> Option<Self> {
        let def = map.settings.streaming?;
        let def = StreamingDef {
            radius: def.radius.max(1.0),
            margin: def.margin.max(0.0),
            cell: def.cell.max(1.0),
        };
        let mut plan = Self {
            def,
            flat_xy: map.kind == MapKind::D2,
            always: Vec::new(),
            cells: HashMap::default(),
            streamed: HashSet::default(),
        };
        // the topmost entity of each one
        let parents: HashMap<EntityId, Option<EntityId>> = map
            .entities
            .iter()
            .map(|def| (def.id, def.parent))
            .collect();
        let top = |mut id: EntityId| {
            // a loop of parents ends after as many steps as there are entities
            for _ in 0..parents.len() {
                match parents.get(&id).copied().flatten() {
                    Some(parent) if parents.contains_key(&parent) => id = parent,
                    _ => break,
                }
            }
            id
        };
        let mut referred = HashSet::new();
        for def in &map.entities {
            def.clone().visit_entities(&mut |id| {
                referred.extend(*id);
            });
        }
        let mut fixed: HashSet<EntityId> = HashSet::default();
        for def in &map.entities {
            if !is_scenery(def) || referred.contains(&def.id) {
                fixed.insert(top(def.id));
            }
        }
        let places: HashMap<EntityId, Vec3> = (map.entities.iter())
            .map(|def| (def.id, def.transform.translation))
            .collect();
        for def in &map.entities {
            let top = top(def.id);
            if fixed.contains(&top) {
                plan.always.push(def.clone());
                continue;
            }
            let cell = (plan.flat(places[&top]) / plan.def.cell).floor().as_ivec2();
            plan.cells.entry(cell).or_default().push(def.clone());
            plan.streamed.insert(def.id);
        }
        Some(plan)
    }

    /// A point of the map on the plane the squares lie in.
    pub fn flat(&self, point: Vec3) -> Vec2 {
        if self.flat_xy { point.xy() } else { point.xz() }
    }

    /// From a square to the closest of `points`.
    pub fn distance(&self, cell: IVec2, points: &[Vec2]) -> f32 {
        let low = cell.as_vec2() * self.def.cell;
        let high = low + Vec2::splat(self.def.cell);
        points
            .iter()
            .map(|point| point.distance(point.clamp(low, high)))
            .fold(f32::INFINITY, f32::min)
    }
}

/// Things that are only seen or stood on, a game does not miss them while they are away.
fn is_scenery(def: &EntityDef) -> bool {
    def.tags.is_empty()
        && def.properties.is_empty()
        && def.components.iter().all(|component| match component {
            ComponentDef::Model(_)
            | ComponentDef::Mesh(_)
            | ComponentDef::Sprite(_)
            | ComponentDef::Collider(_)
            | ComponentDef::Lod(_)
            | ComponentDef::Decal(_)
            | ComponentDef::ReflectionProbe(_)
            | ComponentDef::ParticleEmitter(_) => true,
            // the sun lights all of the map
            ComponentDef::Light(light) => !matches!(light.kind, LightKind::Directional { .. }),
            ComponentDef::RigidBody(body) => body.kind == BodyKind::Static,
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mge_format::{LightDef, MapSettings};

    fn entity(id: u64, parent: Option<u64>, x: f32) -> EntityDef {
        // an empty entity is scenery too
        let mut def = EntityDef::new(EntityId(id), format!("entity {id}"));
        def.parent = parent.map(EntityId);
        def.transform.translation = Vec3::new(x, 0.0, 0.0);
        def
    }

    fn map(entities: Vec<EntityDef>) -> MapDef {
        MapDef {
            settings: MapSettings {
                streaming: Some(StreamingDef {
                    radius: 100.0,
                    margin: 10.0,
                    cell: 50.0,
                }),
                ..Default::default()
            },
            entities,
            ..Default::default()
        }
    }

    #[test]
    fn a_map_without_streaming_has_no_plan() {
        let mut map = map(vec![entity(1, None, 0.0)]);
        map.settings.streaming = None;
        assert!(StreamPlan::of(&map).is_none());
    }

    #[test]
    fn scenery_goes_into_the_square_of_its_topmost_entity() {
        let plan = StreamPlan::of(&map(vec![
            entity(1, None, 10.0),
            // far from its parent in its own numbers, it still goes with it
            entity(2, Some(1), 400.0),
            entity(3, None, 120.0),
        ]))
        .unwrap();
        assert!(plan.always.is_empty());
        assert_eq!(plan.cells[&IVec2::new(0, 0)].len(), 2);
        assert_eq!(plan.cells[&IVec2::new(2, 0)].len(), 1);
        assert_eq!(plan.streamed.len(), 3);
    }

    #[test]
    fn what_a_game_may_look_for_is_always_there() {
        let mut tagged = entity(1, None, 0.0);
        tagged.tags.push("goal".into());
        // a child that is not scenery keeps its whole family
        let mut sun = entity(3, Some(2), 0.0);
        sun.components = vec![ComponentDef::Light(LightDef {
            kind: LightKind::Directional { illuminance: 1.0 },
            color: Default::default(),
            shadows: false,
        })];
        // someone follows this one
        let mut camera = entity(5, None, 0.0);
        camera.components = vec![ComponentDef::FollowCamera(mge_format::FollowCameraDef {
            target: Some(EntityId(4)),
            ..Default::default()
        })];
        let plan = StreamPlan::of(&map(vec![
            tagged,
            entity(2, None, 0.0),
            sun,
            entity(4, None, 0.0),
            camera,
            entity(6, None, 0.0),
        ]))
        .unwrap();
        let always: Vec<u64> = plan.always.iter().map(|def| def.id.0).collect();
        assert_eq!(always, [1, 2, 3, 4, 5]);
        assert_eq!(plan.streamed.len(), 1);
    }

    #[test]
    fn a_square_is_as_far_as_its_closest_edge() {
        let plan = StreamPlan::of(&map(Vec::new())).unwrap();
        let points = [Vec2::new(25.0, 25.0), Vec2::new(-500.0, 0.0)];
        assert_eq!(plan.distance(IVec2::new(0, 0), &points), 0.0);
        assert_eq!(plan.distance(IVec2::new(2, 0), &points), 75.0);
    }
}
