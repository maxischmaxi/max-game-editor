use std::collections::BTreeMap;

use bevy_math::{IVec2, UVec2, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    AssetRef, ColliderDef, Document, DocumentKind, EntityId, LodDef, PropertyValue, Rgba,
    RigidBodyDef, TransformDef,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityDef {
    pub id: EntityId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub parent: Option<EntityId>,
    #[serde(default)]
    pub transform: TransformDef,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub properties: BTreeMap<String, PropertyValue>,
    #[serde(default)]
    pub components: Vec<ComponentDef>,
}

impl EntityDef {
    pub fn new(id: EntityId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            parent: None,
            transform: TransformDef::IDENTITY,
            tags: Vec::new(),
            properties: BTreeMap::new(),
            components: Vec::new(),
        }
    }

    /// Calls `visit` for every reference to another entity, the parent is not one.
    pub fn visit_entities(&mut self, visit: &mut dyn FnMut(&mut Option<EntityId>)) {
        for value in self.properties.values_mut() {
            value.visit_entities(visit);
        }
        for component in &mut self.components {
            match component {
                ComponentDef::Game(game) => {
                    for value in game.fields.values_mut() {
                        value.visit_entities(visit);
                    }
                }
                ComponentDef::Behavior(behavior) => {
                    for value in behavior.values.values_mut() {
                        value.visit_entities(visit);
                    }
                }
                ComponentDef::FollowCamera(camera) => visit(&mut camera.target),
                ComponentDef::Follow2d(camera) => visit(&mut camera.target),
                ComponentDef::PathFollower(follower) => visit(&mut follower.path),
                ComponentDef::Joint(joint) => visit(&mut joint.other),
                ComponentDef::Vehicle(vehicle) => {
                    for wheel in &mut vehicle.wheels {
                        visit(&mut wheel.visual);
                    }
                }
                _ => {}
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ComponentDef {
    Model(ModelDef),
    Mesh(MeshDef),
    Sprite(SpriteDef),
    TilemapLayer(TilemapLayerDef),
    Light(LightDef),
    Camera(CameraDef),
    Collider(ColliderDef),
    RigidBody(RigidBodyDef),
    PrefabInstance(PrefabInstanceDef),
    /// Detail levels of the model on the same entity.
    Lod(LodDef),
    /// Blurs what is out of focus for the camera on the same entity.
    DepthOfField(DepthOfFieldDef),
    /// Animates the model on the same entity.
    Animator(crate::AnimatorRefDef),
    /// A component of the game, see [`crate::SchemaDef`].
    Game(GameComponentDef),
    /// A named spot or area for game logic.
    Marker(MarkerDef),
    /// Lets the player point at and click the entity.
    Interactable(InteractableDef),
    /// Reports what enters and leaves the sensor colliders of the entity.
    Trigger(TriggerDef),
    /// Plays a sound where the entity is.
    AudioSource(crate::AudioSourceDef),
    /// The ears of the player. Without one the camera hears.
    AudioListener,
    /// Plays a particle effect where the entity is.
    ParticleEmitter(crate::ParticleEmitterDef),
    /// Makes the entity a body that walks. It brings its own collider.
    CharacterController(crate::CharacterControllerDef),
    /// Makes the camera on the same entity follow another entity.
    FollowCamera(crate::FollowCameraDef),
    /// Makes the camera on the same entity of a 2d map follow another entity.
    Follow2d(crate::Follow2dDef),
    /// Changes the navigation mesh inside a box.
    NavModifier(crate::NavModifierDef),
    /// Cuts a hole into the navigation mesh while the game runs.
    NavObstacle(crate::NavObstacleDef),
    ReverbZone(crate::ReverbZoneDef),
    /// Makes the entity walk the navigation mesh.
    NavAgent(crate::NavAgentDef),
    /// Lets the entity see and hear others.
    Perception(crate::PerceptionDef),
    /// A curve through points other entities move along.
    Path(crate::PathDef),
    /// Moves the entity along a path.
    PathFollower(crate::PathFollowerDef),
    Water(crate::WaterDef),
    /// An image projected onto what lies under the entity.
    Decal(crate::DecalDef),
    /// Plays the animations of the sprite's sheet.
    SpriteAnimator(crate::SpriteAnimatorDef),
    /// A box in which surfaces mirror what is seen from its middle.
    ReflectionProbe(crate::ReflectionProbeDef),
    /// A grid of points that light matte surfaces by what is around them.
    LightVolume(crate::LightVolumeDef),
    /// A box filled with fog.
    FogVolume(crate::FogVolumeDef),
    /// Lets the entity decide by itself what it does, by a behavior tree.
    Behavior(crate::BehaviorRefDef),
    /// Joins the body of the entity to another one.
    Joint(crate::JointDef),
    /// Makes the body of the entity drive on wheels.
    Vehicle(crate::VehicleDef),
    /// Lets the bones of a model fall.
    Ragdoll(crate::RagdollDef),
}

/// Reports what enters and leaves the sensor colliders of the entity.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggerDef {
    /// Free name the game tells zones apart by, like `shop`.
    pub name: String,
    /// Only entities with one of these tags count. Empty lets everything in.
    pub tags: Vec<String>,
    /// Stops reporting after the first entity entered.
    pub once: bool,
}

/// Lets the player point at and click the entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InteractableDef {
    pub enabled: bool,
    /// Farthest the camera may be away, 0 for any distance.
    pub max_distance: f32,
    pub shape: InteractShape,
    /// Light added to the entity while it is pointed at.
    pub highlight: Option<Rgba>,
    pub cursor: InteractCursor,
    /// Clicks per second while the button is held, 0 for none.
    pub repeat: f32,
    /// Text for the game to show, like a tooltip.
    pub hint: String,
}

impl Default for InteractableDef {
    fn default() -> Self {
        Self {
            enabled: true,
            max_distance: 0.0,
            shape: InteractShape::Visual,
            highlight: Some(Rgba::rgb(0.25, 0.25, 0.25)),
            cursor: InteractCursor::Pointer,
            repeat: 0.0,
            hint: String::new(),
        }
    }
}

/// What of the entity is pointed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InteractShape {
    /// Its meshes and sprites.
    #[default]
    Visual,
    /// Its colliders.
    Collider,
}

/// The mouse cursor over the entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InteractCursor {
    Default,
    #[default]
    Pointer,
    Grab,
}

