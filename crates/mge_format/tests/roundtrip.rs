use bevy_math::{IVec2, Quat, UVec2, Vec2, Vec3, Vec4};
use mge_format::*;

fn sample_map() -> MapDef {
    let mut ground = EntityDef::new(EntityId(1), "ground");
    ground.components = vec![
        ComponentDef::Mesh(MeshDef {
            shape: MeshShape::Plane {
                size: Vec2::splat(50.0),
            },
            material: Some("materials/grass.mat.ron".into()),
            cast_shadows: false,
        }),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Trimesh { mesh: None })),
        ComponentDef::RigidBody(RigidBodyDef::default()),
    ];

    let mut crate_box = EntityDef::new(EntityId(2), "crate");
    crate_box.transform = TransformDef {
        translation: Vec3::new(0.0, 3.0, 0.0),
        rotation: Quat::from_rotation_y(0.5),
        scale: Vec3::ONE,
    };
    crate_box.tags = vec!["pushable".into()];
    crate_box
        .properties
        .insert("health".into(), PropertyValue::Int(20));
    crate_box.properties.insert(
        "tint".into(),
        PropertyValue::Color(Rgba::rgb(1.0, 0.5, 0.0)),
    );
    crate_box.components = vec![
        ComponentDef::Mesh(MeshDef {
            shape: MeshShape::Cuboid { size: Vec3::ONE },
            material: None,
            cast_shadows: true,
        }),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size: Vec3::ONE })),
        ComponentDef::RigidBody(RigidBodyDef {
            mass: MassDef::Explicit(12.5),
            linear_damping: 0.1,
            locked_axes: LockedAxesDef {
                translation: [false; 3],
                rotation: [true, false, true],
            },
            initial_linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            ..RigidBodyDef::dynamic()
        }),
    ];

    let mut car = EntityDef::new(EntityId(3), "car");
    car.parent = Some(EntityId(1));
    car.components = vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
        prefab: "prefabs/car.prefab.ron".into(),
        overrides: vec![PrefabOverride {
            target: EntityId(1),
            patch: OverridePatch::Transform(TransformDef::from_translation(Vec3::Y)),
        }],
    })];

    let mut sun = EntityDef::new(EntityId(4), "sun");
    sun.components = vec![
        ComponentDef::Light(LightDef {
            kind: LightKind::Directional {
                illuminance: 10_000.0,
            },
            color: Rgba::WHITE,
            shadows: true,
        }),
        ComponentDef::Camera(CameraDef::Perspective { fov_y: 0.8 }),
        ComponentDef::Model(ModelDef {
            source: "assets/models/tree.glb".into(),
            scene: 0,
        }),
    ];

    let mut tiles = EntityDef::new(EntityId(5), "tiles");
    tiles.components = vec![
        ComponentDef::TilemapLayer(TilemapLayerDef {
            tileset: "assets/tiles.png".into(),
            tile_size: UVec2::splat(16),
            world_tile_size: Vec2::ONE,
            chunk_size: 2,
            chunks: vec![TileChunkDef {
                position: IVec2::new(-1, 0),
                tiles: vec![0, 3, EMPTY_TILE, 7],
            }],
        }),
        ComponentDef::Sprite(SpriteDef {
            image: "assets/player.png".into(),
            color: Rgba::WHITE,
            size: Some(Vec2::new(1.0, 2.0)),
            flip_x: true,
            flip_y: false,
            material: None,
        }),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Polygon {
            points: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        })),
    ];

    MapDef {
        kind: MapKind::D3,
        settings: MapSettings::default(),
        entities: vec![ground, crate_box, car, sun, tiles],
        terrain: None,
        sky: None,
    }
}

fn sample_world() -> WorldDef {
    WorldDef {
        name: "demo".into(),
        maps: vec![NamedRef {
            name: "main".into(),
            path: "maps/main.map.ron".into(),
        }],
        prefabs: vec![NamedRef {
            name: "car".into(),
            path: "prefabs/car.prefab.ron".into(),
        }],
        materials: vec![],
        default_map: Some("main".into()),
        collision_layers: vec!["default".into(), "player".into()],
        documents: vec![NamedRef {
            name: "generators".into(),
            path: "tables/generators.table.ron".into(),
        }],
    }
}

