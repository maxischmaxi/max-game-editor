use mge_format::*;

#[test]
fn document_references_switch_to_binary() {
    assert_eq!(
        AssetRef::new("maps/a.map.ron").to_binary().as_str(),
        "maps/a.map.bin"
    );
    assert_eq!(
        AssetRef::new("x.world.ron").to_binary().as_str(),
        "x.world.bin"
    );
    assert_eq!(
        AssetRef::new("m/w.mat.bin").to_binary().as_str(),
        "m/w.mat.bin"
    );
    // raw files are left alone, also ron files that are no documents
    for raw in [
        "assets/a.png",
        "assets/data.ron",
        "assets/format.ron",
        "assets/x.wesl",
    ] {
        assert!(!AssetRef::new(raw).is_document());
        assert_eq!(AssetRef::new(raw).to_binary().as_str(), raw);
    }
}

#[test]
fn visits_nested_references() {
    let mut entity = EntityDef::new(EntityId(1), "e");
    entity.properties.insert(
        "icon".into(),
        PropertyValue::Asset(AssetRef::new("assets/icon.png")),
    );
    entity
        .components
        .push(ComponentDef::PrefabInstance(PrefabInstanceDef {
            prefab: AssetRef::new("prefabs/car.prefab.ron"),
            overrides: vec![PrefabOverride {
                path: Vec::new(),
                target: EntityId(2),
                patch: OverridePatch::Component(ComponentDef::Model(ModelDef {
                    source: AssetRef::new("assets/car.glb"),
                    scene: 0,
                })),
            }],
        }));
    let mut map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    let refs: Vec<_> = map.refs().into_iter().map(|r| r.0).collect();
    assert_eq!(
        refs,
        [
            "assets/icon.png",
            "prefabs/car.prefab.ron",
            "assets/car.glb"
        ]
    );

    map.visit_refs(&mut |reference| *reference = reference.to_binary());
    assert_eq!(map.refs()[1].as_str(), "prefabs/car.prefab.bin");
}

/// A component with every kind of nesting: an asset and an entity at the top,
/// in a list and in a struct inside a list.
fn nested() -> GameComponentDef {
    let asset = |path: &str| PropertyValue::Asset(AssetRef::new(path));
    let entity = |id| PropertyValue::Entity(Some(EntityId(id)));
    let step = PropertyValue::Struct(
        [
            ("icon".to_owned(), asset("assets/step.png")),
            ("gate".to_owned(), entity(4)),
        ]
        .into(),
    );
    GameComponentDef {
        name: "Generator".into(),
        fields: [
            ("icon".to_owned(), asset("assets/coin.png")),
            ("rate".to_owned(), PropertyValue::Float(1.5)),
            ("size".to_owned(), PropertyValue::Vec2(bevy_math::Vec2::ONE)),
            ("tier".to_owned(), PropertyValue::Enum("Gold".into())),
            ("target".to_owned(), entity(2)),
            ("unset".to_owned(), PropertyValue::Entity(None)),
            (
                "sounds".to_owned(),
                PropertyValue::List(vec![asset("assets/a.ogg"), asset("assets/b.ogg")]),
            ),
            (
                "others".to_owned(),
                PropertyValue::List(vec![entity(3), step]),
            ),
        ]
        .into(),
    }
}

#[test]
fn game_components_round_trip() {
    let mut entity = EntityDef::new(EntityId(1), "e");
    entity.components.push(ComponentDef::Game(nested()));
    let map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    assert_eq!(MapDef::from_ron(&map.to_ron().unwrap()).unwrap(), map);
    assert_eq!(MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap(), map);
}

#[test]
fn nested_values_report_their_assets() {
    let mut entity = EntityDef::new(EntityId(1), "e");
    entity.components.push(ComponentDef::Game(nested()));
    entity.properties.insert(
        "drops".into(),
        PropertyValue::List(vec![PropertyValue::Asset(AssetRef::new("assets/gem.glb"))]),
    );
    let mut refs: Vec<_> = entity.refs().into_iter().map(|r| r.0).collect();
    refs.sort();
    assert_eq!(
        refs,
        [
            "assets/a.ogg",
            "assets/b.ogg",
            "assets/coin.png",
            "assets/gem.glb",
            "assets/step.png"
        ]
    );
    // a visit can rewrite them where they are
    entity.visit_refs(&mut |r| *r = r.to_binary());
    assert_eq!(entity.refs().len(), 5);
}

#[test]
fn visit_entities_reaches_lists_and_structs() {
    let mut entity = EntityDef::new(EntityId(1), "e");
    entity.parent = Some(EntityId(9));
    entity.components.push(ComponentDef::Game(nested()));
    entity.properties.insert(
        "friends".into(),
        PropertyValue::List(vec![PropertyValue::Entity(Some(EntityId(5)))]),
    );
    let mut seen = Vec::new();
    entity.visit_entities(&mut |id| {
        seen.push(*id);
        if let Some(id) = id {
            id.0 += 10;
        }
    });
    seen.sort();
    let ids = [2, 3, 4, 5].map(|id| Some(EntityId(id)));
    assert_eq!(seen[0], None);
    assert_eq!(seen[1..], ids);
    // the parent is no reference and the visit wrote the new ids
    assert_eq!(entity.parent, Some(EntityId(9)));
    let mut after = Vec::new();
    entity.visit_entities(&mut |id| after.extend(*id));
    after.sort();
    assert_eq!(after, [12, 13, 14, 15].map(EntityId));
}

