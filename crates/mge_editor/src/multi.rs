//! Editing several entities at once: the inspector shows what all of them share, and
//! what changed there goes into each of them, field by field.

use std::mem::Discriminant;

use mge_format::{ComponentDef, EntityDef};
use serde_json::{Map, Value};

use crate::ops::merge_patch;

/// What a component is matched by between entities: its kind, and the name of a
/// component of the game.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key(Discriminant<ComponentDef>, Option<String>, usize);

/// The keys of the components of an entity, the n-th one of a kind counts apart.
fn keys(entity: &EntityDef) -> Vec<Key> {
    let mut keys: Vec<Key> = Vec::new();
    for component in &entity.components {
        let kind = std::mem::discriminant(component);
        let name = match component {
            ComponentDef::Game(game) => Some(game.name.clone()),
            _ => None,
        };
        let nth = (keys.iter())
            .filter(|key| key.0 == kind && key.1 == name)
            .count();
        keys.push(Key(kind, name, nth));
    }
    keys
}

/// `first` with only the components every one of `others` has as well.
pub fn shared(first: &EntityDef, others: &[&EntityDef]) -> EntityDef {
    let mut shared = first.clone();
    let all: Vec<Vec<Key>> = others.iter().map(|other| keys(other)).collect();
    let mut kept = (keys(first).into_iter()).map(|key| all.iter().all(|keys| keys.contains(&key)));
    shared.components.retain(|_| kept.next().unwrap_or(false));
    shared
}

/// The merge patch that turns `before` into `after`, `None` when they are equal.
pub fn diff(before: &Value, after: &Value) -> Option<Value> {
    if before == after {
        return None;
    }
    // vectors change in the axis that was dragged, the others stay each entity's own
    if let (Value::Array(old), Value::Array(new)) = (before, after)
        && old.len() == new.len()
    {
        let changed = (old.iter().zip(new).enumerate())
            .filter(|(_, (old, new))| old != new)
            .map(|(index, (_, new))| (format!("{INDEX}{index}"), new.clone()));
        return Some(Value::Object(changed.collect()));
    }
    let (Value::Object(before), Value::Object(after)) = (before, after) else {
        return Some(after.clone());
    };
    let mut patch = Map::new();
    for (key, value) in after {
        match before.get(key) {
            // a rotation is one thing, not four numbers
            Some(old) if key == "rotation" => {
                if old != value {
                    patch.insert(key.clone(), value.clone());
                }
            }
            Some(old) => {
                if let Some(change) = diff(old, value) {
                    patch.insert(key.clone(), change);
                }
            }
            None => {
                patch.insert(key.clone(), value.clone());
            }
        }
    }
    for key in before.keys() {
        if !after.contains_key(key) {
            patch.insert(key.clone(), Value::Null);
        }
    }
    Some(Value::Object(patch))
}

/// Keys of a patch that name a place in a list.
const INDEX: &str = "#";