fn sample_material() -> MaterialDef {
    MaterialDef::Custom(CustomMaterialDef {
        shader: "assets/shaders/water.wesl".into(),
        base: StandardMaterialDef {
            base_color: Rgba::rgb(0.0, 0.3, 0.8),
            alpha_mode: AlphaModeDef::Mask(0.5),
            ..Default::default()
        },
        params: vec![ShaderParam {
            name: "wave".into(),
            value: Vec4::new(1.0, 2.0, 3.0, 4.0),
        }],
        textures: vec![ShaderTexture {
            name: "noise".into(),
            texture: "assets/noise.png".into(),
        }],
    })
}

fn roundtrip<T: Document + PartialEq + std::fmt::Debug>(doc: &T) {
    let ron = doc.to_ron().unwrap();
    assert_eq!(&T::from_ron(&ron).unwrap(), doc, "ron roundtrip");
    assert_eq!(&T::decode(ron.as_bytes()).unwrap(), doc, "ron decode");

    let bytes = doc.to_bytes().unwrap();
    assert!(is_binary(&bytes));
    assert_eq!(&T::from_bytes(&bytes).unwrap(), doc, "binary roundtrip");
    assert_eq!(&T::decode(&bytes).unwrap(), doc, "binary decode");
}

#[test]
fn documents_roundtrip() {
    roundtrip(&sample_world());
    roundtrip(&sample_map());
    roundtrip(&sample_material());
    roundtrip(&PrefabDef {
        entities: sample_map().entities,
    });
}

#[test]
fn binary_is_smaller_than_ron() {
    let map = sample_map();
    assert!(map.to_bytes().unwrap().len() < map.to_ron().unwrap().len());
}

#[test]
fn ron_fills_in_defaults() {
    let text = r#"(
        version: 1,
        data: (
            entities: [
                (
                    id: 7,
                    name: "box",
                    components: [
                        Collider((shape: Sphere(radius: 0.5))),
                        RigidBody((kind: Dynamic, mass: Explicit(3.0))),
                    ],
                ),
            ],
        ),
    )"#;
    let map = MapDef::from_ron(text).unwrap();
    assert_eq!(map.kind, MapKind::D3);
    let entity = &map.entities[0];
    assert_eq!(entity.transform, TransformDef::IDENTITY);
    let ComponentDef::Collider(collider) = &entity.components[0] else {
        panic!("expected collider");
    };
    assert_eq!(collider.friction, 0.5);
    assert_eq!(collider.layers, CollisionLayersDef::default());
    let ComponentDef::RigidBody(body) = &entity.components[1] else {
        panic!("expected rigid body");
    };
    assert_eq!(body.gravity_scale, 1.0);
    assert_eq!(map.next_entity_id(), EntityId(8));
}

#[test]
fn rejects_wrong_version_and_kind() {
    let text = "(version: 999, data: (name: \"x\"))";
    assert!(matches!(
        WorldDef::from_ron(text),
        Err(FormatError::Version { found: 999, .. })
    ));

    let mut bytes = sample_world().to_bytes().unwrap();
    assert!(matches!(
        MapDef::from_bytes(&bytes),
        Err(FormatError::Kind { found: 1, .. })
    ));

    bytes[5] = 9;
    assert!(matches!(
        WorldDef::from_bytes(&bytes),
        Err(FormatError::Version { found: 9, .. })
    ));
    assert!(matches!(
        WorldDef::from_bytes(&bytes[..3]),
        Err(FormatError::Truncated)
    ));
}

fn with_version(mut bytes: Vec<u8>, version: u32) -> Vec<u8> {
    bytes[5..9].copy_from_slice(&version.to_le_bytes());
    bytes
}

#[test]
fn older_binaries_load_while_their_layout_is_unchanged() {
    let tile = TerrainTile::flat(4, 1.5);
    let old = with_version(tile.to_bytes().unwrap(), 2);
    assert_eq!(TerrainTile::from_bytes(&old).unwrap(), tile);

    let meshes = LodMeshesDef::default();
    let old = with_version(meshes.to_bytes().unwrap(), 2);
    assert_eq!(LodMeshesDef::from_bytes(&old).unwrap(), meshes);

    // Maps grew the sky, so maps of version 3 no longer fit.
    let old = with_version(sample_map().to_bytes().unwrap(), 3);
    assert!(matches!(
        MapDef::from_bytes(&old),
        Err(FormatError::Version { found: 3, .. })
    ));
    // Worlds grew the list of documents.
    let old = with_version(sample_world().to_bytes().unwrap(), 6);
    assert!(matches!(
        WorldDef::from_bytes(&old),
        Err(FormatError::Version { found: 6, .. })
    ));
}

