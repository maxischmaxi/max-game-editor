//! Writes the world used by the other examples to `assets/demo_world`.
//!
//! Shows how a world can be built in code with the format crate alone.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::Path;

use bevy::math::{EulerRot, IVec2, Quat, UVec2, Vec2, Vec3, Vec4};
use mge_runtime::format::*;
use mge_runtime::terrain::{
    Brush, BrushEdit, GenerateSettings, Landscape, Rng, TerrainField, brush, generate::generate,
};

const WOOD: &str = "materials/wood.mat.ron";
const GRASS: &str = "materials/grass.mat.ron";
const PAINT: &str = "materials/paint.mat.ron";
const RUBBER: &str = "materials/rubber.mat.ron";
const STRIPES: &str = "materials/stripes.mat.ron";
const STRIPES_SHADER: &str = "assets/shaders/stripes.wesl";
const CRATE: &str = "prefabs/crate.prefab.ron";
const ROCK: &str = "materials/rock.mat.ron";
const BOULDER: &str = "prefabs/boulder.prefab.ron";
const BOX_2D: &str = "prefabs/box_2d.prefab.ron";
const TILESET: &str = "assets/2d/tiles.png";
const BALL_IMAGE: &str = "assets/2d/ball.png";
const BOX_IMAGE: &str = "assets/2d/box.png";

/// Pixels of one tile in the tileset.
const TILE: u32 = 16;
/// Tiles along one side of a tilemap chunk.
const CHUNK: u32 = 8;
// tileset indices, row major from the top left
const TILE_GRASS: u16 = 0;
const TILE_DIRT: u16 = 1;
const TILE_BRICK: u16 = 3;

fn mesh(shape: MeshShape, material: &str) -> ComponentDef {
    ComponentDef::Mesh(MeshDef {
        shape,
        material: Some(AssetRef::new(material)),
        cast_shadows: true,
    })
}

fn material(color: Rgba, roughness: f32, metallic: f32) -> MaterialDef {
    MaterialDef::Standard(StandardMaterialDef {
        base_color: color,
        perceptual_roughness: roughness,
        metallic,
        ..Default::default()
    })
}

/// Material with its own fragment shader, see `stripes.wesl`.
fn stripes() -> MaterialDef {
    let param = |name: &str, value: Vec4| ShaderParam {
        name: name.into(),
        value,
    };
    MaterialDef::Custom(CustomMaterialDef {
        shader: AssetRef::new(STRIPES_SHADER),
        base: StandardMaterialDef {
            perceptual_roughness: 0.6,
            ..Default::default()
        },
        params: vec![
            param("color_a", Vec4::new(0.95, 0.75, 0.1, 1.0)),
            param("color_b", Vec4::new(0.08, 0.08, 0.1, 1.0)),
            param("stripes_per_meter", Vec4::new(2.0, 0.0, 0.0, 0.0)),
        ],
        textures: Vec::new(),
    })
}

fn crate_prefab() -> PrefabDef {
    let mut body = EntityDef::new(EntityId(1), "crate");
    body.tags = vec!["pushable".into()];
    body.components = vec![
        mesh(MeshShape::Cuboid { size: Vec3::ONE }, WOOD),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size: Vec3::ONE })),
        ComponentDef::RigidBody(RigidBodyDef {
            mass: MassDef::Explicit(20.0),
            ..RigidBodyDef::dynamic()
        }),
    ];
    PrefabDef {
        entities: vec![body],
        ..Default::default()
    }
}

/// Scattered over the island by its terrain.
fn boulder_prefab() -> PrefabDef {
    let mut body = EntityDef::new(EntityId(1), "boulder");
    body.transform = TransformDef::from_translation(Vec3::Y * 0.3);
    body.components = vec![
        mesh(MeshShape::Sphere { radius: 0.7 }, ROCK),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Sphere { radius: 0.7 })),
        ComponentDef::RigidBody(RigidBodyDef {
            kind: BodyKind::Static,
            ..RigidBodyDef::dynamic()
        }),
    ];
    PrefabDef {
        entities: vec![body],
        ..Default::default()
    }
}

