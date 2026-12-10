//! State of entities placed in a map, saved under their stable id.

use std::collections::BTreeMap;
use std::marker::PhantomData;

use bevy::ecs::component::Mutable;
use bevy::prelude::*;
use mge_runtime::game::MgeIndex;
use mge_runtime::{MapByName, MapInfo, MapReady, MapRoot};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{Section, Sections};

/// Per map, per entity id, what was saved.
type Maps = BTreeMap<String, BTreeMap<String, Value>>;

/// The saved state of `C`. Entities that are gone keep their entry: the
/// designer may have removed one by mistake, nothing is dropped silently.
#[derive(Resource)]
struct Stored<C> {
    maps: Maps,
    marker: PhantomData<fn() -> C>,
}

impl<C> Default for Stored<C> {
    fn default() -> Self {
        Self {
            maps: Maps::new(),
            marker: PhantomData,
        }
    }
}

pub trait SaveEntitiesExt {
    /// Saves the component `C` of map entities in the section `key`, as
    /// `{ "<map>": { "<entity id>": { .. } } }`. A loaded save puts it back
    /// on the entities of the same id, also on maps spawned later.
    fn save_component<C>(&mut self, key: &'static str) -> &mut Self
    where
        C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
    {
        self.save_component_as::<C>(key, None)
    }

    /// As `save_component`, and `Saves::reset(group)` forgets what was saved.
    /// Entities that are spawned keep their component: reset them in a
    /// system reading `AfterReset`, or spawn the map again.
    fn save_component_in<C>(&mut self, key: &'static str, group: &'static str) -> &mut Self
    where
        C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
    {
        self.save_component_as::<C>(key, Some(group))
    }

    #[doc(hidden)]
    fn save_component_as<C>(&mut self, key: &'static str, group: Option<&'static str>) -> &mut Self
    where
        C: Component<Mutability = Mutable> + Serialize + DeserializeOwned;
}

impl SaveEntitiesExt for App {
    fn save_component_as<C>(&mut self, key: &'static str, group: Option<&'static str>) -> &mut Self
    where
        C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
    {
        self.init_resource::<Stored<C>>();
        self.init_resource::<Sections>();
        self.world_mut().resource_mut::<Sections>().add(Section {
            key,
            group,
            take: take::<C>,
            put: put::<C>,
            reset: reset::<C>,
        });
        self.add_observer(|ready: On<MapReady>, mut commands: Commands| {
            let root = ready.entity;
            commands.queue(move |world: &mut World| restore::<C>(world, Some(root)));
        });
        // a map that is left keeps what its entities had for the next save
        // and for when it is spawned again
        self.add_observer(
            |gone: On<Remove<MapInfo>>,
             roots: Query<(&MgeIndex, Option<&MapByName>, Option<&MapRoot>)>,
             components: Query<&C>,
             mut stored: ResMut<Stored<C>>| {
                let Ok((index, by_name, root)) = roots.get(gone.entity) else {
                    return;
                };
                let map = map_name(by_name, root);
                for (id, entity) in &index.0 {
                    let Ok(component) = components.get(*entity) else {
                        continue;
                    };
                    match serde_json::to_value(component) {
                        Ok(value) => {
                            let saved = stored.maps.entry(map.clone()).or_default();
                            saved.insert(id.0.to_string(), value);
                        }
                        Err(error) => warn!(
                            "the state of entity {} in {map} is not saved: {error}",
                            id.0
                        ),
                    }
                }
            },
        );
        self
    }
}

/// The name a map is saved under.
fn name_of(world: &World, root: Entity) -> String {
    map_name(world.get::<MapByName>(root), world.get::<MapRoot>(root))
}

fn map_name(by_name: Option<&MapByName>, root: Option<&MapRoot>) -> String {
    if let Some(name) = by_name {
        return name.0.clone();
    }
    (root.and_then(|map| map.0.path())).map_or_else(|| "map".to_owned(), |path| path.to_string())
}

/// The spawned maps with the entities they know.
fn maps(world: &World, only: Option<Entity>) -> Vec<(String, Vec<(String, Entity)>)> {
    let Some(mut roots) = world.try_query_filtered::<(Entity, &MgeIndex), With<MapInfo>>() else {
        return Vec::new();
    };
    (roots.iter(world))
        .filter(|(root, _)| only.is_none_or(|only| only == *root))
        .map(|(root, index)| {
            let entities = (index.0.iter())
                .map(|(id, entity)| (id.0.to_string(), *entity))
                .collect();
            (name_of(world, root), entities)
        })
        .collect()
}

fn take<C>(world: &World) -> Result<Value, String>
where
    C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
{
    let mut all = world
        .get_resource::<Stored<C>>()
        .map(|stored| stored.maps.clone())
        .unwrap_or_default();
    for (map, entities) in maps(world, None) {
        for (id, entity) in entities {
            let Some(component) = world.get::<C>(entity) else {
                continue;
            };
            let value = serde_json::to_value(component).map_err(|error| error.to_string())?;
            all.entry(map.clone()).or_default().insert(id, value);
        }
    }
    serde_json::to_value(all).map_err(|error| error.to_string())
}

fn put<C>(world: &mut World, value: Value) -> Result<(), String>
where
    C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
{
    let maps: Maps = serde_json::from_value(value).map_err(|error| error.to_string())?;
    world.insert_resource(Stored::<C> {
        maps,
        marker: PhantomData,
    });
    restore::<C>(world, None);
    Ok(())
}

/// Forgets what was saved. Entities that are spawned keep what they have,
/// a new game spawns its maps again.
fn reset<C>(world: &mut World)
where
    C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
{
    world.insert_resource(Stored::<C>::default());
}

/// Gives the entities of the spawned maps what was saved for them.
fn restore<C>(world: &mut World, only: Option<Entity>)
where
    C: Component<Mutability = Mutable> + Serialize + DeserializeOwned,
{
    let mut found = Vec::new();
    {
        let Some(stored) = world.get_resource::<Stored<C>>() else {
            return;
        };
        for (map, entities) in maps(world, only) {
            let Some(saved) = stored.maps.get(&map) else {
                continue;
            };
            for (id, entity) in entities {
                let Some(value) = saved.get(&id) else {
                    continue;
                };
                match serde_json::from_value::<C>(value.clone()) {
                    Ok(component) => found.push((entity, component)),
                    Err(error) => {
                        warn!("the saved state of entity {id} in {map} is unreadable: {error}")
                    }
                }
            }
        }
    }
    for (entity, component) in found {
        if let Ok(mut entity) = world.get_entity_mut(entity) {
            entity.insert(component);
        }
    }
}