#[test]
fn depth_of_field_and_scatter_lod_roundtrip() {
    let mut map = sample_map();
    let mut camera = EntityDef::new(EntityId(40), "camera");
    camera.components = vec![
        ComponentDef::Camera(CameraDef::Perspective { fov_y: 1.0 }),
        ComponentDef::DepthOfField(DepthOfFieldDef {
            mode: DofMode::Bokeh,
            focal_distance: 4.0,
            ..DepthOfFieldDef::default()
        }),
    ];
    map.entities.push(camera);
    map.terrain = Some(TerrainDef {
        scatter: vec![ScatterKindDef {
            name: "tree".into(),
            source: Some("models/tree.glb".into()),
            lod: Some("models/tree.lod.ron".into()),
            ..ScatterKindDef::default()
        }],
        ..TerrainDef::default()
    });
    roundtrip(&map);

    let refs = map.refs();
    assert!(refs.contains(&"models/tree.glb".into()));
    assert!(refs.contains(&"models/tree.lod.ron".into()));
}

#[test]
fn ron_without_the_new_fields_still_loads() {
    let text = r#"(
        version: 2,
        data: (
            entities: [
                (id: 1, name: "cam", components: [DepthOfField(()), DepthOfField((focal_distance: 3.0))]),
            ],
            terrain: Some((
                scatter: [(name: "rock", source: Some("models/rock.glb"))],
            )),
        ),
    )"#;
    let map = MapDef::from_ron(text).unwrap();
    assert_eq!(map.terrain.unwrap().scatter[0].lod, None);
    assert_eq!(
        map.entities[0].components[0],
        ComponentDef::DepthOfField(DepthOfFieldDef::default())
    );
    let ComponentDef::DepthOfField(dof) = &map.entities[0].components[1] else {
        panic!("expected depth of field");
    };
    assert_eq!(dof.focal_distance, 3.0);
    assert_eq!(dof.max_blur, 64.0);
}

#[test]
fn skies_roundtrip() {
    for preset in SkyPreset::ALL {
        let mut map = sample_map();
        let mut sky = SkyDef::preset(preset);
        sky.bodies[0].light = BodyLight::Linked {
            entity: EntityId(2),
            dim: true,
            tint: false,
        };
        sky.shader = Some(SkyShaderDef {
            shader: "assets/shaders/sky.wesl".into(),
            params: vec![ShaderParam {
                name: "speed".into(),
                value: Vec4::splat(2.0),
            }],
            textures: vec![ShaderTexture {
                name: "stars".into(),
                texture: "assets/stars.png".into(),
            }],
        });
        map.sky = Some(sky);
        roundtrip(&map);

        let refs = map.refs();
        assert!(refs.contains(&"assets/shaders/sky.wesl".into()));
        assert!(refs.contains(&"assets/stars.png".into()));
    }
}

#[test]
fn maps_without_a_sky_still_load() {
    let map = MapDef::from_ron("(version: 3, data: (entities: []))").unwrap();
    assert_eq!(map.sky, None);

    // A sky that names only a few fields takes the rest from the defaults.
    let text = r#"(
        version: 4,
        data: (sky: Some((cycle: (day_minutes: 5.0), bodies: [(name: "sol")]))),
    )"#;
    let sky = MapDef::from_ron(text).unwrap().sky.unwrap();
    assert_eq!(sky.cycle.day_minutes, 5.0);
    assert_eq!(sky.cycle.sunrise, CycleDef::default().sunrise);
    assert_eq!(sky.bodies.len(), 1);
    assert_eq!(sky.bodies[0].name, "sol");
    assert_eq!(sky.bodies[0].size, SkyBodyDef::sun().size);
    assert_eq!(sky.stars, StarsDef::default());
}