/// A named spot or area for game logic. Not visible in the game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkerDef {
    /// What the spot is for, like `player_start`. The game looks markers up by it.
    pub kind: String,
    pub shape: MarkerShape,
    /// Colour in the editor.
    pub color: Rgba,
}

impl Default for MarkerDef {
    fn default() -> Self {
        Self {
            kind: String::new(),
            shape: MarkerShape::Point,
            color: Rgba::rgb(0.3, 0.9, 0.5),
        }
    }
}

/// The room a marker takes, in the space of its entity.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MarkerShape {
    Point,
    Box { size: Vec3 },
    Sphere { radius: f32 },
}

/// The values of a component the game registered, by field name.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GameComponentDef {
    /// Short type name, or the whole path when the short one is taken,
    /// matches [`crate::ComponentSchema::name`].
    pub name: String,
    pub fields: BTreeMap<String, PropertyValue>,
}

/// A scene of a gltf file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelDef {
    pub source: AssetRef,
    #[serde(default)]
    pub scene: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MeshShape {
    Cuboid {
        size: Vec3,
    },
    Sphere {
        radius: f32,
    },
    Capsule {
        radius: f32,
        height: f32,
    },
    Cylinder {
        radius: f32,
        height: f32,
    },
    Plane {
        size: Vec2,
    },
    /// A single mesh primitive of a gltf file.
    Asset {
        source: AssetRef,
        mesh: u32,
        primitive: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshDef {
    pub shape: MeshShape,
    /// `None` renders with the default material.
    #[serde(default)]
    pub material: Option<AssetRef>,
    #[serde(default = "default_true")]
    pub cast_shadows: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpriteDef {
    pub image: AssetRef,
    #[serde(default)]
    pub color: Rgba,
    /// Size in world units, `None` uses the image size.
    #[serde(default)]
    pub size: Option<Vec2>,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
    /// Custom 2d material, `None` uses the default sprite rendering.
    #[serde(default)]
    pub material: Option<AssetRef>,
    /// The sheet the sprite takes its frame from, `image` is unused then.
    #[serde(default)]
    pub sheet: Option<AssetRef>,
    /// Name of the frame in the sheet.
    #[serde(default)]
    pub frame: String,
    /// Where the sprite is held instead of the pivot of its frame, 0 to 1 from the bottom left.
    #[serde(default)]
    pub anchor: Option<Vec2>,
    #[serde(default)]
    pub draw: crate::SpriteDraw,
}

impl SpriteDef {
    /// A sprite that shows a whole image.
    pub fn new(image: impl Into<AssetRef>) -> Self {
        Self {
            image: image.into(),
            color: Rgba::WHITE,
            size: None,
            flip_x: false,
            flip_y: false,
            material: None,
            sheet: None,
            frame: String::new(),
            anchor: None,
            draw: crate::SpriteDraw::Normal,
        }
    }
}

/// Marks a tile slot without a tile.
pub const EMPTY_TILE: u16 = u16::MAX;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TileChunkDef {
    /// Position in chunk coordinates.
    pub position: IVec2,
    /// Row major tileset indices starting at the bottom row, `chunk_size * chunk_size`
    /// entries. An index counts the tiles of the tileset image from its top left.
    pub tiles: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TilemapLayerDef {
    pub tileset: AssetRef,
    /// Size of one tile inside the tileset image in pixels.
    pub tile_size: UVec2,
    /// Size of one tile in world units.
    pub world_tile_size: Vec2,
    /// Edge length of a chunk in tiles.
    pub chunk_size: u32,
    #[serde(default)]
    pub chunks: Vec<TileChunkDef>,
    /// Sets of tiles that join up with their neighbours.
    #[serde(default)]
    pub autotiles: Vec<crate::AutotileDef>,
}

impl TilemapLayerDef {
    /// Chunk position and index inside the chunk of a tile position.
    fn locate(&self, cell: IVec2) -> Option<(IVec2, usize)> {
        let size = i32::try_from(self.chunk_size)
            .ok()
            .filter(|size| *size > 0)?;
        let chunk = cell.div_euclid(IVec2::splat(size));
        let local = cell.rem_euclid(IVec2::splat(size));
        Some((chunk, (local.y * size + local.x) as usize))
    }

    /// Tileset index at a tile position, [`EMPTY_TILE`] where nothing is placed.
    pub fn tile(&self, cell: IVec2) -> u16 {
        self.locate(cell)
            .and_then(|(position, index)| {
                let chunk = self
                    .chunks
                    .iter()
                    .find(|chunk| chunk.position == position)?;
                chunk.tiles.get(index).copied()
            })
            .unwrap_or(EMPTY_TILE)
    }

    /// Places a tile, [`EMPTY_TILE`] removes it. Chunks are added and dropped as needed.
    /// Returns whether the layer changed.
    pub fn set_tile(&mut self, cell: IVec2, tile: u16) -> bool {
        let Some((position, index)) = self.locate(cell) else {
            return false;
        };
        let count = (self.chunk_size as usize).pow(2);
        let found = self
            .chunks
            .iter()
            .position(|chunk| chunk.position == position);
        let slot = match found {
            Some(slot) => slot,
            None if tile == EMPTY_TILE => return false,
            None => {
                self.chunks.push(TileChunkDef {
                    position,
                    tiles: vec![EMPTY_TILE; count],
                });
                self.chunks.len() - 1
            }
        };
        let chunk = &mut self.chunks[slot];
        chunk.tiles.resize(count, EMPTY_TILE);
        if chunk.tiles[index] == tile {
            return false;
        }
        chunk.tiles[index] = tile;
        if chunk.tiles.iter().all(|tile| *tile == EMPTY_TILE) {
            self.chunks.remove(slot);
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LightKind {
    Directional {
        illuminance: f32,
    },
    Point {
        intensity: f32,
        range: f32,
    },
    Spot {
        intensity: f32,
        range: f32,
        inner_angle: f32,
        outer_angle: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LightDef {
    pub kind: LightKind,
    #[serde(default)]
    pub color: Rgba,
    #[serde(default)]
    pub shadows: bool,
}

/// A camera placement. The game decides whether and how to use it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum CameraDef {
    Perspective { fov_y: f32 },
    Orthographic { height: f32 },
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, bevy_reflect::Reflect,
)]
pub enum DofMode {
    /// Cheap separable blur.
    #[default]
    Gaussian,
    /// Hexagonal highlights, costs more.
    Bokeh,
}

/// Depth of field of a perspective camera.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[serde(default)]
pub struct DepthOfFieldDef {
    /// Gaussian is a cheap blur, bokeh has hexagonal highlights and costs more.
    pub mode: DofMode,
    /// Distance that is in focus.
    #[reflect(@crate::inspect::Min(0.01), @crate::inspect::Speed(0.05), @crate::inspect::Label("focus distance"))]
    pub focal_distance: f32,
    /// F-stops, smaller values blur more.
    #[reflect(@crate::inspect::Min(0.01), @crate::inspect::Label("aperture"))]
    pub aperture_f_stops: f32,
    /// Larger sensors blur more.
    #[reflect(@crate::inspect::Min(0.0001), @crate::inspect::Unit { scale: 1000.0, suffix: " mm" }, @crate::inspect::Speed(0.1))]
    pub sensor_height: f32,
    /// Largest blur in pixels.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.5))]
    pub max_blur: f32,
    /// Everything further away is blurred as if it were this far, 0 is unlimited.
    #[reflect(@crate::inspect::Min(0.0), @crate::inspect::Speed(0.5))]
    pub max_depth: f32,
}

impl Default for DepthOfFieldDef {
    fn default() -> Self {
        Self {
            mode: DofMode::Gaussian,
            focal_distance: 10.0,
            aperture_f_stops: 1.0,
            sensor_height: 0.01866,
            max_blur: 64.0,
            max_depth: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum OverridePatch {
    Transform(TransformDef),
    /// Replaces the component of the same variant or adds it.
    Component(ComponentDef),
    Property(String, PropertyValue),
    /// The target and its children are left out.
    Removed,
    /// An entity the prefab does not have, its id is the target. Without a
    /// parent it hangs below the instance like the roots of the prefab.
    Added(Box<EntityDef>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefabOverride {
    /// Instances of prefabs nested in the prefab, outermost first, the target
    /// is inside the last of them. Empty for an entity of the prefab itself.
    #[serde(default)]
    pub path: Vec<EntityId>,
    /// Entity inside the prefab.
    pub target: EntityId,
    pub patch: OverridePatch,
}

impl PrefabOverride {
    pub fn new(target: EntityId, patch: OverridePatch) -> Self {
        Self {
            path: Vec::new(),
            target,
            patch,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefabInstanceDef {
    pub prefab: AssetRef,
    #[serde(default)]
    pub overrides: Vec<PrefabOverride>,
}

/// Reusable entity tree. Entities without a parent become children of the
/// entity the prefab is spawned on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PrefabDef {
    /// A variant is its base with `overrides`, `entities` are its own on top.
    #[serde(default)]
    pub base: Option<AssetRef>,
    #[serde(default)]
    pub overrides: Vec<PrefabOverride>,
    #[serde(default)]
    pub entities: Vec<EntityDef>,
}

impl Document for PrefabDef {
    const KIND: DocumentKind = DocumentKind::Prefab;
}

fn default_true() -> bool {
    true
}
