//! Writes maps that load a project far heavier than its own map does, for
//! `tools/bench.sh`. The target folder links to the files of the source project,
//! what is generated lives in the `stress` folders next to them:
//!
//! `cargo run --release -p mge_runtime --example write_stress_world -- <world file> <target folder>`
//!
//! Every map comes in the sizes `s`, `m` and `l`: `open` (generated land with
//! painted layers, scatter, clouds, fog and sea), `crowd` (animated characters),
//! `physics` (bodies and baked colliders), `trees` (models with detail levels)
//! and `particles`. A map whose source entity is missing is left out.

use std::path::{Path, PathBuf};

use bevy::math::{IVec2, Vec2, Vec3};
use mge_runtime::format::*;
use mge_runtime::terrain::{GenerateSettings, Landscape, Rng, TerrainField, generate::generate};

const SIZES: [&str; 3] = ["s", "m", "l"];
const FOLDER: &str = "stress";
/// How far the tiles of `open_l` are kept around the camera, 7 tiles.
const OPEN_LOAD_DISTANCE: f32 = 448.0;
/// Folders of a world the generated documents are written into.
const OWN: [&str; 4] = ["maps", "prefabs", "materials", "terrain"];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(world_file), Some(target)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: write_stress_world <world file> <target folder>");
        std::process::exit(2);
    };
    let world_file = PathBuf::from(world_file);
    let source = world_file.parent().unwrap().to_owned();
    let target = PathBuf::from(target);
    std::fs::create_dir_all(&target).unwrap();
    mirror(&source, &target, &world_file);

    let mut world = WorldDef::from_ron(&std::fs::read_to_string(&world_file).unwrap()).unwrap();
    let name = world
        .default_map
        .clone()
        .unwrap_or_else(|| world.maps[0].name.clone());
    let path = world
        .maps
        .iter()
        .find(|map| map.name == name)
        .unwrap()
        .path
        .clone();
    let base =
        MapDef::from_ron(&std::fs::read_to_string(source.join(path.as_str())).unwrap()).unwrap();
    let ground = ground(&source, &base);

    let rock = format!("materials/{FOLDER}/rock.mat.ron");
    let boulder = format!("prefabs/{FOLDER}/boulder.prefab.ron");
    let tuft = format!("prefabs/{FOLDER}/tuft.prefab.ron");
    let smoke = format!("{FOLDER}/effects/smoke.effect.ron");
    let material = MaterialDef::Standard(StandardMaterialDef {
        base_color: Rgba::rgb(0.42, 0.4, 0.38),
        perceptual_roughness: 0.9,
        ..Default::default()
    });
    write(&target, &rock, material.to_ron().unwrap().as_bytes());
    let shapes = [
        (&boulder, MeshShape::Sphere { radius: 0.6 }),
        (
            &tuft,
            MeshShape::Cuboid {
                size: Vec3::new(0.15, 0.5, 0.15),
            },
        ),
    ];
    for (path, shape) in shapes {
        let mut entity = EntityDef::new(EntityId(1), "part");
        entity.components = vec![ComponentDef::Mesh(MeshDef {
            shape,
            material: Some(AssetRef::new(rock.clone())),
            cast_shadows: true,
        })];
        let prefab = PrefabDef {
            entities: vec![entity],
            ..Default::default()
        };
        write(&target, path, prefab.to_ron().unwrap().as_bytes());
    }
    let mut effect = EffectDef::default();
    for emitter in &mut effect.emitters {
        emitter.rate = 200.0;
        emitter.max_particles = 1000;
        emitter.looping = true;
    }
    write(&target, &smoke, effect.to_ron().unwrap().as_bytes());
    world.materials.push(NamedRef {
        name: "stress_rock".into(),
        path: AssetRef::new(rock.clone()),
    });
    for (name, path) in [("stress_boulder", &boulder), ("stress_tuft", &tuft)] {
        world.prefabs.push(NamedRef {
            name: name.into(),
            path: AssetRef::new(path.clone()),
        });
    }

    let find = |name: &str| {
        base.entities
            .iter()
            .find(|entity| entity.name == name)
            .cloned()
    };
    let (tree, car, person) = (find("tree"), find("car"), find("person"));
    // lights stay, the sky may be linked to one of them
    let lights: Vec<EntityDef> = base
        .entities
        .iter()
        .filter(|entity| entity.parent.is_none())
        .filter(|entity| {
            entity
                .components
                .iter()
                .any(|part| matches!(part, ComponentDef::Light(_)))
        })
        .cloned()
        .collect();
    let empty = MapDef {
        entities: lights.clone(),
        ..base.clone()
    };

    let mut maps: Vec<(String, MapDef)> = Vec::new();
    for (index, size) in SIZES.into_iter().enumerate() {
        if let Some(person) = &person {
            let count = [25, 100, 400][index];
            let mut map = empty.clone();
            map.entities
                .extend(grid(person, count, 3.0, 0.0, &ground, 1000));
            maps.push((format!("crowd_{size}"), map));
        }
        if let Some(tree) = &tree {
            let count = [50, 200, 800][index];
            let mut map = empty.clone();
            map.entities.extend(grid(
                tree,
                count,
                240.0 / (count as f32).sqrt(),
                0.0,
                &ground,
                1000,
            ));
            maps.push((format!("trees_{size}"), map));
        }
        {
            let count = [100, 500, 2000][index];
            let mut body = EntityDef::new(EntityId(0), "crate");
            body.components = vec![
                ComponentDef::Mesh(MeshDef {
                    shape: MeshShape::Cuboid { size: Vec3::ONE },
                    material: Some(AssetRef::new(rock.clone())),
                    cast_shadows: true,
                }),
                ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size: Vec3::ONE })),
                ComponentDef::RigidBody(RigidBodyDef::dynamic()),
            ];
            let mut map = empty.clone();
            map.entities
                .extend(grid(&body, count, 2.5, 2.0, &ground, 1000));
            if let Some(car) = &car {
                map.entities
                    .extend(grid(car, count / 10, 9.0, 12.0, &ground, 100_000));
            }
            maps.push((format!("physics_{size}"), map));
        }
        {
            let count = [20, 100, 400][index];
            let mut emitter = EntityDef::new(EntityId(0), "smoke");
            emitter.components = vec![ComponentDef::ParticleEmitter(ParticleEmitterDef {
                effect: Some(AssetRef::new(smoke.clone())),
                ..Default::default()
            })];
            let mut map = empty.clone();
            map.entities
                .extend(grid(&emitter, count, 4.0, 1.0, &ground, 1000));
            maps.push((format!("particles_{size}"), map));
        }
        if let Some(layers) = base.terrain.as_ref().map(|terrain| terrain.layers.clone()) {
            let name = format!("open_{size}");
            let edge = [8, 16, 24][index];
            let kinds = vec![
                tree.as_ref().and_then(|tree| kind_of(tree, 40)),
                Some((scatter("boulder", &boulder, 150.0), 60)),
                Some((scatter("tuft", &tuft, 60.0), 300)),
            ];
            let kinds: Vec<_> = kinds.into_iter().flatten().collect();
            let mut terrain = open(&target, &name, edge, layers, &kinds);
            // the big one is too much to hold at once: its tiles come and go
            if size == "l" {
                terrain.load_distance = OPEN_LOAD_DISTANCE;
            }
            let mut map = MapDef {
                terrain: Some(terrain),
                ..empty.clone()
            };
            if let Some(sky) = &mut map.sky {
                sky.clouds = Some(CloudsDef::default());
                sky.fog = Some(SkyFogDef::default());
            }
            map.sea = Some(SeaDef {
                level: 6.0,
                ..Default::default()
            });
            maps.push((name, map));
        }
    }

    for (name, mut map) in maps {
        // every map owns its tiles under the name the editor saves them as
        for tile in map
            .terrain
            .iter_mut()
            .flat_map(|terrain| &mut terrain.tiles)
        {
            let own = TerrainDef::tile_path(&name, tile.coord);
            if tile.path != own {
                let bytes = std::fs::read(source.join(tile.path.as_str())).unwrap();
                write(&target, own.as_str(), &bytes);
                tile.path = own;
            }
        }
        let path = format!("maps/{FOLDER}/{name}.map.ron");
        println!("{name}: {} entities", map.entities.len());
        write(&target, &path, map.to_ron().unwrap().as_bytes());
        world.maps.push(NamedRef {
            name,
            path: AssetRef::new(path),
        });
    }
    let file = target.join("stress.world.ron");
    std::fs::write(&file, world.to_ron().unwrap()).unwrap();
    println!("wrote {}", file.display());
}

