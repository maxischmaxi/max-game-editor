use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_runtime::format::EntityId;
use mge_runtime::game::MgeIndex;
use mge_runtime::{MapByName, MapInfo, MapReady, MgeEntity};
use mge_save::entities::SaveEntitiesExt;
use mge_save::file::{Document, slot_file};
use mge_save::{SavePlugin, Saves};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Component, Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Level(u32);

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mge_save_ent_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

/// A map as the runtime leaves it, with one entity per id.
fn map(app: &mut App, name: &str, ids: &[u64]) -> (Entity, Vec<Entity>) {
    let root = app
        .world_mut()
        .spawn((
            MapByName(name.to_owned()),
            MapInfo {
                kind: default(),
                settings: default(),
            },
        ))
        .id();
    let mut index = HashMap::default();
    let mut entities = Vec::new();
    for id in ids {
        let id = EntityId(*id);
        let entity = app
            .world_mut()
            .spawn((MgeEntity { id }, ChildOf(root)))
            .id();
        index.insert(id, entity);
        entities.push(entity);
    }
    app.world_mut().entity_mut(root).insert(MgeIndex(index));
    app.world_mut().trigger(MapReady { entity: root });
    app.world_mut().flush();
    (root, entities)
}

fn settle(app: &mut App) {
    for _ in 0..2000 {
        app.update();
        let busy = (app.world_mut())
            .run_system_once(|saves: Saves| saves.busy())
            .unwrap();
        if !busy {
            app.update();
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the save never finished");
}

#[test]
fn entity_state_returns_to_the_same_id() {
    let folder = folder("ids");
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        SavePlugin {
            game: "test-game".into(),
            autosave: 0.0,
            folder: Some(folder.clone()),
            ..Default::default()
        },
    ))
    .save_component::<Level>("levels");
    let (root, entities) = map(&mut app, "farm", &[10, 11, 12]);
    app.world_mut().entity_mut(entities[0]).insert(Level(3));
    app.world_mut().entity_mut(entities[2]).insert(Level(8));
    (app.world_mut())
        .run_system_once(|mut saves: Saves| saves.save_to("main"))
        .unwrap();
    settle(&mut app);
    let bytes = fs::read(slot_file(&folder, "main")).unwrap();
    let document = Document::from_bytes(&bytes, "test-game", 1).unwrap();
    assert_eq!(
        document.sections["levels"],
        json!({ "farm": { "10": 3, "12": 8 } })
    );

    // the map comes back without the entity 12 and with other entities behind the ids
    app.world_mut().entity_mut(root).despawn();
    (app.world_mut())
        .run_system_once(|mut saves: Saves| saves.load("main"))
        .unwrap();
    settle(&mut app);
    let (_, entities) = map(&mut app, "farm", &[11, 10]);
    assert_eq!(app.world().get::<Level>(entities[1]), Some(&Level(3)));
    assert_eq!(app.world().get::<Level>(entities[0]), None);

    // a map that is there when the save arrives gets its state as well
    app.world_mut().entity_mut(entities[1]).insert(Level(1));
    (app.world_mut())
        .run_system_once(|mut saves: Saves| saves.load("main"))
        .unwrap();
    settle(&mut app);
    assert_eq!(app.world().get::<Level>(entities[1]), Some(&Level(3)));

    // what belongs to an entity that is gone is kept
    app.world_mut().entity_mut(entities[1]).insert(Level(4));
    (app.world_mut())
        .run_system_once(|mut saves: Saves| saves.save())
        .unwrap();
    settle(&mut app);
    let bytes = fs::read(slot_file(&folder, "main")).unwrap();
    let document = Document::from_bytes(&bytes, "test-game", 1).unwrap();
    assert_eq!(
        document.sections["levels"],
        json!({ "farm": { "10": 4, "12": 8 } })
    );
}

#[test]
fn a_map_that_is_left_keeps_its_state() {
    let folder = folder("left");
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        SavePlugin {
            game: "test-game".into(),
            autosave: 0.0,
            folder: Some(folder.clone()),
            ..Default::default()
        },
    ))
    .save_component::<Level>("levels");
    let (root, entities) = map(&mut app, "farm", &[10]);
    app.world_mut().entity_mut(entities[0]).insert(Level(2));
    (app.world_mut())
        .run_system_once(|mut saves: Saves| saves.save_to("main"))
        .unwrap();
    settle(&mut app);

    // changed after the save, then the map is left
    app.world_mut().entity_mut(entities[0]).insert(Level(5));
    app.world_mut().entity_mut(root).despawn();
    app.update();
    let (_, entities) = map(&mut app, "farm", &[10]);
    assert_eq!(app.world().get::<Level>(entities[0]), Some(&Level(5)));

    app.world_mut().entity_mut(entities[0]).insert(Level(6));
    let root = (app.world_mut().query_filtered::<Entity, With<MapInfo>>())
        .single(app.world())
        .unwrap();
    app.world_mut().entity_mut(root).despawn();
    (app.world_mut())
        .run_system_once(|mut saves: Saves| saves.save())
        .unwrap();
    settle(&mut app);
    let bytes = fs::read(slot_file(&folder, "main")).unwrap();
    let document = Document::from_bytes(&bytes, "test-game", 1).unwrap();
    assert_eq!(document.sections["levels"], json!({ "farm": { "10": 6 } }));
}