#[test]
fn markers_round_trip() {
    let mut entity = EntityDef::new(EntityId(1), "start");
    entity.components.push(ComponentDef::Marker(MarkerDef {
        kind: "player_start".into(),
        shape: MarkerShape::Box {
            size: bevy_math::Vec3::new(2.0, 1.0, 4.0),
        },
        color: Rgba::rgb(1.0, 0.0, 0.0),
    }));
    entity
        .components
        .push(ComponentDef::Marker(MarkerDef::default()));
    let map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    assert_eq!(MapDef::from_ron(&map.to_ron().unwrap()).unwrap(), map);
    assert_eq!(MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap(), map);
    // a marker written by hand needs no more than its kind
    let short: MarkerDef = ron::from_str("(kind: \"exit\")").unwrap();
    assert_eq!(short.shape, MarkerShape::Point);
}

#[test]
fn triggers_round_trip() {
    let mut entity = EntityDef::new(EntityId(1), "shop");
    entity.components.push(ComponentDef::Trigger(TriggerDef {
        name: "shop".into(),
        tags: vec!["player".into()],
        once: true,
    }));
    let map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    assert_eq!(MapDef::from_ron(&map.to_ron().unwrap()).unwrap(), map);
    assert_eq!(MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap(), map);
    let short: TriggerDef = ron::from_str("(name: \"exit\")").unwrap();
    assert!(short.tags.is_empty() && !short.once);
}

#[test]
fn interactables_round_trip() {
    let mut entity = EntityDef::new(EntityId(1), "button");
    entity
        .components
        .push(ComponentDef::Interactable(InteractableDef {
            max_distance: 12.0,
            shape: InteractShape::Collider,
            highlight: None,
            cursor: InteractCursor::Grab,
            repeat: 4.0,
            hint: "press me".into(),
            ..Default::default()
        }));
    let map = MapDef {
        entities: vec![entity],
        ..Default::default()
    };
    assert_eq!(MapDef::from_ron(&map.to_ron().unwrap()).unwrap(), map);
    assert_eq!(MapDef::from_bytes(&map.to_bytes().unwrap()).unwrap(), map);
    let short: InteractableDef = ron::from_str("()").unwrap();
    assert!(short.enabled);
    assert!(short.highlight.is_some());
}

#[test]
fn follow_cameras_remap_their_target() {
    let mut entity = EntityDef::new(EntityId(1), "camera");
    entity
        .components
        .push(ComponentDef::FollowCamera(FollowCameraDef {
            target: Some(EntityId(4)),
            ..Default::default()
        }));
    entity.visit_entities(&mut |id| {
        if let Some(id) = id {
            id.0 += 10;
        }
    });
    let ComponentDef::FollowCamera(camera) = &entity.components[0] else {
        unreachable!();
    };
    assert_eq!(camera.target, Some(EntityId(14)));
}

#[test]
fn followers_remap_their_path() {
    let mut entity = EntityDef::new(EntityId(1), "cart");
    entity
        .components
        .push(ComponentDef::PathFollower(PathFollowerDef {
            path: Some(EntityId(4)),
            ..Default::default()
        }));
    entity.visit_entities(&mut |id| {
        if let Some(id) = id {
            id.0 += 10;
        }
    });
    let ComponentDef::PathFollower(follower) = &entity.components[0] else {
        unreachable!();
    };
    assert_eq!(follower.path, Some(EntityId(14)));
}

#[test]
fn maps_report_their_navmesh() {
    let mut map = MapDef::default();
    map.nav.mesh = Some(AssetRef::new("maps/level.nav"));
    let mut found = Vec::new();
    map.visit_refs(&mut |asset| found.push(asset.as_str().to_owned()));
    assert_eq!(found, ["maps/level.nav"]);
    // the mesh is binary as it is, an export leaves its name alone
    assert_eq!(
        AssetRef::new("maps/level.nav").to_binary().as_str(),
        "maps/level.nav"
    );
}

#[test]
fn decals_report_their_image() {
    let mut map = MapDef::default();
    let mut stain = EntityDef::new(EntityId(1), "stain");
    let image = Some(AssetRef::new("textures/stain.png"));
    stain.components.push(ComponentDef::Decal(DecalDef {
        image,
        ..Default::default()
    }));
    stain
        .components
        .push(ComponentDef::Decal(DecalDef::default()));
    map.entities.push(stain);
    let mut found = Vec::new();
    map.visit_refs(&mut |asset| found.push(asset.as_str().to_owned()));
    assert_eq!(found, ["textures/stain.png"]);
}