/// Links everything of the source project but its world file into the target.
///
/// The folders of `OWN` are made and what they hold is linked, a document
/// only finds what it refers to from one of the folders a world keeps them in.
fn mirror(source: &Path, target: &Path, world_file: &Path) {
    for entry in std::fs::read_dir(source).unwrap().flatten() {
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from == world_file || entry.file_name() == FOLDER {
            continue;
        }
        if !from.is_dir() || !OWN.iter().any(|name| entry.file_name() == *name) {
            link(&from, &to);
            continue;
        }
        // never write through a link into the source project
        if to.is_symlink() {
            std::fs::remove_file(&to).unwrap();
        }
        std::fs::create_dir_all(&to).unwrap();
        for child in std::fs::read_dir(&from).unwrap().flatten() {
            link(&child.path(), &to.join(child.file_name()));
        }
    }
}

fn link(from: &Path, to: &Path) {
    if to.symlink_metadata().is_ok() {
        return;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).unwrap();
    #[cfg(not(unix))]
    panic!(
        "links are only made on unix: {} -> {}",
        from.display(),
        to.display()
    );
}

/// The land of the source map, for the height of what is placed on it.
fn ground(source: &Path, map: &MapDef) -> TerrainField {
    let Some(terrain) = &map.terrain else {
        return TerrainField::new(&TerrainDef::default());
    };
    let mut field = TerrainField::new(terrain);
    for tile in &terrain.tiles {
        let bytes = std::fs::read(source.join(tile.path.as_str())).unwrap();
        field.load(tile.coord, TerrainTile::from_bytes(&bytes).unwrap());
    }
    field
}

