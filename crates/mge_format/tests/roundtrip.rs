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
    crate_box.properties.insert(
        "boost".into(),
        PropertyValue::Modifier(mge_num::Modifier::new(
            "production/crate",
            mge_num::ModOp::More,
            2.0,
        )),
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
            path: Vec::new(),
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
            autotiles: vec![AutotileDef::from_first("ground", 16)],
        }),
        ComponentDef::Sprite(SpriteDef {
            image: "assets/player.png".into(),
            color: Rgba::WHITE,
            size: Some(Vec2::new(1.0, 2.0)),
            flip_x: true,
            flip_y: false,
            material: None,
            ..SpriteDef::new("")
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
        nav: Default::default(),
        sea: None,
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
        languages: vec!["en".into(), "de".into()],
        fallback_fonts: vec![],
        compress_textures: true,
        audio: AudioDef {
            buses: vec![AudioBusDef {
                name: "voices".into(),
                parent: AudioBus::Master,
                volume: 0.9,
            }],
        },
        imports: [(
            AssetRef::new("assets/hero.png"),
            ImportDef {
                source: Some("/art/hero.png".into()),
                filter: TextureFilter::Nearest,
            },
        )]
        .into(),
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
            data: true,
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
        ..Default::default()
    });
    // a variant with overrides of every kind, also inside a nested prefab
    let mut added = EntityDef::new(EntityId(90), "lamp");
    added.parent = Some(EntityId(1));
    roundtrip(&PrefabDef {
        base: Some("prefabs/car.prefab.ron".into()),
        overrides: vec![
            PrefabOverride::new(EntityId(2), OverridePatch::Removed),
            PrefabOverride::new(EntityId(90), OverridePatch::Added(Box::new(added))),
            PrefabOverride {
                path: vec![EntityId(3), EntityId(4)],
                target: EntityId(1),
                patch: OverridePatch::Property("worth".into(), PropertyValue::Int(3)),
            },
        ],
        entities: Vec::new(),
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

    bytes[5] = 99;
    assert!(matches!(
        WorldDef::from_bytes(&bytes),
        Err(FormatError::Version { found: 99, .. })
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
    // Then they grew the navigation settings.
    let old = with_version(sample_map().to_bytes().unwrap(), 8);
    assert!(matches!(
        MapDef::from_bytes(&old),
        Err(FormatError::Version { found: 8, .. })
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
fn ground_cover_round_trips() {
    let mut map = sample_map();
    map.terrain = Some(TerrainDef {
        cover: vec![
            GroundCoverDef::default(),
            GroundCoverDef {
                name: "stones".into(),
                layer: 2,
                density: 0.5,
                source: Some("models/pebble.glb".into()),
                ..GroundCoverDef::default()
            },
        ],
        ..TerrainDef::default()
    });
    roundtrip(&map);
    assert!(map.refs().contains(&"models/pebble.glb".into()));

    let read: GroundCoverDef = ron::from_str("(layer: 1)").unwrap();
    assert_eq!(
        read,
        GroundCoverDef {
            layer: 1,
            ..GroundCoverDef::default()
        }
    );
    let wild = GroundCoverDef {
        layer: 40,
        density: f32::INFINITY,
        height: -1.0,
        max_slope: f32::NAN,
        base_color: [f32::NAN, -2.0, 9.0],
        ..GroundCoverDef::default()
    }
    .clamped();
    assert_eq!(wild.layer, 7);
    assert_eq!(wild.density, 0.0);
    assert_eq!(wild.height, 0.01);
    assert_eq!(wild.max_slope, 90.0);
    assert_eq!(wild.base_color, [0.0, 0.0, 4.0]);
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
                data: false,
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

#[test]
fn controllers_round_trip() {
    let mut map = sample_map();
    let mut player = EntityDef::new(EntityId(900), "player");
    player
        .components
        .push(ComponentDef::CharacterController(CharacterControllerDef {
            jump_height: 2.0,
            max_slope: 50.0,
            ..Default::default()
        }));
    let mut camera = EntityDef::new(EntityId(901), "camera");
    camera
        .components
        .push(ComponentDef::FollowCamera(FollowCameraDef {
            target: Some(EntityId(900)),
            mode: FollowMode::TopDown,
            ..Default::default()
        }));
    map.entities.extend([player, camera]);
    roundtrip(&map);

    // a controller written with nothing but its name is the default one
    let written = "CharacterController(())";
    let read: ComponentDef = ron::from_str(written).unwrap();
    assert_eq!(read, ComponentDef::CharacterController(Default::default()));
    assert_eq!(
        CharacterControllerDef {
            height: 0.2,
            ..Default::default()
        }
        .capsule_height(),
        0.7
    );
}

#[test]
fn navmeshes_round_trip() {
    let mesh = NavMeshDef {
        vertices: vec![
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::Z,
            Vec3::new(2.0, 0.5, 0.0),
        ],
        polygons: vec![vec![0, 3, 2, 1], vec![1, 2, 4]],
        areas: vec![0, 2],
        neighbours: vec![
            vec![NO_NEIGHBOUR, NO_NEIGHBOUR, 1, NO_NEIGHBOUR],
            vec![0, NO_NEIGHBOUR, NO_NEIGHBOUR],
        ],
        costs: vec![1.0, 1.0, 4.0],
    };
    assert_eq!(mesh.problem(), None);
    assert_eq!(
        NavMeshDef::from_bytes(&mesh.to_bytes().unwrap()).unwrap(),
        mesh
    );
    assert_eq!(NavMeshDef::from_ron(&mesh.to_ron().unwrap()).unwrap(), mesh);
    let broken = NavMeshDef {
        areas: vec![0],
        ..mesh.clone()
    };
    assert!(broken.problem().is_some());

    let mut map = sample_map();
    map.nav = NavSettingsDef {
        enabled: true,
        mesh: Some(AssetRef::new("maps/a.nav")),
        baked_from: 77,
        areas: vec![NavAreaDef {
            name: "road".into(),
            cost: 0.5,
        }],
        ..Default::default()
    };
    let mut blocker = EntityDef::new(EntityId(910), "pond");
    blocker
        .components
        .push(ComponentDef::NavModifier(NavModifierDef {
            effect: NavEffect::Area(1),
            ..Default::default()
        }));
    blocker
        .components
        .push(ComponentDef::NavAgent(NavAgentDef::default()));
    blocker.components.push(ComponentDef::NavObstacle(
        mge_format::NavObstacleDef::default(),
    ));
    blocker
        .components
        .push(ComponentDef::Joint(mge_format::JointDef {
            other: Some(EntityId(1)),
            kind: mge_format::JointKind::Hinge,
            limits: Some([-45.0, 90.0]),
            motor: Some(mge_format::JointMotorDef::default()),
            ..Default::default()
        }));
    blocker
        .components
        .push(ComponentDef::Vehicle(mge_format::VehicleDef {
            wheels: vec![mge_format::WheelDef {
                visual: Some(EntityId(1)),
                steers: true,
                ..Default::default()
            }],
            ..mge_format::VehicleDef::car(1.8, 2.6, 0.25, 0.35)
        }));
    blocker
        .components
        .push(ComponentDef::Ragdoll(mge_format::RagdollDef {
            active: true,
            mass: 80.0,
            ..Default::default()
        }));
    blocker
        .components
        .push(ComponentDef::ReverbZone(mge_format::ReverbZoneDef {
            room: 0.9,
            ..Default::default()
        }));
    blocker
        .components
        .push(ComponentDef::Perception(mge_format::PerceptionDef {
            tags: vec!["player".to_owned(), "prey".to_owned()],
            target_key: "enemy".to_owned(),
            ..Default::default()
        }));
    map.entities.push(blocker);
    roundtrip(&map);
    assert_eq!(map.nav.cost(0), 1.0);
    assert_eq!(map.nav.cost(1), 0.5);
    assert_eq!(map.nav.cost(5), 1.0);
}

#[test]
fn paths_round_trip() {
    let mut map = sample_map();
    let mut track = EntityDef::new(EntityId(910), "track");
    track.components.push(ComponentDef::Path(PathDef {
        points: vec![
            Vec3::ZERO,
            Vec3::new(4.0, 1.0, 0.0),
            Vec3::new(4.0, 0.0, 6.0),
        ],
        closed: true,
        curve: PathCurve::Straight,
        ..Default::default()
    }));
    let mut cart = EntityDef::new(EntityId(911), "cart");
    cart.components
        .push(ComponentDef::PathFollower(PathFollowerDef {
            path: Some(EntityId(910)),
            speed: -3.0,
            start: 0.25,
            end: PathEnd::PingPong,
            align: PathAlign::Full,
            ..Default::default()
        }));
    map.entities.extend([track, cart]);
    roundtrip(&map);

    // written with nothing but their names they are the default ones
    let read: ComponentDef = ron::from_str("Path(())").unwrap();
    assert_eq!(read, ComponentDef::Path(PathDef::default()));
    let read: ComponentDef = ron::from_str("PathFollower(())").unwrap();
    assert_eq!(read, ComponentDef::PathFollower(PathFollowerDef::default()));

    let mut path = PathDef::default();
    assert!(!path.remove(0));
    assert_eq!(path.insert(1, Vec3::Y), 1);
    assert_eq!(path.insert(9, Vec3::Z), 3);
    assert_eq!(
        path.points,
        vec![Vec3::ZERO, Vec3::Y, Vec3::new(2.0, 0.0, 0.0), Vec3::Z]
    );
    assert!(path.remove(1) && path.remove(2));
    assert_eq!(path, PathDef::default());
}

#[test]
fn water_round_trips() {
    let mut map = sample_map();
    let mut pond = EntityDef::new(EntityId(920), "pond");
    pond.components.push(ComponentDef::Water(WaterDef {
        shape: WaterShape::Circle { radius: 7.5 },
        look: WaterLook {
            foam_width: 0.0,
            wave_direction: 135.0,
            normal_map: Some(AssetRef("textures/ripples.png".into())),
            ..Default::default()
        },
    }));
    map.entities.push(pond);
    roundtrip(&map);

    let read: ComponentDef = ron::from_str("Water(())").unwrap();
    assert_eq!(read, ComponentDef::Water(WaterDef::default()));
    assert!(WaterShape::default().holds(9.9, -9.9));
    assert!(!WaterShape::Circle { radius: 2.0 }.holds(1.5, 1.5));
}

#[test]
fn decals_round_trip() {
    let mut map = sample_map();
    let mut stain = EntityDef::new(EntityId(930), "stain");
    stain.components.push(ComponentDef::Decal(DecalDef {
        image: Some(AssetRef("textures/stain.png".into())),
        size: Vec2::new(3.0, 1.5),
        emissive: 2.0,
        blend: DecalBlend::Multiply,
        order: -3,
        ..Default::default()
    }));
    map.entities.push(stain);
    roundtrip(&map);

    let read: ComponentDef = ron::from_str("Decal(())").unwrap();
    assert_eq!(read, ComponentDef::Decal(DecalDef::default()));
}

#[test]
fn fog_round_trips() {
    let mut map = sample_map();
    let mut hollow = EntityDef::new(EntityId(941), "hollow fog");
    hollow
        .components
        .push(ComponentDef::FogVolume(mge_format::FogVolumeDef {
            size: Vec3::new(22.0, 5.0, 20.0),
            color: Rgba([1.0, 0.9, 0.8, 1.0]),
            density: 0.5,
            falloff: 0.6,
            edge: 0.25,
            glow: 2.0,
        }));
    map.entities.push(hollow);
    map.settings.look.volumetric_fog = Some(mge_format::VolumetricFogDef {
        falloff: 0.2,
        floor: -3.0,
        ..Default::default()
    });
    roundtrip(&map);

    let read: ComponentDef = ron::from_str("FogVolume(())").unwrap();
    assert_eq!(
        read,
        ComponentDef::FogVolume(mge_format::FogVolumeDef::default())
    );
    // fog written before it could thin out going up stays as thick everywhere
    let old: mge_format::VolumetricFogDef = ron::from_str("(density: 0.01)").unwrap();
    assert_eq!((old.falloff, old.floor), (0.0, 0.0));
}

#[test]
fn light_volumes_round_trip() {
    let mut map = sample_map();
    let mut room = EntityDef::new(EntityId(931), "room light");
    room.components
        .push(ComponentDef::LightVolume(LightVolumeDef {
            size: Vec3::new(8.0, 4.0, 6.0),
            spacing: 1.0,
            falloff: 0.1,
            intensity: 1.5,
            bounces: 3,
            live: true,
            baked: Some("maps/room_931.light".into()),
        }));
    map.entities.push(room);
    roundtrip(&map);

    let read: ComponentDef = ron::from_str("LightVolume(())").unwrap();
    assert_eq!(read, ComponentDef::LightVolume(LightVolumeDef::default()));

    let bake = LightBakeDef {
        size: Vec3::new(8.0, 4.0, 6.0),
        cells: [2, 1, 2],
        place: bevy_math::DVec3::new(1.0e6, 2.0, -3.5),
        rotation: Quat::from_rotation_y(0.5),
        bounces: 2,
        day: 0.8,
        twilight: 0.1,
        scale: 4.0,
        blocked: vec![false, true, false, false],
        cubes: (0..4).map(|n| [Vec3::splat(n as f32); 6]).collect(),
        reach: vec![[1.0, 2.0, 0.5, 0.0, 3.0, 1.5]; 4],
    };
    assert_eq!(bake.problem(), None);
    assert_eq!(
        LightBakeDef::from_bytes(&bake.to_bytes().unwrap()).unwrap(),
        bake
    );
    assert_eq!(
        LightBakeDef::from_ron(&bake.to_ron().unwrap()).unwrap(),
        bake
    );
    let few = LightBakeDef {
        reach: vec![[1.0; 6]; 3],
        ..bake.clone()
    };
    assert!(few.problem().is_some());
    let short = LightBakeDef {
        cubes: vec![],
        ..bake
    };
    assert!(short.problem().is_some());
}

#[test]
fn sheets_round_trip() {
    let sheet = SpriteSheetDef {
        image: "sprites/hero.png".into(),
        image_size: UVec2::new(64, 32),
        frames: vec![
            FrameDef {
                name: "idle".into(),
                rect: [0, 0, 32, 32],
                ..Default::default()
            },
            FrameDef {
                name: "step".into(),
                rect: [32, 0, 32, 32],
                pivot: Vec2::new(0.5, 0.0),
                border: [4, 4, 6, 6],
            },
        ],
        animations: vec![SpriteAnimDef {
            name: "walk".into(),
            frames: vec![0, 1],
            holds: vec![1.0, 2.0],
            mode: SpriteAnimMode::PingPong,
            events: vec![(1, "step".into())],
            ..Default::default()
        }],
        grid: Some(GridDef {
            cell: UVec2::splat(32),
            ..Default::default()
        }),
        pixels_per_unit: 16.0,
        pixelated: true,
    };
    roundtrip(&sheet);
    assert_eq!(sheet.refs(), [AssetRef::new("sprites/hero.png")]);
    assert_eq!(sheet.frame("step"), Some(1));
    assert_eq!(
        AssetRef::new("sprites/hero.sheet.ron").document_kind(),
        Some("sheet")
    );

    let mut map = sample_map();
    let mut hero = EntityDef::new(EntityId(940), "hero");
    hero.components.push(ComponentDef::Sprite(SpriteDef {
        sheet: Some("sprites/hero.sheet.ron".into()),
        frame: "idle".into(),
        anchor: Some(Vec2::new(0.5, 0.0)),
        draw: SpriteDraw::Tiled { x: true, y: false },
        ..SpriteDef::new("")
    }));
    hero.components
        .push(ComponentDef::SpriteAnimator(SpriteAnimatorDef {
            animation: "walk".into(),
            random_start: true,
            ..Default::default()
        }));
    map.entities.push(hero);
    roundtrip(&map);
    let read: ComponentDef = ron::from_str("SpriteAnimator(())").unwrap();
    assert_eq!(
        read,
        ComponentDef::SpriteAnimator(SpriteAnimatorDef::default())
    );
}

#[test]
fn old_sprites_still_load() {
    let read: ComponentDef = ron::from_str(r#"Sprite((image: "a.png", flip_x: true))"#).unwrap();
    let expected = SpriteDef {
        flip_x: true,
        ..SpriteDef::new("a.png")
    };
    assert_eq!(read, ComponentDef::Sprite(expected));
}

#[test]
fn sprites_report_their_sheet() {
    let sprite = SpriteDef {
        sheet: Some("s/a.sheet.ron".into()),
        ..SpriteDef::new("a.png")
    };
    let refs = ComponentDef::Sprite(sprite).refs();
    assert_eq!(
        refs,
        [AssetRef::new("a.png"), AssetRef::new("s/a.sheet.ron")]
    );
}

#[test]
fn removing_a_frame_fixes_animation_indices() {
    let frame = |name: &str| FrameDef {
        name: name.into(),
        ..Default::default()
    };
    let mut sheet = SpriteSheetDef {
        frames: vec![frame("a"), frame("b"), frame("c")],
        animations: vec![SpriteAnimDef {
            frames: vec![0, 1, 2, 1],
            holds: vec![1.0, 2.0, 3.0, 4.0],
            events: vec![(1, "gone".into()), (2, "kept".into())],
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(sheet.remove_frame(1));
    let animation = &sheet.animations[0];
    assert_eq!(animation.frames, [0, 1]);
    assert_eq!(animation.holds, [1.0, 3.0]);
    assert_eq!(animation.events, [(1, "kept".to_owned())]);
    assert!(!sheet.remove_frame(7));
}

#[test]
fn maps_keep_their_sea() {
    let mut map = sample_map();
    assert_eq!(map.sea, None);
    map.sea = Some(SeaDef {
        level: -1.5,
        look: WaterLook {
            depth_range: 9.0,
            ..Default::default()
        },
    });
    roundtrip(&map);
}
