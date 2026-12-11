//! Projects the start window can create.

use std::{
    f32::consts::TAU,
    fs,
    path::{Path, PathBuf},
};

use bevy::math::{EulerRot, IVec2, Quat, UVec2, Vec2, Vec3};
use mge_format::*;
use mge_runtime::terrain::{
    Brush, BrushEdit, GenerateSettings, Landscape, Rng, TerrainField, brush, generate::generate,
};

use crate::game_crate::Game;
use crate::project::{EFFECT_EXTENSION, Project, WORLD_EXTENSION};
use crate::vfx_edit::{STARTERS, starter};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Pixels of one tile in a tileset.
const TILE: u32 = 16;
/// Tiles along one side of a tilemap chunk.
const CHUNK: u32 = 8;
// tileset indices, row major from the top left
const TILE_GRASS: u16 = 0;
const TILE_DIRT: u16 = 1;
const TILE_STONE: u16 = 2;
const TILE_BRICK: u16 = 3;

const TILESET: &str = "assets/2d/tiles.png";
const BALL_IMAGE: &str = "assets/2d/ball.png";
const BOX_IMAGE: &str = "assets/2d/box.png";
const COIN_IMAGE: &str = "assets/2d/coin.png";
const COIN_SHEET: &str = "sprites/coin.sheet.ron";
const SKY_BLUE: [f32; 3] = [0.45, 0.65, 0.9];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Template {
    Blank3d,
    Blank2d,
    Primitives3d,
    Sample2d,
    TerrainIsland,
    PhysicsPlayground,
    Greybox,
    TopDown2d,
    Incremental,
    Multiplayer,
}

impl Template {
    pub const ALL: [Template; 10] = [
        Template::Blank3d,
        Template::Blank2d,
        Template::Primitives3d,
        Template::Sample2d,
        Template::TerrainIsland,
        Template::PhysicsPlayground,
        Template::Greybox,
        Template::TopDown2d,
        Template::Incremental,
        Template::Multiplayer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Template::Blank3d => "Blank 3D",
            Template::Blank2d => "Blank 2D",
            Template::Primitives3d => "3D Starter",
            Template::Sample2d => "2D Platformer",
            Template::TerrainIsland => "Terrain Island",
            Template::PhysicsPlayground => "Physics Playground",
            Template::Greybox => "First Person Greybox",
            Template::TopDown2d => "Top Down 2D",
            Template::Incremental => "Incremental",
            Template::Multiplayer => "Multiplayer",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Template::Blank3d => "An empty 3D map with a sun.",
            Template::Blank2d => "An empty 2D map.",
            Template::Primitives3d => "A lit scene of simple shapes with a camera and a sky.",
            Template::Sample2d => "A side view level with a tilemap, sprites and 2D physics.",
            Template::TerrainIsland => {
                "A generated island with painted layers, boulders and a sky."
            }
            Template::PhysicsPlayground => "Ramps, crates, dominoes and bouncing balls.",
            Template::Greybox => {
                "A blocked out level with stairs, walls and a camera at eye height."
            }
            Template::TopDown2d => "A walled room seen from above, without gravity.",
            Template::Incremental => {
                "An idle game: a table of generators, a hud, texts in two languages, saves."
            }
            Template::Multiplayer => {
                "A server and its clients: everybody walks a player around the same map."
            }
        }
    }

    pub fn kind(self) -> MapKind {
        match self {
            Template::Blank2d | Template::Sample2d | Template::TopDown2d => MapKind::D2,
            _ => MapKind::D3,
        }
    }

    /// Name of the picture and of the folder the pictures are made from.
    pub fn slug(self) -> &'static str {
        match self {
            Template::Blank3d => "blank_3d",
            Template::Blank2d => "blank_2d",
            Template::Primitives3d => "primitives_3d",
            Template::Sample2d => "sample_2d",
            Template::TerrainIsland => "terrain_island",
            Template::PhysicsPlayground => "physics_playground",
            Template::Greybox => "greybox",
            Template::TopDown2d => "top_down_2d",
            Template::Incremental => "incremental",
            Template::Multiplayer => "multiplayer",
        }
    }

    /// Picture of the template as a png.
    pub fn preview(self) -> &'static [u8] {
        match self {
            Template::Blank3d => include_bytes!("../assets/templates/blank_3d.png"),
            Template::Blank2d => include_bytes!("../assets/templates/blank_2d.png"),
            Template::Primitives3d => include_bytes!("../assets/templates/primitives_3d.png"),
            Template::Sample2d => include_bytes!("../assets/templates/sample_2d.png"),
            Template::TerrainIsland => include_bytes!("../assets/templates/terrain_island.png"),
            Template::PhysicsPlayground => {
                include_bytes!("../assets/templates/physics_playground.png")
            }
            Template::Greybox => include_bytes!("../assets/templates/greybox.png"),
            Template::TopDown2d => include_bytes!("../assets/templates/top_down_2d.png"),
            Template::Incremental => include_bytes!("../assets/templates/incremental.png"),
            Template::Multiplayer => include_bytes!("../assets/templates/multiplayer.png"),
        }
    }
}