/// A map whose ground is a terrain, with the tiles that belong to it.
///
/// The same steps the editor does: generate, paint a layer, scatter objects.
fn island() -> (MapDef, Vec<(AssetRef, TerrainTile)>) {
    let mut terrain = TerrainDef {
        layers: vec![
            TerrainLayerDef {
                name: "grass".into(),
                material: Some(AssetRef::new(GRASS)),
                ..Default::default()
            },
            TerrainLayerDef {
                name: "rock".into(),
                material: Some(AssetRef::new(ROCK)),
                ..Default::default()
            },
        ],
        scatter: vec![ScatterKindDef {
            name: "boulder".into(),
            source: Some(AssetRef::new(BOULDER)),
            ..Default::default()
        }],
        cover: vec![
            GroundCoverDef {
                name: "grass".into(),
                layer: 0,
                ..Default::default()
            },
            GroundCoverDef {
                name: "flowers".into(),
                layer: 0,
                density: 0.6,
                height: 0.3,
                width: 0.08,
                base_color: [0.25, 0.45, 0.15],
                tip_color: [0.95, 0.85, 0.3],
                distance: 35.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut field = TerrainField::new(&terrain);
    generate(
        &mut field,
        &GenerateSettings {
            landscape: Landscape::Island,
            seed: 7,
            height: 30.0,
            tiles: IVec2::splat(4),
            ..Default::default()
        },
    );
    let mut rng = Rng(7);
    let wide = Brush {
        radius: 28.0,
        strength: 1.0,
        hardness: 0.5,
    };
    let rock = BrushEdit::Paint {
        layer: 1,
        erase: false,
    };
    let boulders = BrushEdit::Scatter {
        kind: 0,
        density: 0.6,
        scale: (0.6, 1.8),
        random_yaw: true,
    };
    for _ in 0..20 {
        brush::apply(&mut field, rock, wide, Vec2::ZERO, 0.1, &mut rng);
    }
    brush::apply(
        &mut field,
        boulders,
        wide,
        Vec2::new(30.0, 20.0),
        0.1,
        &mut rng,
    );

    let mut tiles = Vec::new();
    for coord in field.coords() {
        let path = TerrainDef::tile_path("island", coord);
        terrain.tiles.push(TerrainTileRef {
            coord,
            path: path.clone(),
        });
        tiles.push((path, field.tile(coord).unwrap().clone()));
    }

    let mut sun = EntityDef::new(EntityId(1), "sun");
    sun.transform = TransformDef {
        rotation: Quat::from_euler(EulerRot::YXZ, 0.6, -0.9, 0.0),
        ..TransformDef::IDENTITY
    };
    sun.components = vec![ComponentDef::Light(LightDef {
        kind: LightKind::Directional {
            illuminance: 10_000.0,
        },
        color: Rgba::WHITE,
        shadows: true,
    })];
    let map = MapDef {
        kind: MapKind::D3,
        settings: MapSettings {
            clear_color: Rgba::rgb(0.45, 0.65, 0.9),
            ..Default::default()
        },
        entities: vec![sun],
        terrain: Some(terrain),
        sky: Some(sky(SkyPreset::Aurora, EntityId(1), 16.0)),
        nav: Default::default(),
        sea: None,
    };
    (map, tiles)
}

/// A sky that moves the sun already in the map, with a short day to see it turn.
fn sky(preset: SkyPreset, sun: EntityId, start_hour: f32) -> SkyDef {
    let mut sky = SkyDef::preset(preset);
    sky.cycle.start_hour = start_hour;
    sky.cycle.day_minutes = 3.0;
    if let Some(body) = sky
        .bodies
        .iter_mut()
        .find(|body| body.kind() == SkyBodyKind::Sun)
    {
        body.light = BodyLight::Linked {
            entity: sun,
            dim: true,
            tint: true,
        };
    }
    sky
}

fn car_prefab() -> PrefabDef {
    let size = Vec3::new(1.8, 0.6, 4.0);
    let mut body = EntityDef::new(EntityId(1), "chassis");
    body.transform = TransformDef::from_translation(Vec3::Y * 0.6);
    body.components = vec![
        mesh(MeshShape::Cuboid { size }, PAINT),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size })),
        ComponentDef::RigidBody(RigidBodyDef {
            mass: MassDef::Explicit(1200.0),
            linear_damping: 0.2,
            angular_damping: 1.0,
            ..RigidBodyDef::dynamic()
        }),
    ];
    let mut entities = vec![body];
    let wheels = [
        ("wheel front left", -1.0, -1.3),
        ("wheel front right", 1.0, -1.3),
        ("wheel rear left", -1.0, 1.3),
        ("wheel rear right", 1.0, 1.3),
    ];
    for (index, (name, x, z)) in wheels.into_iter().enumerate() {
        let mut wheel = EntityDef::new(EntityId(index as u64 + 2), name);
        wheel.parent = Some(EntityId(1));
        wheel.tags = vec!["wheel".into()];
        wheel.transform = TransformDef {
            translation: Vec3::new(x, -0.25, z),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            ..TransformDef::IDENTITY
        };
        wheel.components = vec![mesh(
            MeshShape::Cylinder {
                radius: 0.35,
                height: 0.25,
            },
            RUBBER,
        )];
        entities.push(wheel);
    }
    // the wheels of the vehicle are where the cylinders are, and are shown by them
    let mut vehicle = VehicleDef::car(2.0, 2.6, 0.25, 0.35);
    for (index, wheel) in vehicle.wheels.iter_mut().enumerate() {
        wheel.visual = Some(EntityId(index as u64 + 2));
    }
    entities[0].components.push(ComponentDef::Vehicle(vehicle));
    PrefabDef {
        entities,
        ..Default::default()
    }
}