/// Copies of an entity in a square around the origin, `lift` above the land.
fn grid(
    entity: &EntityDef,
    count: usize,
    step: f32,
    lift: f32,
    ground: &TerrainField,
    first_id: u64,
) -> Vec<EntityDef> {
    let edge = (count as f32).sqrt().ceil() as usize;
    (0..count)
        .map(|index| {
            let mut copy = entity.clone();
            let cell = Vec2::new((index % edge) as f32, (index / edge) as f32);
            let at = (cell - (edge as f32 - 1.0) * 0.5) * step;
            let height = ground.height_at(at).unwrap_or(0.0) + lift;
            copy.id = EntityId(first_id + index as u64);
            copy.name = format!("{}_{index}", entity.name);
            copy.parent = None;
            copy.transform.translation = Vec3::new(at.x, height, at.y);
            copy
        })
        .collect()
}

fn scatter(name: &str, source: &str, cull_distance: f32) -> ScatterKindDef {
    ScatterKindDef {
        name: name.into(),
        source: Some(AssetRef::new(source)),
        cull_distance,
        ..Default::default()
    }
}

/// The model of an entity as a kind of scatter, with its detail levels.
fn kind_of(entity: &EntityDef, per_tile: usize) -> Option<(ScatterKindDef, usize)> {
    let model = entity.components.iter().find_map(|part| match part {
        ComponentDef::Model(model) => Some(model.source.clone()),
        _ => None,
    })?;
    let lod = entity.components.iter().find_map(|part| match part {
        ComponentDef::Lod(lod) => Some(lod.asset.clone()),
        _ => None,
    });
    let kind = ScatterKindDef {
        name: entity.name.clone(),
        source: Some(model),
        cull_distance: 400.0,
        scale_min: 2.0,
        scale_max: 3.5,
        lod,
        ..Default::default()
    };
    Some((kind, per_tile))
}

/// Generated hills of `edge` tiles a side: every layer painted somewhere and
/// `kinds` scattered with their count per tile. Writes the tiles.
fn open(
    target: &Path,
    map: &str,
    edge: i32,
    mut layers: Vec<TerrainLayerDef>,
    kinds: &[(ScatterKindDef, usize)],
) -> TerrainDef {
    // the shader blends up to eight, the source layers are used again to get there
    let own = layers.len().max(1);
    while layers.len() < MAX_TERRAIN_LAYERS && !layers.is_empty() {
        let mut again = layers[layers.len() % own].clone();
        again.name = format!("layer {}", layers.len() + 1);
        layers.push(again);
    }
    let mut terrain = TerrainDef {
        layers,
        scatter: kinds.iter().map(|(kind, _)| kind.clone()).collect(),
        ..Default::default()
    };
    let mut field = TerrainField::new(&terrain);
    let settings = GenerateSettings {
        landscape: Landscape::Hills,
        seed: 11,
        height: 40.0,
        feature_size: 160.0,
        tiles: IVec2::splat(edge),
        ..Default::default()
    };
    generate(&mut field, &settings);

    let samples = terrain.cells as usize + 1;
    let cell = terrain.tile_size / terrain.cells as f32;
    let count = terrain.layers.len();
    let mut rng = Rng(23);
    for coord in field.coords() {
        let origin = field.origin(coord);
        let tile = field.tile_mut(coord).unwrap();
        tile.layer_ids = (0..count as u8).collect();
        tile.weights = vec![0; count * samples * samples];
        for z in 0..samples {
            for x in 0..samples {
                // a function of the place, so the tiles agree along their edges
                let at = origin + Vec2::new(x as f32, z as f32) * cell;
                let mut shares = [0.0_f32; MAX_TERRAIN_LAYERS];
                for (layer, share) in shares.iter_mut().enumerate().take(count) {
                    let phase = layer as f32 * 1.7;
                    let wave = (at.x * 0.021 + phase).sin() * (at.y * 0.017 - phase * 0.6).cos();
                    *share = (wave - 0.15).max(0.0).powi(2);
                }
                shares[0] += 0.02;
                let sum: f32 = shares.iter().sum();
                for (layer, share) in shares.iter().enumerate().take(count) {
                    let index = layer * samples * samples + x + z * samples;
                    tile.weights[index] = (share / sum * 255.0).round() as u8;
                }
            }
        }
        tile.instances.clear();
        for (kind, (_, per_tile)) in kinds.iter().enumerate() {
            for _ in 0..*per_tile {
                tile.instances.push(ScatterInstance {
                    kind: kind as u16,
                    x: rng.next_f32() * terrain.tile_size,
                    z: rng.next_f32() * terrain.tile_size,
                    yaw: rng.next_f32() * std::f32::consts::TAU,
                    scale: 0.8 + rng.next_f32() * 0.4,
                });
            }
        }
        let path = TerrainDef::tile_path(map, coord);
        write(target, path.as_str(), &tile.to_bytes().unwrap());
        terrain.tiles.push(TerrainTileRef { coord, path });
    }
    terrain
}

fn write(root: &Path, file: &str, bytes: &[u8]) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}