/// A merge patch from `diff` applied to `target`, places in lists as well.
pub fn apply(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Array(list), Value::Object(places))
            if places.keys().all(|key| key.starts_with(INDEX)) =>
        {
            for (key, value) in places {
                let place = key[INDEX.len()..].parse::<usize>().ok();
                if let Some(item) = place.and_then(|place| list.get_mut(place)) {
                    apply(item, value);
                }
            }
        }
        (Value::Object(fields), Value::Object(patch)) => {
            for (key, value) in patch {
                if value.is_null() {
                    fields.remove(key);
                } else {
                    apply(fields.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (target, patch) => merge_patch(target, patch),
    }
}

/// Fields of an entity that are not spread, every entity keeps its own.
const OWN: [&str; 5] = ["id", "name", "parent", "tags", "components"];

/// `target` with what changed from `before` to `after` of the shared copy.
/// Answers `None` when nothing of it applies to `target`.
pub fn spread(before: &EntityDef, after: &EntityDef, target: &EntityDef) -> Option<EntityDef> {
    let json = |entity: &EntityDef| serde_json::to_value(entity).ok();
    let (old, new, mut value) = (json(before)?, json(after)?, json(target)?);
    if let Some(Value::Object(mut patch)) = diff(&old, &new) {
        for own in OWN {
            patch.remove(own);
        }
        apply(&mut value, &Value::Object(patch));
    }
    let mut result: EntityDef = serde_json::from_value(value).ok()?;

    let (old_keys, new_keys) = (keys(before), keys(after));
    let mut target_keys = keys(&result);
    // changed components go into the same one of the target
    for (index, key) in new_keys.iter().enumerate() {
        let Some(at) = old_keys.iter().position(|old| old == key) else {
            continue;
        };
        let (old, new) = (&before.components[at], &after.components[index]);
        if old == new {
            continue;
        }
        let Some(place) = target_keys.iter().position(|own| own == key) else {
            continue;
        };
        let changed = (serde_json::to_value(old).ok())
            .zip(serde_json::to_value(new).ok())
            .and_then(|(old, new)| diff(&old, &new));
        let Some(patch) = changed else { continue };
        let mut value = serde_json::to_value(&result.components[place]).ok()?;
        apply(&mut value, &patch);
        if let Ok(component) = serde_json::from_value(value) {
            result.components[place] = component;
        }
    }
    // removed ones go away, from the last so the places stay right
    let removed: Vec<&Key> = (old_keys.iter())
        .filter(|key| !new_keys.contains(key))
        .collect();
    for place in (0..target_keys.len()).rev() {
        if removed.contains(&&target_keys[place]) {
            result.components.remove(place);
            target_keys.remove(place);
        }
    }
    // added ones come in when the target does not have them yet
    for (index, key) in new_keys.iter().enumerate() {
        if !old_keys.contains(key) && !target_keys.contains(key) {
            result.components.push(after.components[index].clone());
            target_keys.push(key.clone());
        }
    }
    (result != *target).then_some(result)
}

/// The fields whose values differ between the entities, as dotted paths.
pub fn mixed(first: &EntityDef, others: &[&EntityDef]) -> Vec<String> {
    let shared = shared(first, others);
    let mut found = Vec::new();
    let value = |entity: &EntityDef| serde_json::to_value(entity).unwrap_or_default();
    let base = value(&shared);
    for other in others {
        let other_value = value(other);
        if let (Value::Object(base), Value::Object(other_value)) = (&base, &other_value) {
            for field in ["transform", "properties"] {
                if let (Some(a), Some(b)) = (base.get(field), other_value.get(field)) {
                    paths(field, a, b, &mut found);
                }
            }
        }
        let other_keys = keys(other);
        for (index, key) in keys(&shared).iter().enumerate() {
            let Some(at) = other_keys.iter().position(|own| own == key) else {
                continue;
            };
            let a = serde_json::to_value(&shared.components[index]).unwrap_or_default();
            let b = serde_json::to_value(&other.components[at]).unwrap_or_default();
            paths("", &a, &b, &mut found);
        }
    }
    found.sort();
    found.dedup();
    found
}

fn paths(at: &str, a: &Value, b: &Value, found: &mut Vec<String>) {
    if a == b {
        return;
    }
    let join = |key: &str| match at {
        "" => key.to_owned(),
        at => format!("{at}.{key}"),
    };
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (key, value) in a {
                match b.get(key) {
                    Some(other) => paths(&join(key), value, other, found),
                    None => found.push(join(key)),
                }
            }
        }
        _ => found.push(at.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::Vec3;
    use mge_format::{CameraDef, EntityId, LightDef, LightKind};

    fn light(intensity: f32, range: f32) -> ComponentDef {
        ComponentDef::Light(LightDef {
            kind: LightKind::Point { intensity, range },
            color: Default::default(),
            shadows: false,
        })
    }

    fn point(entity: &EntityDef) -> (f32, f32) {
        match &entity.components[0] {
            ComponentDef::Light(LightDef {
                kind: LightKind::Point { intensity, range },
                ..
            }) => (*intensity, *range),
            other => panic!("{other:?}"),
        }
    }

    fn lamp(id: u64, x: f32, intensity: f32) -> EntityDef {
        let mut entity = EntityDef::new(EntityId(id), format!("lamp {id}"));
        entity.transform.translation = Vec3::new(x, 1.0, 0.0);
        entity.components.push(light(intensity, 10.0));
        entity
    }

    #[test]
    fn only_what_changed_is_spread() {
        let (a, b) = (lamp(1, 0.0, 100.0), lamp(2, 5.0, 300.0));
        let before = shared(&a, &[&b]);
        let mut after = before.clone();
        after.transform.translation.y = 4.0;
        after.name = "renamed".into();
        let b = spread(&before, &after, &b).unwrap();
        // x and the intensity stay its own, y is the new one
        assert_eq!(b.transform.translation, Vec3::new(5.0, 4.0, 0.0));
        assert_eq!(b.name, "lamp 2");
        assert_eq!(point(&b).0, 300.0);
    }

    #[test]
    fn a_changed_field_of_a_component_goes_into_all() {
        let (a, b) = (lamp(1, 0.0, 100.0), lamp(2, 5.0, 300.0));
        let before = shared(&a, &[&b]);
        let mut after = before.clone();
        after.components[0] = light(100.0, 42.0);
        let b = spread(&before, &after, &b).unwrap();
        assert_eq!(point(&b), (300.0, 42.0));
        assert_eq!(b.transform.translation.x, 5.0);
    }

    #[test]
    fn components_not_all_have_are_left_out_and_kept() {
        let a = lamp(1, 0.0, 100.0);
        let mut b = EntityDef::new(EntityId(2), "empty");
        b.components
            .push(ComponentDef::Camera(CameraDef::Perspective { fov_y: 1.0 }));
        let before = shared(&a, &[&b]);
        assert!(before.components.is_empty());
        let mut after = before.clone();
        after.components.push(light(1.0, 1.0));
        let b = spread(&before, &after, &b).unwrap();
        assert_eq!(b.components.len(), 2);
        // a has a light already, adding one does nothing to it
        assert!(spread(&before, &after, &a).is_none());
        // removing it from the shared copy takes it from both
        let both = shared(&a, &[&b]);
        assert_eq!(both.components.len(), 1);
        let mut none = both.clone();
        none.components.clear();
        assert!(spread(&both, &none, &a).unwrap().components.is_empty());
        assert_eq!(spread(&both, &none, &b).unwrap().components.len(), 1);
    }

    #[test]
    fn differing_fields_are_named() {
        let (a, b) = (lamp(1, 0.0, 100.0), lamp(2, 5.0, 100.0));
        assert_eq!(mixed(&a, &[&b]), vec!["transform.translation".to_owned()]);
        let c = lamp(3, 0.0, 50.0);
        assert_eq!(
            mixed(&a, &[&c]),
            vec!["Light.kind.Point.intensity".to_owned()]
        );
    }
}