fn level() -> MapDef {
    let mut entities = Vec::new();
    let mut add = |name: &str, transform: TransformDef, components: Vec<ComponentDef>| {
        let mut entity = EntityDef::new(EntityId(entities.len() as u64 + 1), name);
        entity.transform = transform;
        entity.components = components;
        entities.push(entity);
    };

    let ground = Vec3::new(40.0, 0.2, 40.0);
    add(
        "ground",
        TransformDef::from_translation(Vec3::Y * -0.1),
        vec![
            mesh(MeshShape::Cuboid { size: ground }, GRASS),
            ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size: ground })),
            ComponentDef::RigidBody(RigidBodyDef {
                kind: BodyKind::Static,
                ..RigidBodyDef::dynamic()
            }),
        ],
    );
    add(
        "sun",
        TransformDef {
            rotation: Quat::from_euler(EulerRot::YXZ, 0.6, -0.9, 0.0),
            ..TransformDef::IDENTITY
        },
        vec![ComponentDef::Light(LightDef {
            kind: LightKind::Directional {
                illuminance: 10_000.0,
            },
            color: Rgba::WHITE,
            shadows: true,
        })],
    );
    add(
        "camera",
        TransformDef {
            translation: Vec3::new(0.0, 7.0, 16.0),
            rotation: Quat::from_rotation_x(-0.4),
            ..TransformDef::IDENTITY
        },
        vec![ComponentDef::Camera(CameraDef::Perspective { fov_y: 0.9 })],
    );
    add(
        "ball",
        TransformDef::from_translation(Vec3::new(-4.0, 6.0, 0.0)),
        vec![
            mesh(MeshShape::Sphere { radius: 0.6 }, PAINT),
            ComponentDef::Collider(ColliderDef {
                restitution: 0.8,
                ..ColliderDef::new(ColliderShape::Sphere { radius: 0.6 })
            }),
            ComponentDef::RigidBody(RigidBodyDef::dynamic()),
        ],
    );
    add(
        "pillar",
        TransformDef::from_translation(Vec3::new(5.0, 1.5, -3.0)),
        vec![
            mesh(
                MeshShape::Cylinder {
                    radius: 0.5,
                    height: 3.0,
                },
                STRIPES,
            ),
            ComponentDef::Collider(ColliderDef::new(ColliderShape::Cylinder {
                radius: 0.5,
                height: 3.0,
            })),
            ComponentDef::RigidBody(RigidBodyDef {
                kind: BodyKind::Static,
                ..RigidBodyDef::dynamic()
            }),
        ],
    );
    add(
        "trigger zone",
        TransformDef::from_translation(Vec3::new(0.0, 1.0, -8.0)),
        vec![ComponentDef::Collider(ColliderDef {
            sensor: true,
            ..ColliderDef::new(ColliderShape::Box {
                size: Vec3::new(4.0, 2.0, 4.0),
            })
        })],
    );
    // a small stack of crates
    for index in 0..6 {
        let layer = (index / 3) as f32;
        let column = (index % 3) as f32;
        add(
            &format!("crate {index}"),
            TransformDef::from_translation(Vec3::new(
                column * 1.05 - 1.0,
                0.5 + layer * 1.01,
                -4.0,
            )),
            vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
                prefab: AssetRef::new(CRATE),
                overrides: Vec::new(),
            })],
        );
    }
    MapDef {
        kind: MapKind::D3,
        settings: MapSettings {
            clear_color: Rgba::rgb(0.45, 0.65, 0.9),
            ..Default::default()
        },
        entities,
        terrain: None,
        sky: Some(SkyDef {
            clouds: Some(CloudsDef::default()),
            ..sky(SkyPreset::MilkyWay, EntityId(2), 15.0)
        }),
        nav: Default::default(),
        sea: None,
    }
}