/// Folder name made from what the user typed.
pub fn folder_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_owned()
}

/// Why no project can be created in `root`, if anything.
pub fn check(root: &Path) -> std::result::Result<(), String> {
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if name.is_empty() {
        return Err("The project needs a name".into());
    }
    match root.parent() {
        Some(parent) if parent.is_dir() => {}
        _ => return Err("The location does not exist".into()),
    }
    if root.is_file() {
        return Err(format!("{} is a file", root.display()));
    }
    let empty = fs::read_dir(root).map_or(true, |mut entries| entries.next().is_none());
    if !empty {
        return Err(format!(
            "{} already exists and is not empty",
            root.display()
        ));
    }
    Ok(())
}

/// Writes the project of `template` into the empty or missing folder `root`.
pub fn create(template: Template, root: &Path) -> Result {
    check(root)?;
    let existed = root.exists();
    let made = fill(template, root);
    // a project half written would be refused as not empty next time
    if made.is_err() {
        let _ = fs::remove_dir_all(root);
        if existed {
            let _ = fs::create_dir(root);
        }
    }
    made
}

fn fill(template: Template, root: &Path) -> Result {
    fs::create_dir_all(root)?;
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the folder has no name")?
        .to_owned();
    let mut pack = Pack::new(&name);
    match template {
        Template::Blank3d => {
            // the editor itself knows what an empty project looks like
            let mut project = Project::open(root)?;
            for name in STARTERS {
                project.add_effect(name, starter(name).unwrap_or_default())?;
            }
            return Ok(());
        }
        Template::Blank2d => pack.map("main", map(MapKind::D2, Scene::default(), None)),
        Template::Primitives3d | Template::Incremental => primitives(&mut pack),
        Template::Multiplayer => {
            primitives(&mut pack);
            player(&mut pack);
        }
        Template::Sample2d => platformer(&mut pack),
        Template::TerrainIsland => island(&mut pack),
        Template::PhysicsPlayground => playground(&mut pack),
        Template::Greybox => greybox(&mut pack),
        Template::TopDown2d => top_down(&mut pack),
    }
    for name in STARTERS {
        pack.effect(name, starter(name).unwrap_or_default());
    }
    pack.write(root)?;
    if template == Template::Incremental {
        incremental(root)?;
    }
    Ok(())
}

/// The data and the interfaces of an incremental game, on top of the scene.
fn incremental(root: &Path) -> Result {
    const INTERFACES: [(&str, &str); 2] = [
        ("hud", include_str!("../assets/incremental/hud.ui.ron")),
        (
            "welcome_back",
            include_str!("../assets/incremental/welcome_back.ui.ron"),
        ),
    ];
    let mut project = Project::open(root)?;
    crate::incremental::add(&mut project)?;
    for (name, text) in INTERFACES {
        let at = project.add_interface(name)?;
        let doc = &mut project.interfaces[at];
        doc.def = UiDef::decode(text.as_bytes())?;
        doc.touch();
    }
    // the hud names keys of a game that walks, this one earns by hand
    if let Some(at) = project.text("game") {
        let doc = &mut project.texts[at];
        if let Some(entry) = doc
            .def
            .entries
            .iter_mut()
            .find(|entry| entry.key == "hud.keys")
        {
            entry
                .texts
                .insert("en".to_owned(), "Space earns a coin".to_owned());
            entry
                .texts
                .insert("de".to_owned(), "Leertaste bringt eine Münze".to_owned());
            doc.touch();
        }
    }
    project.save()?;
    Ok(())
}

/// Writes a crate for the game of the new project in `root` next to it.
pub fn add_game(template: Template, root: &Path, title: &str) -> Result {
    let project = Project::open(root)?;
    let map = project.maps.first().ok_or("the project has no map")?;
    crate::game_crate::create(&crate::game_crate::Plan {
        project: root,
        title,
        map: &map.name,
        kind: template.kind(),
        game: match template {
            Template::Incremental => Game::Incremental,
            Template::Multiplayer => Game::Multiplayer,
            _ => Game::Plain,
        },
    })?;
    Ok(())
}

/// Files of a project before they are written.
struct Pack {
    world: WorldDef,
    texts: Vec<(String, std::result::Result<String, FormatError>)>,
    tiles: Vec<(AssetRef, mge_format::TerrainTile)>,
    images: Vec<(&'static str, image::RgbaImage)>,
}

fn named(name: &str, path: &str) -> NamedRef {
    NamedRef {
        name: name.into(),
        path: AssetRef::new(path),
    }
}

fn material_path(name: &str) -> String {
    format!("materials/{name}.mat.ron")
}

fn prefab_path(name: &str) -> String {
    format!("prefabs/{name}.prefab.ron")
}

impl Pack {
    fn new(name: &str) -> Self {
        Self {
            world: WorldDef {
                name: name.into(),
                maps: Vec::new(),
                prefabs: Vec::new(),
                materials: Vec::new(),
                documents: Vec::new(),
                default_map: None,
                collision_layers: vec!["default".into()],
                languages: vec![mge_format::DEFAULT_LANGUAGE.into()],
                fallback_fonts: Vec::new(),
                compress_textures: true,
                audio: Default::default(),
                imports: Default::default(),
            },
            texts: Vec::new(),
            tiles: Vec::new(),
            images: Vec::new(),
        }
    }

