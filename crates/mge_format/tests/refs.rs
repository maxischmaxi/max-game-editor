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