fn sprite(image: &str, size: f32) -> ComponentDef {
    ComponentDef::Sprite(SpriteDef {
        image: AssetRef::new(image),
        color: Rgba::WHITE,
        size: Some(Vec2::splat(size)),
        flip_x: false,
        flip_y: false,
        material: None,
        ..SpriteDef::new("")
    })
}

fn box_2d_prefab() -> PrefabDef {
    let mut body = EntityDef::new(EntityId(1), "box");
    body.components = vec![
        sprite(BOX_IMAGE, 1.0),
        ComponentDef::Collider(ColliderDef::new(ColliderShape::Rect { size: Vec2::ONE })),
        ComponentDef::RigidBody(RigidBodyDef::dynamic()),
    ];
    PrefabDef {
        entities: vec![body],
        ..Default::default()
    }
}

/// Second 3d map the example switches to: the ground of the level inside a
/// ring of pillars, at dusk.
fn arena() -> MapDef {
    let mut map = level();
    map.entities
        .retain(|entity| ["ground", "sun", "camera"].contains(&entity.name.as_str()));
    map.settings.clear_color = Rgba::rgb(0.25, 0.16, 0.3);
    map.sky = Some(sky(SkyPreset::Universe, EntityId(2), 21.0));
    map.settings.ambient_brightness = 40.0;
    for index in 0..12 {
        let angle = index as f32 / 12.0 * TAU;
        let mut pillar = EntityDef::new(map.next_entity_id(), format!("pillar {index}"));
        pillar.transform =
            TransformDef::from_translation(Vec3::new(angle.cos() * 9.0, 1.5, angle.sin() * 9.0));
        pillar.components = vec![
            mesh(
                MeshShape::Cylinder {
                    radius: 0.5,
                    height: 3.0,
                },
                STRIPES,
            ),
            ComponentDef::Collider(ColliderDef::new(ColliderShape::Cylinder {
                radius: 0.5,
                height: 3.0,
            })),
            ComponentDef::RigidBody(RigidBodyDef {
                kind: BodyKind::Static,
                ..RigidBodyDef::dynamic()
            }),
        ];
        map.entities.push(pillar);
    }
    map
}