    fn map(&mut self, name: &str, def: MapDef) {
        let path = format!("maps/{name}.map.ron");
        self.world.maps.push(named(name, &path));
        self.world.default_map.get_or_insert_with(|| name.into());
        self.texts.push((path, def.to_ron()));
    }

    fn material(&mut self, name: &str, color: [f32; 3], roughness: f32, metallic: f32) {
        let path = material_path(name);
        self.world.materials.push(named(name, &path));
        let def = MaterialDef::Standard(StandardMaterialDef {
            base_color: Rgba::rgb(color[0], color[1], color[2]),
            perceptual_roughness: roughness,
            metallic,
            ..Default::default()
        });
        self.texts.push((path, def.to_ron()));
    }

    fn prefab(&mut self, name: &str, mut body: EntityDef) {
        let path = prefab_path(name);
        self.world.prefabs.push(named(name, &path));
        body.id = EntityId(1);
        let def = PrefabDef {
            entities: vec![body],
            ..Default::default()
        };
        self.texts.push((path, def.to_ron()));
    }

    fn sheet(&mut self, name: &str, path: &str, def: mge_format::SpriteSheetDef) {
        self.world.documents.push(named(name, path));
        self.texts.push((path.into(), def.to_ron()));
    }

    fn effect(&mut self, name: &str, def: EffectDef) {
        let path = format!("vfx/{name}{EFFECT_EXTENSION}");
        self.world.documents.push(named(name, &path));
        self.texts.push((path, def.to_ron()));
    }

    fn image(&mut self, path: &'static str, size: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) {
        let image = image::RgbaImage::from_fn(size, size, |x, y| image::Rgba(pixel(x, y)));
        self.images.push((path, image));
    }

    fn write(self, root: &Path) -> Result {
        let file = |path: &str| -> Result<PathBuf> {
            let file = root.join(path);
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)?;
            }
            Ok(file)
        };
        for folder in ["assets", "maps", "prefabs", "materials"] {
            fs::create_dir_all(root.join(folder))?;
        }
        for (path, text) in self.texts {
            fs::write(file(&path)?, text?)?;
        }
        for (path, tile) in self.tiles {
            fs::write(file(path.as_str())?, tile.to_bytes()?)?;
        }
        for (path, image) in self.images {
            image.save(file(path)?)?;
        }
        let world = format!("{}{WORLD_EXTENSION}", self.world.name);
        fs::write(root.join(world), self.world.to_ron()?)?;
        Ok(())
    }
}

/// Entities of a map.
#[derive(Default)]
struct Scene {
    entities: Vec<EntityDef>,
}

impl Scene {
    fn add(
        &mut self,
        name: &str,
        transform: TransformDef,
        components: Vec<ComponentDef>,
    ) -> EntityId {
        let id = EntityId(self.entities.len() as u64 + 1);
        let mut entity = EntityDef::new(id, name);
        entity.transform = transform;
        entity.components = components;
        self.entities.push(entity);
        id
    }

    fn sun(&mut self) -> EntityId {
        self.add(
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
        )
    }

    fn camera(&mut self, name: &str, at: Vec3, pitch: f32) {
        self.add(
            name,
            TransformDef {
                translation: at,
                rotation: Quat::from_rotation_x(pitch),
                ..TransformDef::IDENTITY
            },
            vec![ComponentDef::Camera(CameraDef::Perspective { fov_y: 0.9 })],
        );
    }

    /// A box that does not move, with a collider of its size.
    fn block(&mut self, name: &str, at: Vec3, size: Vec3, material: &str) {
        self.add(name, at_point(at), solid(size, material));
    }
}

fn at_point(at: Vec3) -> TransformDef {
    TransformDef::from_translation(at)
}

fn mesh(shape: MeshShape, material: &str) -> ComponentDef {
    ComponentDef::Mesh(MeshDef {
        shape,
        material: Some(AssetRef::new(material_path(material))),
        cast_shadows: true,
    })
}

fn fixed() -> ComponentDef {
    ComponentDef::RigidBody(RigidBodyDef {
        kind: BodyKind::Static,
        ..RigidBodyDef::dynamic()
    })
}

fn dynamic() -> ComponentDef {
    ComponentDef::RigidBody(RigidBodyDef::dynamic())
}

fn collider(shape: ColliderShape) -> ComponentDef {
    ComponentDef::Collider(ColliderDef::new(shape))
}

fn bouncy(shape: ColliderShape, restitution: f32) -> ComponentDef {
    ComponentDef::Collider(ColliderDef {
        restitution,
        ..ColliderDef::new(shape)
    })
}

fn solid(size: Vec3, material: &str) -> Vec<ComponentDef> {
    vec![
        mesh(MeshShape::Cuboid { size }, material),
        collider(ColliderShape::Box { size }),
        fixed(),
    ]
}