/// Side scrolling map made of a tilemap, sprites and 2d colliders.
fn level_2d() -> MapDef {
    let mut entities = Vec::new();
    let mut add = |name: &str, translation: Vec3, components: Vec<ComponentDef>| {
        let mut entity = EntityDef::new(EntityId(entities.len() as u64 + 1), name);
        entity.transform = TransformDef::from_translation(translation);
        entity.components = components;
        entities.push(entity);
    };
    let fixed = || {
        ComponentDef::RigidBody(RigidBodyDef {
            kind: BodyKind::Static,
            ..RigidBodyDef::dynamic()
        })
    };

    // rows start at the bottom, the top row of the ground is grass
    let cells = (CHUNK * CHUNK) as usize;
    let ground: Vec<u16> = (0..cells)
        .map(|index| {
            if index as u32 / CHUNK == CHUNK - 1 {
                TILE_GRASS
            } else {
                TILE_DIRT
            }
        })
        .collect();
    let mut platform = vec![EMPTY_TILE; cells];
    for column in 2..6 {
        platform[(3 * CHUNK + column) as usize] = TILE_BRICK;
    }
    let mut chunks: Vec<TileChunkDef> = (-2..2)
        .map(|x| TileChunkDef {
            position: IVec2::new(x, -1),
            tiles: ground.clone(),
        })
        .collect();
    chunks.push(TileChunkDef {
        position: IVec2::ZERO,
        tiles: platform,
    });
    add(
        "tiles",
        Vec3::ZERO,
        vec![ComponentDef::TilemapLayer(TilemapLayerDef {
            tileset: AssetRef::new(TILESET),
            tile_size: UVec2::splat(TILE),
            world_tile_size: Vec2::ONE,
            chunk_size: CHUNK,
            chunks,
            autotiles: Vec::new(),
        })],
    );
    let ground_size = Vec2::new(4.0, 1.0) * CHUNK as f32;
    add(
        "ground collider",
        Vec3::new(0.0, -ground_size.y / 2.0, 0.0),
        vec![
            ComponentDef::Collider(ColliderDef::new(ColliderShape::Rect { size: ground_size })),
            fixed(),
        ],
    );
    add(
        "platform collider",
        Vec3::new(4.0, 3.5, 0.0),
        vec![
            ComponentDef::Collider(ColliderDef::new(ColliderShape::Rect {
                size: Vec2::new(4.0, 1.0),
            })),
            fixed(),
        ],
    );
    add(
        "ball",
        Vec3::new(-3.0, 6.0, 1.0),
        vec![
            sprite(BALL_IMAGE, 1.0),
            ComponentDef::Collider(ColliderDef {
                restitution: 0.6,
                ..ColliderDef::new(ColliderShape::Circle { radius: 0.5 })
            }),
            ComponentDef::RigidBody(RigidBodyDef::dynamic()),
        ],
    );
    for (index, x) in [3.0, 4.0, 5.0].into_iter().enumerate() {
        add(
            &format!("box {index}"),
            Vec3::new(x, 4.5 + index as f32 * 1.5, 1.0),
            vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
                prefab: AssetRef::new(BOX_2D),
                overrides: Vec::new(),
            })],
        );
    }
    add(
        "camera",
        Vec3::new(0.0, 2.0, 10.0),
        vec![ComponentDef::Camera(CameraDef::Orthographic {
            height: 14.0,
        })],
    );

    MapDef {
        kind: MapKind::D2,
        settings: MapSettings {
            clear_color: Rgba::rgb(0.45, 0.65, 0.9),
            ..MapSettings::default()
        },
        entities,
        terrain: None,
        sky: None,
        nav: Default::default(),
        sea: None,
    }
}

fn write_png(root: &Path, file: &str, size: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data: Vec<u8> = (0..size * size)
        .flat_map(|index| pixel(index % size, index / size))
        .collect();
    let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&data).unwrap();
    println!("wrote {}", path.display());
}

fn write_images(root: &Path) {
    // grass, dirt / stone, brick
    write_png(root, TILESET, TILE * 2, |x, y| {
        let (u, v) = (x % TILE, y % TILE);
        let speckle = (u * 7 + v * 13) % 5 == 0;
        match (x / TILE, y / TILE) {
            (0, 0) if v < 5 => [70, 160 + 20 * u8::from(speckle), 60, 255],
            (0, 0) | (1, 0) => [120 - 15 * u8::from(speckle), 80, 50, 255],
            (0, _) => [130 + 15 * u8::from(speckle), 130, 140, 255],
            _ => {
                let mortar = v % 8 == 0 || (u + 4 * (v / 8)) % 8 == 0;
                if mortar {
                    [200, 195, 185, 255]
                } else {
                    [170, 70, 50, 255]
                }
            }
        }
    });
    write_png(root, BALL_IMAGE, 32, |x, y| {
        let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
        let distance = (dx * dx + dy * dy).sqrt();
        match distance {
            d if d > 15.5 => [0, 0, 0, 0],
            d if d > 13.0 => [120, 20, 20, 255],
            // a stripe makes the rotation visible
            _ if dy.abs() < 2.5 => [250, 240, 230, 255],
            _ => [220, 50, 50, 255],
        }
    });
    write_png(root, BOX_IMAGE, 32, |x, y| {
        let edge = x < 3 || y < 3 || x > 28 || y > 28;
        let cross = x.abs_diff(y) < 2 || (31 - x).abs_diff(y) < 2;
        if edge || cross {
            [110, 70, 30, 255]
        } else {
            [190, 140, 80, 255]
        }
    });
}

fn write(root: &Path, file: &str, text: Result<String, FormatError>) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text.unwrap()).unwrap();
    println!("wrote {}", path.display());
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/demo_world");
    let named = |name: &str, path: &str| NamedRef {
        name: name.into(),
        path: AssetRef::new(path),
    };
    let world = WorldDef {
        name: "demo".into(),
        maps: vec![
            named("level", "maps/level.map.ron"),
            named("arena", "maps/arena.map.ron"),
            named("level_2d", "maps/level_2d.map.ron"),
            named("island", "maps/island.map.ron"),
        ],
        prefabs: vec![
            named("crate", CRATE),
            named("car", "prefabs/car.prefab.ron"),
            named("box_2d", BOX_2D),
            named("boulder", BOULDER),
        ],
        materials: vec![
            named("wood", WOOD),
            named("grass", GRASS),
            named("paint", PAINT),
            named("rubber", RUBBER),
            named("stripes", STRIPES),
            named("rock", ROCK),
        ],
        documents: Vec::new(),
        default_map: Some("level".into()),
        collision_layers: vec!["default".into()],
        languages: vec!["en".into()],
        fallback_fonts: Vec::new(),
        compress_textures: true,
        audio: Default::default(),
        imports: Default::default(),
    };
    write(&root, "demo.world.ron", world.to_ron());
    write(&root, "maps/level.map.ron", level().to_ron());
    write(&root, "maps/arena.map.ron", arena().to_ron());
    write(&root, "maps/level_2d.map.ron", level_2d().to_ron());
    let (island, tiles) = island();
    write(&root, "maps/island.map.ron", island.to_ron());
    for (path, tile) in tiles {
        let file = root.join(path.as_str());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, tile.to_bytes().unwrap()).unwrap();
    }
    write(&root, BOULDER, boulder_prefab().to_ron());
    write(
        &root,
        ROCK,
        material(Rgba::rgb(0.42, 0.4, 0.38), 0.85, 0.0).to_ron(),
    );
    write(&root, BOX_2D, box_2d_prefab().to_ron());
    write_images(&root);
    write(&root, CRATE, crate_prefab().to_ron());
    write(&root, "prefabs/car.prefab.ron", car_prefab().to_ron());
    write(
        &root,
        WOOD,
        material(Rgba::rgb(0.45, 0.28, 0.12), 0.8, 0.0).to_ron(),
    );
    write(
        &root,
        GRASS,
        material(Rgba::rgb(0.2, 0.45, 0.15), 0.95, 0.0).to_ron(),
    );
    write(
        &root,
        PAINT,
        material(Rgba::rgb(0.8, 0.1, 0.1), 0.3, 0.6).to_ron(),
    );
    write(
        &root,
        RUBBER,
        material(Rgba::rgb(0.03, 0.03, 0.03), 0.9, 0.0).to_ron(),
    );
    write(&root, STRIPES, stripes().to_ron());
    write(
        &root,
        STRIPES_SHADER,
        Ok(include_str!("stripes.wesl").to_owned()),
    );
}