fn instance(prefab: &str) -> Vec<ComponentDef> {
    vec![ComponentDef::PrefabInstance(PrefabInstanceDef {
        prefab: AssetRef::new(prefab_path(prefab)),
        overrides: Vec::new(),
    })]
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

/// A sky whose sun drives the light already in the map.
fn sky(preset: SkyPreset, sun: EntityId, hour: f32) -> SkyDef {
    let mut sky = SkyDef::preset(preset);
    sky.cycle.start_hour = hour;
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

fn map(kind: MapKind, scene: Scene, sky: Option<SkyDef>) -> MapDef {
    MapDef {
        kind,
        settings: MapSettings {
            clear_color: Rgba::rgb(SKY_BLUE[0], SKY_BLUE[1], SKY_BLUE[2]),
            ..Default::default()
        },
        entities: scene.entities,
        terrain: None,
        sky,
        nav: Default::default(),
        sea: None,
    }
}

/// What every player of a game over a network is.
fn player(pack: &mut Pack) {
    pack.material("player", [0.9, 0.45, 0.1], 0.5, 0.0);
    let mut body = EntityDef::new(EntityId(1), "player");
    body.components = vec![mesh(
        MeshShape::Capsule {
            radius: 0.5,
            height: 1.0,
        },
        "player",
    )];
    pack.prefab("player", body);
}

fn primitives(pack: &mut Pack) {
    pack.material("ground", [0.32, 0.36, 0.3], 0.95, 0.0);
    pack.material("red", [0.85, 0.2, 0.18], 0.45, 0.0);
    pack.material("blue", [0.2, 0.42, 0.9], 0.3, 0.0);
    pack.material("yellow", [0.95, 0.75, 0.15], 0.5, 0.0);
    pack.material("green", [0.25, 0.7, 0.35], 0.5, 0.0);
    pack.material("metal", [0.8, 0.8, 0.82], 0.25, 1.0);

    let mut scene = Scene::default();
    let sun = scene.sun();
    scene.camera("camera", Vec3::new(0.0, 5.0, 12.0), -0.35);
    scene.block(
        "ground",
        Vec3::Y * -0.1,
        Vec3::new(30.0, 0.2, 30.0),
        "ground",
    );
    scene.add(
        "cube",
        TransformDef {
            translation: Vec3::new(-3.2, 0.75, 0.5),
            rotation: Quat::from_rotation_y(0.5),
            ..TransformDef::IDENTITY
        },
        vec![mesh(
            MeshShape::Cuboid {
                size: Vec3::splat(1.5),
            },
            "red",
        )],
    );
    scene.add(
        "sphere",
        at_point(Vec3::new(0.0, 1.0, 0.0)),
        vec![mesh(MeshShape::Sphere { radius: 1.0 }, "blue")],
    );
    scene.add(
        "cylinder",
        at_point(Vec3::new(3.2, 1.0, 0.5)),
        vec![mesh(
            MeshShape::Cylinder {
                radius: 0.7,
                height: 2.0,
            },
            "yellow",
        )],
    );
    scene.add(
        "capsule",
        at_point(Vec3::new(-1.6, 1.0, -3.0)),
        vec![mesh(
            MeshShape::Capsule {
                radius: 0.5,
                height: 1.0,
            },
            "green",
        )],
    );
    scene.add(
        "ball",
        at_point(Vec3::new(1.8, 0.6, -3.0)),
        vec![mesh(MeshShape::Sphere { radius: 0.6 }, "metal")],
    );
    for step in 0..3 {
        let size = 1.0 - step as f32 * 0.25;
        scene.add(
            &format!("stack {step}"),
            TransformDef {
                translation: Vec3::new(5.5, step as f32 * 0.85 + size / 2.0, -2.5),
                rotation: Quat::from_rotation_y(step as f32 * 0.4),
                ..TransformDef::IDENTITY
            },
            vec![mesh(
                MeshShape::Cuboid {
                    size: Vec3::splat(size),
                },
                "metal",
            )],
        );
    }
    pack.map(
        "main",
        map(
            MapKind::D3,
            scene,
            Some(sky(SkyPreset::ClearDay, sun, 14.0)),
        ),
    );
}

fn playground(pack: &mut Pack) {
    pack.material("ground", [0.3, 0.32, 0.36], 0.9, 0.0);
    pack.material("wood", [0.45, 0.28, 0.12], 0.8, 0.0);
    pack.material("paint", [0.8, 0.1, 0.1], 0.3, 0.6);
    pack.material("ramp", [0.9, 0.6, 0.15], 0.6, 0.0);
    pack.material("domino", [0.92, 0.92, 0.9], 0.4, 0.0);

    let mut body = EntityDef::new(EntityId(1), "crate");
    body.tags = vec!["pushable".into()];
    body.components = vec![
        mesh(MeshShape::Cuboid { size: Vec3::ONE }, "wood"),
        collider(ColliderShape::Box { size: Vec3::ONE }),
        ComponentDef::RigidBody(RigidBodyDef {
            mass: MassDef::Explicit(20.0),
            ..RigidBodyDef::dynamic()
        }),
    ];
    pack.prefab("crate", body);

    let mut scene = Scene::default();
    let sun = scene.sun();
    scene.camera("camera", Vec3::new(0.0, 6.0, 15.0), -0.35);
    scene.block(
        "ground",
        Vec3::Y * -0.1,
        Vec3::new(40.0, 0.2, 40.0),
        "ground",
    );
    let ramp = Vec3::new(4.0, 0.3, 7.0);
    scene.add(
        "ramp",
        TransformDef {
            translation: Vec3::new(-5.0, 1.6, -1.0),
            rotation: Quat::from_rotation_x(0.45),
            ..TransformDef::IDENTITY
        },
        solid(ramp, "ramp"),
    );
    for (index, x) in [-6.0, -5.0, -4.0].into_iter().enumerate() {
        scene.add(
            &format!("ball {index}"),
            at_point(Vec3::new(x, 5.0 + index as f32, -3.5)),
            vec![
                mesh(MeshShape::Sphere { radius: 0.45 }, "paint"),
                bouncy(ColliderShape::Sphere { radius: 0.45 }, 0.8),
                dynamic(),
            ],
        );
    }
    // a pyramid of crates to knock over
    let mut crates = 0;
    for row in 0..4 {
        for column in 0..4 - row {
            let x = column as f32 * 1.05 + row as f32 * 0.525;
            scene.add(
                &format!("crate {crates}"),
                at_point(Vec3::new(1.5 + x, 0.5 + row as f32, 0.0)),
                instance("crate"),
            );
            crates += 1;
        }
    }
    let domino = Vec3::new(0.9, 1.8, 0.2);
    for index in 0..10 {
        // the row bends around the pyramid
        let angle = index as f32 / 10.0 * TAU * 0.3;
        scene.add(
            &format!("domino {index}"),
            TransformDef {
                translation: Vec3::new(-2.0 + angle.sin() * 7.0, 0.9, 7.0 - angle.cos() * 3.0),
                rotation: Quat::from_rotation_y(-angle),
                ..TransformDef::IDENTITY
            },
            vec![
                mesh(MeshShape::Cuboid { size: domino }, "domino"),
                collider(ColliderShape::Box { size: domino }),
                dynamic(),
            ],
        );
    }
    pack.map(
        "main",
        map(
            MapKind::D3,
            scene,
            Some(sky(SkyPreset::ClearDay, sun, 10.0)),
        ),
    );
}

fn greybox(pack: &mut Pack) {
    pack.material("floor", [0.42, 0.43, 0.45], 0.9, 0.0);
    pack.material("wall", [0.7, 0.71, 0.73], 0.85, 0.0);
    pack.material("accent", [0.95, 0.5, 0.15], 0.6, 0.0);

    let mut scene = Scene::default();
    scene.sun();
    // a camera at eye height stands in for the player
    scene.camera("player", Vec3::new(0.0, 1.7, 9.0), 0.0);
    scene.block("floor", Vec3::Y * -0.1, Vec3::new(24.0, 0.2, 24.0), "floor");
    let walls = [
        (
            "wall north",
            Vec3::new(0.0, 1.5, -12.0),
            Vec3::new(24.0, 3.0, 0.4),
        ),
        (
            "wall south",
            Vec3::new(0.0, 1.5, 12.0),
            Vec3::new(24.0, 3.0, 0.4),
        ),
        (
            "wall west",
            Vec3::new(-12.0, 1.5, 0.0),
            Vec3::new(0.4, 3.0, 24.0),
        ),
        (
            "wall east",
            Vec3::new(12.0, 1.5, 0.0),
            Vec3::new(0.4, 3.0, 24.0),
        ),
        // a wall with a doorway in the middle of the room
        (
            "divider left",
            Vec3::new(-7.0, 1.5, 2.0),
            Vec3::new(10.0, 3.0, 0.4),
        ),
        (
            "divider right",
            Vec3::new(7.0, 1.5, 2.0),
            Vec3::new(10.0, 3.0, 0.4),
        ),
        ("lintel", Vec3::new(0.0, 2.6, 2.0), Vec3::new(4.0, 0.8, 0.4)),
    ];
    for (name, at, size) in walls {
        scene.block(name, at, size, "wall");
    }
    for step in 0..8 {
        let height = (step + 1) as f32 * 0.25;
        scene.block(
            &format!("step {step}"),
            Vec3::new(-8.0, height / 2.0, -2.0 - step as f32 * 0.5),
            Vec3::new(3.0, height, 0.5),
            "accent",
        );
    }
    scene.block(
        "platform",
        Vec3::new(-5.0, 1.9, -9.0),
        Vec3::new(9.0, 0.2, 6.0),
        "accent",
    );
    for (index, x) in [-2.0, 2.0, 6.0].into_iter().enumerate() {
        scene.add(
            &format!("pillar {index}"),
            at_point(Vec3::new(x, 1.5, -5.0)),
            vec![
                mesh(
                    MeshShape::Cylinder {
                        radius: 0.4,
                        height: 3.0,
                    },
                    "wall",
                ),
                collider(ColliderShape::Cylinder {
                    radius: 0.4,
                    height: 3.0,
                }),
                fixed(),
            ],
        );
    }
    for (index, at) in [
        Vec3::new(4.0, 0.5, 6.0),
        Vec3::new(5.2, 0.5, 6.3),
        Vec3::new(4.5, 1.5, 6.1),
    ]
    .into_iter()
    .enumerate()
    {
        scene.block(&format!("cover {index}"), at, Vec3::ONE, "accent");
    }
    let mut def = map(MapKind::D3, scene, None);
    def.settings.clear_color = Rgba::rgb(0.62, 0.68, 0.76);
    def.settings.ambient_brightness = 300.0;
    pack.map("main", def);
}

fn island(pack: &mut Pack) {
    pack.material("grass", [0.2, 0.45, 0.15], 0.95, 0.0);
    pack.material("rock", [0.42, 0.4, 0.38], 0.85, 0.0);

    let mut boulder = EntityDef::new(EntityId(1), "boulder");
    boulder.transform = at_point(Vec3::Y * 0.3);
    boulder.components = vec![
        mesh(MeshShape::Sphere { radius: 0.7 }, "rock"),
        collider(ColliderShape::Sphere { radius: 0.7 }),
        fixed(),
    ];
    pack.prefab("boulder", boulder);

    let layer = |name: &str| TerrainLayerDef {
        name: name.into(),
        material: Some(AssetRef::new(material_path(name))),
        ..Default::default()
    };
    let mut terrain = TerrainDef {
        layers: vec![layer("grass"), layer("rock")],
        scatter: vec![ScatterKindDef {
            name: "boulder".into(),
            source: Some(AssetRef::new(prefab_path("boulder"))),
            ..Default::default()
        }],
        ..Default::default()
    };
    // the same steps the terraform workspace does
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
    for at in [Vec2::new(30.0, 20.0), Vec2::new(-25.0, -30.0)] {
        brush::apply(&mut field, boulders, wide, at, 0.1, &mut rng);
    }
    for coord in field.coords() {
        let path = TerrainDef::tile_path("island", coord);
        terrain.tiles.push(TerrainTileRef {
            coord,
            path: path.clone(),
        });
        if let Some(tile) = field.tile(coord) {
            pack.tiles.push((path, tile.clone()));
        }
    }

    let mut scene = Scene::default();
    let sun = scene.sun();
    let mut def = map(
        MapKind::D3,
        scene,
        Some(sky(SkyPreset::ClearDay, sun, 16.0)),
    );
    def.terrain = Some(terrain);
    def.sea = Some(mge_format::SeaDef {
        level: 1.5,
        look: crate::water_presets::Preset::Tropical.look(),
    });
    pack.map("island", def);
}

/// Grass, dirt, stone and brick tiles.
fn tileset(pack: &mut Pack) {
    pack.image(TILESET, TILE * 2, |x, y| {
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
}

/// A ball and a crate, with the prefab of the crate.
fn sprites(pack: &mut Pack, damping: f32) {
    pack.image(BALL_IMAGE, 32, |x, y| {
        let (dx, dy) = (x as f32 - 15.5, y as f32 - 15.5);
        match (dx * dx + dy * dy).sqrt() {
            d if d > 15.5 => [0, 0, 0, 0],
            d if d > 13.0 => [120, 20, 20, 255],
            // a stripe makes the rotation visible
            _ if dy.abs() < 2.5 => [250, 240, 230, 255],
            _ => [220, 50, 50, 255],
        }
    });
    pack.image(BOX_IMAGE, 32, |x, y| {
        let edge = x < 3 || y < 3 || x > 28 || y > 28;
        let cross = x.abs_diff(y) < 2 || (31 - x).abs_diff(y) < 2;
        if edge || cross {
            [110, 70, 30, 255]
        } else {
            [190, 140, 80, 255]
        }
    });
    let mut body = EntityDef::new(EntityId(1), "box");
    body.components = vec![
        sprite(BOX_IMAGE, 1.0),
        collider(ColliderShape::Rect { size: Vec2::ONE }),
        ComponentDef::RigidBody(RigidBodyDef {
            linear_damping: damping,
            angular_damping: damping,
            ..RigidBodyDef::dynamic()
        }),
    ];
    pack.prefab("box", body);
}

/// A coin that turns, four frames in a sheet.
fn coin(pack: &mut Pack) {
    use mge_format::{FrameDef, GridDef, SpriteAnimDef, SpriteSheetDef};
    // how wide the coin is in each frame
    const TURN: [f32; 4] = [1.0, 0.7, 0.25, 0.7];
    pack.image(COIN_IMAGE, 32, |x, y| {
        let frame = (y / 16 * 2 + x / 16) as usize;
        let (dx, dy) = ((x % 16) as f32 - 7.5, (y % 16) as f32 - 7.5);
        match ((dx / TURN[frame]).powi(2) + dy * dy).sqrt() {
            d if d > 7.0 => [0, 0, 0, 0],
            d if d > 5.5 => [170, 110, 20, 255],
            _ => [250, 200, 60, 255],
        }
    });
    let frames = (0..4u32)
        .map(|index| FrameDef {
            name: format!("coin_{index}"),
            rect: [index % 2 * 16, index / 2 * 16, 16, 16],
            ..Default::default()
        })
        .collect();
    let spin = SpriteAnimDef {
        name: "spin".into(),
        frames: vec![0, 1, 2, 3],
        fps: 8.0,
        ..Default::default()
    };
    let def = SpriteSheetDef {
        image: AssetRef::new(COIN_IMAGE),
        image_size: UVec2::splat(32),
        frames,
        animations: vec![spin],
        grid: Some(GridDef {
            cell: UVec2::splat(16),
            ..Default::default()
        }),
        pixels_per_unit: 16.0,
        pixelated: true,
    };
    pack.sheet("coin", COIN_SHEET, def);
}

fn tilemap(chunks: Vec<TileChunkDef>) -> Vec<ComponentDef> {
    vec![ComponentDef::TilemapLayer(TilemapLayerDef {
        tileset: AssetRef::new(TILESET),
        tile_size: UVec2::splat(TILE),
        world_tile_size: Vec2::ONE,
        chunk_size: CHUNK,
        chunks,
        autotiles: Vec::new(),
    })]
}

fn wall_2d(scene: &mut Scene, name: &str, at: Vec2, size: Vec2) {
    scene.add(
        name,
        at_point(at.extend(0.0)),
        vec![collider(ColliderShape::Rect { size }), fixed()],
    );
}

fn platformer(pack: &mut Pack) {
    tileset(pack);
    sprites(pack, 0.0);
    coin(pack);

    // rows start at the bottom, the top row of the ground is grass
    let cells = (CHUNK * CHUNK) as usize;
    let ground: Vec<u16> = (0..cells as u32)
        .map(|index| {
            if index / CHUNK == CHUNK - 1 {
                TILE_GRASS
            } else {
                TILE_DIRT
            }
        })
        .collect();
    let mut chunks: Vec<TileChunkDef> = (-2..2)
        .map(|x| TileChunkDef {
            position: IVec2::new(x, -1),
            tiles: ground.clone(),
        })
        .collect();
    // platforms as (chunk, row, first column, last column)
    let platforms = [(0, 3, 2, 5), (-1, 5, 1, 4), (-2, 2, 3, 6)];
    for (chunk, row, from, to) in platforms {
        let mut tiles = vec![EMPTY_TILE; cells];
        for column in from..=to {
            tiles[(row * CHUNK + column) as usize] = TILE_BRICK;
        }
        chunks.push(TileChunkDef {
            position: IVec2::new(chunk, 0),
            tiles,
        });
    }

    let mut scene = Scene::default();
    scene.add("tiles", TransformDef::IDENTITY, tilemap(chunks));
    let ground_size = Vec2::new(4.0, 1.0) * CHUNK as f32;
    wall_2d(
        &mut scene,
        "ground collider",
        Vec2::new(0.0, -ground_size.y / 2.0),
        ground_size,
    );
    for (index, (chunk, row, from, to)) in platforms.into_iter().enumerate() {
        let width = (to - from + 1) as f32;
        let left = (chunk * CHUNK as i32) as f32 + from as f32;
        wall_2d(
            &mut scene,
            &format!("platform collider {index}"),
            Vec2::new(left + width / 2.0, row as f32 + 0.5),
            Vec2::new(width, 1.0),
        );
    }
    scene.add(
        "ball",
        at_point(Vec3::new(-3.0, 8.0, 1.0)),
        vec![
            sprite(BALL_IMAGE, 1.0),
            bouncy(ColliderShape::Circle { radius: 0.5 }, 0.6),
            dynamic(),
        ],
    );
    // the coins turn out of step
    for (index, x) in [-6.5, -5.0, -3.5].into_iter().enumerate() {
        scene.add(
            &format!("coin {index}"),
            at_point(Vec3::new(x, 6.7, 1.0)),
            vec![
                ComponentDef::Sprite(SpriteDef {
                    sheet: Some(AssetRef::new(COIN_SHEET)),
                    frame: "coin_0".into(),
                    ..SpriteDef::new("")
                }),
                ComponentDef::SpriteAnimator(mge_format::SpriteAnimatorDef {
                    animation: "spin".into(),
                    random_start: true,
                    ..Default::default()
                }),
            ],
        );
    }
    for (index, x) in [3.0, 4.0, 5.0].into_iter().enumerate() {
        scene.add(
            &format!("box {index}"),
            at_point(Vec3::new(x, 4.5 + index as f32 * 1.5, 1.0)),
            instance("box"),
        );
    }
    scene.add(
        "camera",
        at_point(Vec3::new(0.0, 2.0, 10.0)),
        vec![ComponentDef::Camera(CameraDef::Orthographic {
            height: 14.0,
        })],
    );
    pack.map("level", map(MapKind::D2, scene, None));
}

fn top_down(pack: &mut Pack) {
    tileset(pack);
    // without gravity things only stop when they are damped
    sprites(pack, 4.0);

    // a room of 16 by 16 tiles around the origin
    let side = CHUNK as i32 * 2;
    let tile = |x: i32, y: i32| {
        let border = x == 0 || y == 0 || x == side - 1 || y == side - 1;
        let lawn = (4..9).contains(&x) && (9..13).contains(&y);
        let path = x == 11 && (1..8).contains(&y);
        if border {
            TILE_BRICK
        } else if lawn {
            TILE_GRASS
        } else if path {
            TILE_DIRT
        } else {
            TILE_STONE
        }
    };
    let mut chunks = Vec::new();
    for chunk_y in 0..2 {
        for chunk_x in 0..2 {
            let tiles = (0..CHUNK as i32 * CHUNK as i32)
                .map(|index| {
                    tile(
                        chunk_x * CHUNK as i32 + index % CHUNK as i32,
                        chunk_y * CHUNK as i32 + index / CHUNK as i32,
                    )
                })
                .collect();
            chunks.push(TileChunkDef {
                position: IVec2::new(chunk_x - 1, chunk_y - 1),
                tiles,
            });
        }
    }

    let mut scene = Scene::default();
    scene.add("tiles", TransformDef::IDENTITY, tilemap(chunks));
    let half = side as f32 / 2.0;
    let long = Vec2::new(side as f32, 1.0);
    let tall = Vec2::new(1.0, side as f32);
    wall_2d(&mut scene, "wall north", Vec2::new(0.0, half - 0.5), long);
    wall_2d(&mut scene, "wall south", Vec2::new(0.0, 0.5 - half), long);
    wall_2d(&mut scene, "wall west", Vec2::new(0.5 - half, 0.0), tall);
    wall_2d(&mut scene, "wall east", Vec2::new(half - 0.5, 0.0), tall);
    scene.add(
        "player",
        at_point(Vec3::new(0.0, -2.0, 1.0)),
        vec![
            sprite(BALL_IMAGE, 1.0),
            collider(ColliderShape::Circle { radius: 0.5 }),
            ComponentDef::RigidBody(RigidBodyDef {
                linear_damping: 4.0,
                angular_damping: 4.0,
                ..RigidBodyDef::dynamic()
            }),
        ],
    );
    let boxes = [
        (-4.0, -4.0),
        (-3.0, -4.0),
        (-3.5, -3.0),
        (4.5, 3.5),
        (2.0, 5.0),
    ];
    for (index, (x, y)) in boxes.into_iter().enumerate() {
        scene.add(
            &format!("box {index}"),
            at_point(Vec3::new(x, y, 1.0)),
            instance("box"),
        );
    }
    scene.add(
        "camera",
        at_point(Vec3::new(0.0, 0.0, 10.0)),
        vec![ComponentDef::Camera(CameraDef::Orthographic {
            height: 18.0,
        })],
    );
    let mut def = map(MapKind::D2, scene, None);
    def.settings.clear_color = Rgba::rgb(0.08, 0.08, 0.1);
    def.settings.gravity = Vec3::ZERO;
    pack.map("room", def);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_folders() {
        assert_eq!(folder_name("My Game"), "my_game");
        assert_eq!(folder_name("  Space -- Race!  "), "space_--_race");
        assert_eq!(folder_name("äö"), "");
        assert_eq!(folder_name("a  b"), "a_b");
    }

    /// Compiles what `add_game` writes, that takes minutes:
    /// `cargo test -p mge_editor the_game_crates_compile -- --ignored`
    #[test]
    #[ignore]
    fn the_game_crates_compile() {
        let base = std::env::temp_dir().join(format!("mge_game_crates_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let target = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/game_crates"
        ));
        for template in [
            Template::Blank3d,
            Template::Blank2d,
            Template::Incremental,
            Template::Multiplayer,
        ] {
            let root = base.join(template.slug());
            create(template, &root).unwrap();
            add_game(template, &root, "A Game").unwrap();
            let status = std::process::Command::new("cargo")
                // the feature for hot patching has to compile too
                .args(["check", "--features", "hotpatch"])
                .current_dir(crate::game_crate::folder(&root))
                .env("CARGO_TARGET_DIR", target)
                .env_remove("CARGO_MANIFEST_DIR")
                .status()
                .unwrap();
            assert!(status.success(), "{template:?}");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn every_template_opens_as_a_project() {
        let base = std::env::temp_dir().join(format!("mge_templates_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        for template in Template::ALL {
            let root = base.join(template.slug());
            create(template, &root).unwrap();
            assert!(Project::is_project(&root), "{template:?}");
            let project = Project::open(&root).unwrap();
            assert_eq!(project.maps.len(), 1, "{template:?}");
            assert_eq!(project.maps[0].def.kind, template.kind(), "{template:?}");
            let effects: Vec<&str> = project
                .effects
                .iter()
                .map(|doc| doc.name.as_str())
                .collect();
            assert_eq!(effects, STARTERS, "{template:?}");
            // a second project does not fit into the same folder
            assert!(create(template, &root).is_err());
        }
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn previews_are_pictures() {
        for template in Template::ALL {
            let picture = image::load_from_memory(template.preview()).unwrap();
            assert!(picture.width() > 0, "{template:?}");
        }
    }
}
