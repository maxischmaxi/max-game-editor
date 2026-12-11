//! Properties of the selected entity, or of the map when nothing is selected.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use bevy::math::{EulerRot, Quat, UVec2, Vec2, Vec3};
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AssetRef, AutotileDef, BodyKind, CameraDef, ColliderAssetDef, ColliderDef, ColliderShape,
    ComponentDef, DepthOfFieldDef, EMPTY_TILE, EntityDef, EntityId, InteractCursor, InteractShape,
    InteractableDef, LightDef, LightKind, LodAssetDef, LodDef, LookDef, MapKind, MarkerDef,
    MarkerShape, MassDef, MeshDef, MeshShape, ModelDef, OverridePatch, PrefabInstanceDef,
    PrefabOverride, PropertyValue, Rgba, RigidBodyDef, SchemaDef, SpriteDef, TileInk,
    TilemapLayerDef, TransformDef, TriggerDef,
};

use super::{fields, material, reflect::reflect_ui};
use crate::{
    project::{MapDoc, Project},
    state::{Editor, TileTool},
    theme,
};

/// Edge length a tile is drawn with in the palette.
const PALETTE_TILE: f32 = 32.0;
const PROPERTY_TYPE_WIDTH: f32 = 60.0;

/// Project files the pickers offer, by kind.
pub(super) struct Catalog<'a> {
    pub materials: Vec<&'a str>,
    pub models: Vec<&'a str>,
    pub images: Vec<&'a str>,
    pub shaders: Vec<&'a str>,
    pub prefabs: &'a [MapDoc],
    pub colliders: Vec<&'a str>,
    pub animators: Vec<&'a str>,
    pub behaviors: Vec<&'a str>,
    /// The behavior trees that are open, for the keys an entity can start with.
    pub behavior_docs: &'a [crate::project::BehaviorDoc],
    /// Trees whose file could not be read, they are not asked for again.
    pub unreadable: Option<&'a std::collections::HashSet<AssetRef>>,
    /// Sound cues first, then sound files.
    pub sounds: Vec<&'a str>,
    pub effects: Vec<&'a str>,
    pub sheets: Vec<&'a str>,
    pub sheet_docs: &'a [crate::project::SheetDoc],
    /// The sheet the sprite of the selected entity takes its frame from.
    pub sprite_sheet: Option<&'a mge_format::SpriteSheetDef>,
    /// The sound the editor plays right now.
    pub playing: Option<&'a str>,
    /// Every file below `assets`.
    pub files: &'a [String],
    /// What the game registered.
    pub schema: Option<&'a SchemaDef>,
    /// Entities of the inspected map, for fields that point at one.
    pub entities: Vec<(EntityId, &'a str)>,
    /// Kinds the markers of the inspected map have, sorted.
    pub marker_kinds: Vec<&'a str>,
    /// The navigation areas of the inspected map.
    pub nav_areas: Vec<&'a str>,
    /// The entities of the inspected map that have a path.
    pub paths: Vec<(EntityId, &'a str)>,
    /// The points of the selected path are edited in the viewport.
    pub editing_path: bool,
    /// Water reads the depth behind it in the viewport.
    pub water_depth: bool,
    /// Pictures of the images the decals of the selected entity show.
    pub decal_pictures: Vec<(AssetRef, crate::thumbnails::Picture)>,
    /// The selected entity shows something.
    pub visible: bool,
    /// The selected entity has a collider.
    pub solid: bool,
    /// The selected entity has a sensor collider.
    pub sensor: bool,
    /// The entity has a rigid body or a collider.
    pub physical: bool,
    /// The entity has a camera.
    pub camera: bool,
    /// The entity has a rigid body.
    pub body: bool,
    /// The entity has a character controller.
    pub walks: bool,
    /// Model of the inspected entity.
    pub model: Option<(AssetRef, u32)>,
    /// File the detail levels of the inspected entity are made from, a model or a mesh.
    pub lod_model: Option<(AssetRef, u32)>,
    /// Prefab the inspected entity places, with the distance its picture takes
    /// over at, whether one is baked right now and how it is baked.
    pub lod_prefab: Option<(AssetRef, Option<f32>, bool, crate::impostor::Setup)>,
    /// Component index of the collider the gizmo moves.
    pub grabbed: Option<usize>,
    /// How many entities are edited at once, the widgets show the first.
    pub many: usize,
    /// Fields whose values differ between the entities edited at once.
    pub mixed: Vec<String>,
    /// Tiles placed on the inspected layer, the widgets work on a copy without them.
    pub tiles: usize,
    /// What a collider asked for, the caller has the editor to do it.
    pub wish: Cell<Option<Wish>>,
}

pub(super) enum Wish {
    /// Write what the instance changes into its prefab.
    ApplyInstance,
    Grab(Option<usize>),
    /// Open this collider file in its workspace.
    Edit(AssetRef),
    /// Open this detail level file in its workspace.
    EditLod(AssetRef),
    EditAnimator(AssetRef),
    EditBehavior(AssetRef),
    /// Read this behavior tree, its keys are asked for.
    LoadBehavior(AssetRef),
    /// Open this effect in its workspace.
    OpenEffect(AssetRef),
    /// Open this sprite sheet in its workspace.
    OpenSheet(AssetRef),
    /// Bake the picture of this prefab.
    BakeLod(AssetRef),
    /// Change how the picture of this prefab is baked.
    LodSetup(AssetRef, crate::impostor::Setup),
    /// Move where the picture in this detail level file takes over.
    LodDistance(AssetRef, f32),
    /// Remove every tile of the layer.
    ClearTiles,
    /// Select the entity a field points at.
    Select(EntityId),
    /// Give the entity a sensor collider.
    AddSensor,
    /// Fit the light volume of the entity to the room around it.
    FitVolume,
    /// Remove the rigid body and the colliders of the entity.
    DropPhysics,
    /// Play this sound or cue, or stop it.
    Listen(AssetRef),
    /// Start or stop editing the points of the path in the viewport.
    EditPath,
    /// Move the decal onto what lies below it.
    DropToSurface,
}

impl<'a> Catalog<'a> {
    /// The sheet at a path of the project.
    fn sheet(&self, path: &AssetRef) -> Option<&'a mge_format::SpriteSheetDef> {
        (self.sheet_docs.iter())
            .find(|doc| doc.path == *path)
            .map(|doc| &doc.def)
    }

    pub fn new(project: &'a Project) -> Self {
        let files = |files: &'a [String]| files.iter().map(String::as_str).collect();
        Self {
            materials: project.materials.iter().map(|m| m.path.as_str()).collect(),
            models: files(&project.kinds.models),
            images: files(&project.kinds.images),
            shaders: files(&project.kinds.shaders),
            prefabs: &project.prefabs,
            colliders: project.colliders.iter().map(|c| c.path.as_str()).collect(),
            animators: files(&project.kinds.animators),
            behaviors: files(&project.kinds.behaviors),
            behavior_docs: &project.behaviors,
            unreadable: None,
            sounds: (project.cues.iter().map(|cue| cue.path.as_str()))
                .chain(project.kinds.sounds.iter().map(String::as_str))
                .collect(),
            effects: project
                .effects
                .iter()
                .map(|doc| doc.path.as_str())
                .collect(),
            sheets: project.sheets.iter().map(|doc| doc.path.as_str()).collect(),
            sheet_docs: &project.sheets,
            sprite_sheet: None,
            playing: None,
            files: &project.assets,
            schema: project.schema.as_ref(),
            entities: Vec::new(),
            marker_kinds: Vec::new(),
            nav_areas: Vec::new(),
            paths: Vec::new(),
            editing_path: false,
            water_depth: true,
            decal_pictures: Vec::new(),
            visible: false,
            solid: false,
            sensor: false,
            physical: false,
            camera: false,
            body: false,
            walks: false,
            model: None,
            lod_model: None,
            lod_prefab: None,
            grabbed: None,
            many: 1,
            mixed: Vec::new(),
            tiles: 0,
            wish: Cell::new(None),
        }
    }
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    if let Some(index) = editor.selected_material {
        material::ui(ui, editor, index);
        return;
    }
    if editor.cue_doc().is_some() {
        super::cue::ui(ui, editor);
        return;
    }
    let Some(first) = editor.selection.and_then(|id| editor.entity(id)).map(light) else {
        map_settings(ui, editor);
        return;
    };
    // several picked: the widgets show what all of them share
    let chosen = editor.chosen();
    let others: Vec<EntityDef> = (chosen.iter())
        .filter(|id| **id != first.id)
        .filter_map(|id| editor.entity(*id).map(light))
        .collect();
    let others: Vec<&EntityDef> = others.iter().collect();
    let many = others.len() + 1;
    let mixed = match many {
        1 => Vec::new(),
        _ => crate::multi::mixed(&first, &others),
    };
    let before = match many {
        1 => first,
        _ => crate::multi::shared(&first, &others),
    };
    let mut after = before.clone();
    let moved = editor.sky().and_then(|sky| {
        sky.bodies.iter().find(|body| {
            matches!(body.light, mge_format::BodyLight::Linked { entity, .. } if entity == before.id)
        })
    });
    if let Some(body) = moved {
        let text = format!("Moved by \"{}\" of the sky, see the Sky panel", body.name);
        ui.colored_label(theme::ACCENT, text);
    }
    let model = before
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::Model(model) => Some((model.source.clone(), model.scene)),
            _ => None,
        });
    // a mesh taken from a file shares the detail levels of that file
    let lod_model = model.clone().or_else(|| {
        before
            .components
            .iter()
            .find_map(|component| match component {
                ComponentDef::Mesh(MeshDef {
                    shape: MeshShape::Asset { source, .. },
                    ..
                }) => Some((source.clone(), 0)),
                _ => None,
            })
    });
    let baking = crate::impostor::busy(editor);
    let mut catalog = Catalog::new(&editor.project);
    catalog.playing = editor.sound.playing();
    catalog.unreadable = Some(&editor.behavior.unreadable);
    catalog.model = model.clone();
    catalog.lod_model = lod_model.clone();
    // a placed prefab has a picture of all of it as its only level
    let lod_prefab = before
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::PrefabInstance(instance) if lod_model.is_none() => {
                Some(instance.prefab.clone())
            }
            _ => None,
        });
    catalog.lod_prefab = lod_prefab.clone().map(|prefab| {
        let lod = LodAssetDef::path_for(&prefab);
        let stand_in = crate::impostor::stand_in(&editor.project, &lod);
        let setup = crate::impostor::setup(&mut editor.lod, &editor.project, &prefab);
        (prefab, stand_in, baking, setup)
    });
    for component in &before.components {
        if let ComponentDef::Decal(mge_format::DecalDef {
            image: Some(image), ..
        }) = component
            && crate::thumbnails::supported(image.as_str())
        {
            let modified = editor
                .browser
                .item(image.as_str())
                .and_then(|file| file.modified);
            if let Some(picture) = editor.thumbnails.get(image.as_str(), modified) {
                catalog.decal_pictures.push((image.clone(), picture));
            }
        }
    }
    catalog.grabbed = editor.sub_selection;
    catalog.many = many;
    catalog.mixed = mixed;
    let entities = &editor.map().def.entities;
    catalog.entities = entities.iter().map(|e| (e.id, e.name.as_str())).collect();
    catalog.marker_kinds = marker_kinds(entities);
    let paths = entities
        .iter()
        .filter(|e| crate::path_edit::path_of(e).is_some());
    catalog.paths = paths.map(|e| (e.id, e.name.as_str())).collect();
    catalog.editing_path = editor.editing_path();
    catalog.water_depth = editor.settings.graphics.effects.water_depth;
    let areas = &editor.map().def.nav.areas;
    catalog.nav_areas = areas.iter().map(|area| area.name.as_str()).collect();
    catalog.visible = before.components.iter().any(|component| {
        matches!(
            component,
            ComponentDef::Model(_) | ComponentDef::Mesh(_) | ComponentDef::Sprite(_)
        )
    });
    catalog.solid = before
        .components
        .iter()
        .any(|component| matches!(component, ComponentDef::Collider(_)));
    catalog.sensor = before
        .components
        .iter()
        .any(|component| matches!(component, ComponentDef::Collider(collider) if collider.sensor));
    catalog.sprite_sheet = (before.components.iter()).find_map(|component| match component {
        ComponentDef::Sprite(SpriteDef {
            sheet: Some(sheet), ..
        }) => catalog.sheet(sheet),
        _ => None,
    });
    catalog.physical = (before.components.iter())
        .any(|c| matches!(c, ComponentDef::Collider(_) | ComponentDef::RigidBody(_)));
    catalog.camera = (before.components.iter()).any(|c| matches!(c, ComponentDef::Camera(_)));
    catalog.body = (before.components.iter()).any(|c| matches!(c, ComponentDef::RigidBody(_)));
    catalog.walks =
        (before.components.iter()).any(|c| matches!(c, ComponentDef::CharacterController(_)));
    catalog.tiles = editor.selected_layer().map_or(0, |layer| {
        let tiles = layer.chunks.iter().flat_map(|chunk| &chunk.tiles);
        tiles.filter(|tile| **tile != EMPTY_TILE).count()
    });
    entity(ui, &mut after, &catalog);
    let wish = catalog.wish.take();
    if matches!(wish, Some(Wish::AddSensor)) {
        after.components.push(ComponentDef::Collider(sensor_box()));
    }
    if matches!(wish, Some(Wish::DropPhysics)) {
        (after.components)
            .retain(|c| !matches!(c, ComponentDef::Collider(_) | ComponentDef::RigidBody(_)));
    }
    let kinds = |entity: &EntityDef| -> Vec<_> {
        entity
            .components
            .iter()
            .map(std::mem::discriminant)
            .collect()
    };
    // the grabbed collider is known by its place in the list
    if kinds(&after) != kinds(&before) {
        editor.sub_selection = None;
    }
    // the file of the detail levels has to be there before the preview asks for it
    if let Some((model, scene)) = &lod_model {
        for component in &after.components {
            if let ComponentDef::Lod(lod) = component
                && !lod.asset.as_str().is_empty()
            {
                editor.project.lod(&lod.asset, model, *scene);
            }
        }
    } else if let Some(prefab) = &lod_prefab {
        for component in &after.components {
            if let ComponentDef::Lod(lod) = component
                && !lod.asset.as_str().is_empty()
            {
                let index = editor.project.lod(&lod.asset, prefab, 0);
                // its levels are pictures, there is nothing to generate
                editor.project.lods[index].seed = false;
            }
        }
    }
    if many > 1 {
        if after != before {
            let afters = (chosen.iter())
                .filter_map(|id| editor.entity(*id))
                .filter_map(|target| crate::multi::spread(&before, &after, target))
                .collect();
            editor.set_entities(afters, true);
        }
    } else if after != before {
        // the tiles were left out of the copy, they come back from the document
        let clear = matches!(wish, Some(Wish::ClearTiles));
        let tiles = editor.selected_layer().filter(|_| !clear);
        let tiles = tiles.map(|layer| layer.chunks.clone());
        let layer = after
            .components
            .iter_mut()
            .find_map(|component| match component {
                ComponentDef::TilemapLayer(layer) => Some(layer),
                _ => None,
            });
        if let (Some(layer), Some(tiles)) = (layer, tiles) {
            layer.chunks = tiles;
        }
        editor.set_entity(after, true);
    } else if matches!(wish, Some(Wish::ClearTiles)) {
        // `after` has no tiles and differs in nothing else
        editor.set_entity(after, false);
    }
    match wish {
        Some(Wish::Grab(grabbed)) => editor.sub_selection = grabbed,
        Some(Wish::Edit(path)) => {
            if let Some((model, scene)) = model {
                editor.open_collider(&path, &model, scene);
            }
        }
        Some(Wish::EditLod(path)) => {
            if let Some((model, scene)) = lod_model {
                editor.open_lod(&path, &model, scene);
            }
        }
        Some(Wish::EditAnimator(path)) => editor.open_animator(&path),
        Some(Wish::EditBehavior(path)) => editor.open_behavior(&path),
        Some(Wish::LoadBehavior(path)) => {
            // one that cannot be read is not asked for again and again
            if editor.project.behavior(&path).is_err() {
                editor.behavior.unreadable.insert(path);
            }
        }
        Some(Wish::OpenEffect(path)) => {
            if let Some(index) = editor.project.effect_at(&path) {
                editor.open_effect(index);
            }
        }
        Some(Wish::OpenSheet(path)) => {
            if let Some(index) = editor.project.sheet_at(&path) {
                editor.open_sheet(index);
            }
        }
        Some(Wish::BakeLod(prefab)) => crate::impostor::request(editor, prefab),
        Some(Wish::LodSetup(prefab, setup)) => crate::impostor::set_setup(editor, &prefab, setup),
        Some(Wish::LodDistance(lod, distance)) => {
            crate::impostor::set_distance(editor, &lod, distance)
        }
        Some(Wish::Select(id)) => editor.select(Some(id)),
        Some(Wish::ApplyInstance) => {
            editor.status = match editor.apply_instance(before.id) {
                Ok((prefab, changed)) => {
                    format!(
                        "wrote the changes into the prefab {prefab}, {changed} entities changed"
                    )
                }
                Err(error) => error,
            };
        }
        Some(Wish::EditPath) => editor.toggle_path_edit(),
        Some(Wish::DropToSurface) => editor.decal_settle = editor.selection,
        Some(Wish::Listen(sound)) => match editor.project.cue_at(&sound) {
            Some(index) => {
                let def = editor.project.cues[index].def.clone();
                editor.sound.toggle_cue(sound.as_str(), &def);
            }
            None => editor.sound.toggle_file(sound.as_str()),
        },
        Some(Wish::FitVolume) => editor.fit_volume = Some(before.id),
        Some(Wish::ClearTiles | Wish::AddSensor | Wish::DropPhysics) | None => {}
    }
    if lod_prefab.is_some()
        && let Some(error) = &editor.lod.impostor_error
    {
        ui.colored_label(theme::DANGER, error);
    }
    tile_palette(ui, editor);
}

/// Copy of an entity without its tiles. No widget edits those and a painted
/// layer is far too large to copy every frame.
fn light(entity: &EntityDef) -> EntityDef {
    let component = |component: &ComponentDef| match component {
        ComponentDef::TilemapLayer(layer) => ComponentDef::TilemapLayer(TilemapLayerDef {
            tileset: layer.tileset.clone(),
            tile_size: layer.tile_size,
            world_tile_size: layer.world_tile_size,
            chunk_size: layer.chunk_size,
            chunks: Vec::new(),
            autotiles: layer.autotiles.clone(),
        }),
        other => other.clone(),
    };
    EntityDef {
        id: entity.id,
        name: entity.name.clone(),
        parent: entity.parent,
        transform: entity.transform,
        tags: entity.tags.clone(),
        properties: entity.properties.clone(),
        components: entity.components.iter().map(component).collect(),
    }
}

/// Brush and tile picker of the selected tile layer.
fn tile_palette(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(tile_size) = editor.selected_layer().map(|layer| layer.tile_size) else {
        return;
    };
    theme::section(ui, "Tiles");
    ui.horizontal(|ui| {
        if ui
            .selectable_label(editor.tile_brush.is_none(), "Select")
            .clicked()
        {
            editor.tile_brush = None;
        }
        if ui
            .selectable_label(
                editor.tile_brush == Some(TileInk::Tile(EMPTY_TILE)),
                "erase",
            )
            .clicked()
        {
            editor.tile_brush = Some(TileInk::Tile(EMPTY_TILE));
        }
        ui.separator();
        for (tool, name) in [
            (TileTool::Pen, "pen"),
            (TileTool::Rectangle, "rectangle"),
            (TileTool::Fill, "fill"),
        ] {
            if ui
                .selectable_label(editor.tile_tool == tool, name)
                .clicked()
            {
                editor.tile_tool = tool;
            }
        }
    });
    let Some(palette) = editor.palette else {
        ui.weak("The tileset is not loaded");
        return;
    };
    if tile_size.min_element() == 0 {
        return;
    }
    let count = palette.image_size / tile_size;
    if count.min_element() == 0 {
        ui.weak("The tile size is larger than the tileset");
        return;
    }
    let step = egui::vec2(1.0 / count.x as f32, 1.0 / count.y as f32);
    let texture = egui::load::SizedTexture::new(palette.texture, egui::Vec2::splat(PALETTE_TILE));
    egui::Grid::new("tile palette")
        .spacing(egui::Vec2::splat(2.0))
        .show(ui, |ui| {
            for y in 0..count.y {
                for x in 0..count.x {
                    // tiles count from the top left of the tileset
                    let Ok(tile) = u16::try_from(y * count.x + x) else {
                        continue;
                    };
                    let min = egui::pos2(x as f32 * step.x, y as f32 * step.y);
                    let image = egui::Image::new(texture).uv(egui::Rect::from_min_size(min, step));
                    let button = egui::Button::image(image)
                        .selected(editor.tile_brush == Some(TileInk::Tile(tile)));
                    let response = ui.add(button);
                    if response.clicked() {
                        editor.tile_brush = Some(TileInk::Tile(tile));
                    }
                    response.context_menu(|ui| {
                        if ui.button("New autotile set from here").clicked() {
                            new_autotile(editor, tile);
                            ui.close();
                        }
                    });
                }
                ui.end_row();
            }
        });
    autotile_sets(ui, editor);
    ui.weak(match editor.tile_tool {
        TileTool::Pen => "Hold the left button in the viewport to paint",
        TileTool::Rectangle => "Drag in the viewport to fill a rectangle",
        TileTool::Fill => "Click in the viewport to fill the area of one tile",
    });
}

/// The autotile sets of the layer: choose one as ink, rename or drop it.
fn autotile_sets(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(sets) = editor.selected_layer().map(|layer| layer.autotiles.clone()) else {
        return;
    };
    if sets.is_empty() {
        ui.weak("Right click a tile for an autotile set of the 16 tiles from it on");
        return;
    }
    let mut after = sets.clone();
    let mut drop = None;
    theme::section(ui, "Autotiles");
    for (index, set) in after.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let ink = TileInk::Autotile(index);
            if ui
                .selectable_label(editor.tile_brush == Some(ink), "use")
                .clicked()
            {
                editor.tile_brush = Some(ink);
            }
            ui.add(egui::TextEdit::singleline(&mut set.name).desired_width(90.0));
            let mut first = set.tiles[0];
            if ui.add(DragValue::new(&mut first).prefix("from ")).changed() {
                *set = AutotileDef {
                    name: set.name.clone(),
                    ..AutotileDef::from_first("", first)
                };
            }
            if ui
                .small_button("✕")
                .on_hover_text("Drop the set, its tiles stay")
                .clicked()
            {
                drop = Some(index);
            }
        });
    }
    ui.weak("A set is 16 tiles in a row of the tileset: alone, then joined up, right, up and right, down and so on");
    if let Some(index) = drop {
        after.remove(index);
        if matches!(editor.tile_brush, Some(TileInk::Autotile(_))) {
            editor.tile_brush = None;
        }
    }
    if after != sets {
        set_autotiles(editor, after);
    }
}

fn new_autotile(editor: &mut Editor, first: u16) {
    let Some(mut sets) = editor.selected_layer().map(|layer| layer.autotiles.clone()) else {
        return;
    };
    sets.push(AutotileDef::from_first(
        format!("set {}", sets.len() + 1),
        first,
    ));
    editor.tile_brush = Some(TileInk::Autotile(sets.len() - 1));
    set_autotiles(editor, sets);
}

fn set_autotiles(editor: &mut Editor, sets: Vec<AutotileDef>) {
    let Some(mut entity) = editor.selection.and_then(|id| editor.entity(id)).cloned() else {
        return;
    };
    for component in &mut entity.components {
        if let ComponentDef::TilemapLayer(layer) = component {
            layer.autotiles = sets.clone();
        }
    }
    editor.set_entity(entity, true);
}

fn map_settings(ui: &mut egui::Ui, editor: &mut Editor) {
    let before = editor.map().def.settings;
    let mut after = before;
    ui.heading("Map");
    if editor.active_prefab.is_none() {
        map_document(ui, editor);
    }
    grid(ui, "map", |ui| {
        row(ui, "clear color", |ui| {
            color_opaque(ui, &mut after.clear_color)
        });
        row(ui, "ambient color", |ui| {
            color_opaque(ui, &mut after.ambient_color)
        });
        row(ui, "ambient brightness", |ui| {
            drag(ui, &mut after.ambient_brightness, 1.0, 0.0);
        });
        row(ui, "gravity", |ui| vec3(ui, &mut after.gravity, 0.05));
        row_hint(
            ui,
            "streaming",
            "The game spawns plain scenery only near its cameras or stream anchors. \
             Entities with tags, properties or logic are always there.",
            |ui| {
                let mut on = after.streaming.is_some();
                theme::switch(ui, &mut on);
                if on != after.streaming.is_some() {
                    after.streaming = on.then(Default::default);
                }
            },
        );
        row_hint(
            ui,
            "origin distance",
            "The game moves the whole scene so that its camera or stream anchor stays this \
             close to the origin, which keeps a big map precise. 0 never moves it.",
            |ui| drag(ui, &mut after.origin_distance, 16.0, 0.0),
        );
        if let Some(streaming) = &mut after.streaming {
            row_hint(
                ui,
                "stream radius",
                "Scenery this close is spawned.",
                |ui| {
                    drag(ui, &mut streaming.radius, 1.0, 1.0);
                },
            );
            row_hint(
                ui,
                "stream margin",
                "Scenery goes away this far beyond the radius.",
                |ui| drag(ui, &mut streaming.margin, 1.0, 0.0),
            );
            row_hint(
                ui,
                "stream square",
                "Edge of the squares the scenery comes and goes in.",
                |ui| drag(ui, &mut streaming.cell, 1.0, 1.0),
            );
        }
    });
    if editor.map().def.kind == MapKind::D3 {
        look(ui, &mut after.look);
        wind(ui, &mut after.wind);
    }
    if after != before {
        editor.set_settings(after);
    }
    if editor.active_prefab.is_none() {
        terrain_streaming(ui, editor);
        super::water::sea(ui, editor);
        super::nav::settings(ui, editor);
    }
}

/// The wind that moves what is scattered over the terrain.
fn wind(ui: &mut egui::Ui, wind: &mut mge_format::WindDef) {
    ui.heading("Wind");
    grid(ui, "wind", |ui| {
        row_hint(
            ui,
            "heading",
            "Where the wind blows to, in degrees: 0 is north, 90 west.",
            |ui| {
                fill(
                    ui,
                    DragValue::new(&mut wind.heading)
                        .speed(1.0)
                        .range(-360.0..=360.0)
                        .suffix("°"),
                );
            },
        );
        row_hint(
            ui,
            "strength",
            "0 is calm, 1 a fresh breeze. Moves the scattered objects that have a sway.",
            |ui| {
                ui.add(theme::Slider::new(&mut wind.strength, 0.0..=4.0));
            },
        );
        row_hint(ui, "gusts", "How much the wind comes and goes.", |ui| {
            ui.add(theme::Slider::new(&mut wind.gusts, 0.0..=2.0));
        });
    });
}

/// What the map asks of the cameras showing it.
fn look(ui: &mut egui::Ui, look: &mut LookDef) {
    let ranged = |ui: &mut egui::Ui, value: &mut f32, speed: f64, range: RangeInclusive<f32>| {
        fill(ui, DragValue::new(value).speed(speed).range(range));
    };
    ui.heading("Look");
    grid(ui, "look", |ui| {
        row_hint(
            ui,
            "auto exposure",
            "The picture gets brighter in the dark and darker in the light, like an eye does. \
             Only on cameras with HDR.",
            |ui| {
                let mut on = look.auto_exposure.is_some();
                theme::switch(ui, &mut on);
                if on != look.auto_exposure.is_some() {
                    look.auto_exposure = on.then(Default::default);
                }
            },
        );
        if let Some(exposure) = &mut look.auto_exposure {
            row_hint(
                ui,
                "darkest",
                "The darkest picture the exposure still follows, in stops.",
                |ui| ranged(ui, &mut exposure.darkest, 0.1, -16.0..=16.0),
            );
            row_hint(
                ui,
                "brightest",
                "The brightest picture the exposure still follows, in stops.",
                |ui| ranged(ui, &mut exposure.brightest, 0.1, -16.0..=16.0),
            );
            row_hint(
                ui,
                "brighten",
                "Stops per second when the picture gets brighter.",
                |ui| ranged(ui, &mut exposure.brighten, 0.05, 0.01..=100.0),
            );
            row_hint(
                ui,
                "darken",
                "Stops per second when the picture gets darker.",
                |ui| ranged(ui, &mut exposure.darken, 0.05, 0.01..=100.0),
            );
        }
        let grading = &mut look.grading;
        row_hint(ui, "exposure", "Stops the picture is brighter by.", |ui| {
            ranged(ui, &mut grading.exposure, 0.02, -16.0..=16.0);
        });
        row_hint(
            ui,
            "temperature",
            "-1 is cold and blue, 1 warm and orange.",
            |ui| ranged(ui, &mut grading.temperature, 0.01, -1.0..=1.0),
        );
        row_hint(ui, "tint", "-1 is green, 1 magenta.", |ui| {
            ranged(ui, &mut grading.tint, 0.01, -1.0..=1.0);
        });
        row_hint(
            ui,
            "hue",
            "Turns every color around the color wheel, in degrees.",
            |ui| ranged(ui, &mut grading.hue, 1.0, -180.0..=180.0),
        );
        row_hint(ui, "saturation", "0 is gray, 1 as drawn.", |ui| {
            ranged(ui, &mut grading.saturation, 0.01, 0.0..=4.0);
        });
        row(ui, "contrast", |ui| {
            ranged(ui, &mut grading.contrast, 0.01, 0.0..=4.0);
        });
        row(ui, "gamma", |ui| {
            ranged(ui, &mut grading.gamma, 0.01, 0.05..=8.0);
        });
        row_hint(
            ui,
            "light shafts",
            "Fog around the camera that the directional lights with shadows shine through.",
            |ui| {
                let mut on = look.volumetric_fog.is_some();
                theme::switch(ui, &mut on);
                if on != look.volumetric_fog.is_some() {
                    look.volumetric_fog = on.then(Default::default);
                }
            },
        );
        if let Some(fog) = &mut look.volumetric_fog {
            row(ui, "fog color", |ui| color_opaque(ui, &mut fog.color));
            row_hint(
                ui,
                "fog density",
                "How much of the light a metre of fog holds back.",
                |ui| ranged(ui, &mut fog.density, 0.001, 0.0..=10.0),
            );
            row_hint(
                ui,
                "fog ambient",
                "Light the fog has without any light shining into it.",
                |ui| ranged(ui, &mut fog.ambient, 0.01, 0.0..=100.0),
            );
            row_hint(
                ui,
                "fog falloff",
                "How fast the fog thins out going up, per metre. 0 is as thick everywhere.",
                |ui| ranged(ui, &mut fog.falloff, 0.005, 0.0..=10.0),
            );
            if fog.falloff > 0.0 {
                row_hint(
                    ui,
                    "fog floor",
                    "The height the fog is thickest at, below it it stays as thick.",
                    |ui| ranged(ui, &mut fog.floor, 0.1, -10_000.0..=10_000.0),
                );
            }
            row_hint(
                ui,
                "fog reach",
                "How far around the camera the fog reaches.",
                |ui| ranged(ui, &mut fog.reach, 1.0, 1.0..=100_000.0),
            );
            row_hint(
                ui,
                "fog steps",
                "Steps through the fog, more look smoother and cost more.",
                |ui| {
                    fill(ui, DragValue::new(&mut fog.steps).range(1..=256));
                },
            );
        }
    });
}

/// A box of fog of its own.
fn fog_volume_ui(ui: &mut egui::Ui, fog: &mut mge_format::FogVolumeDef) {
    let ranged = |ui: &mut egui::Ui, value: &mut f32, speed: f64, range: RangeInclusive<f32>| {
        fill(ui, DragValue::new(value).speed(speed).range(range));
    };
    row_hint(
        ui,
        "size",
        "Metres along the axes of the entity, the box is centred on it.",
        |ui| {
            vec3(ui, &mut fog.size, 0.1);
        },
    );
    fog.size = fog.size.max(Vec3::splat(0.1));
    row(ui, "color", |ui| color_opaque(ui, &mut fog.color));
    row_hint(
        ui,
        "density",
        "How much of the light a metre of fog holds back.",
        |ui| {
            ranged(
                ui,
                &mut fog.density,
                0.005,
                0.0..=mge_format::FogVolumeDef::MAX_DENSITY,
            );
        },
    );
    row_hint(
        ui,
        "falloff",
        "How fast the fog thins out going up from the bottom of the box, 0 is as thick everywhere.",
        |ui| ranged(ui, &mut fog.falloff, 0.01, 0.0..=10.0),
    );
    row_hint(
        ui,
        "edge",
        "How much of the box fades out from its sides inwards, 0 is a hard edge.",
        |ui| ranged(ui, &mut fog.edge, 0.01, 0.0..=1.0),
    );
    row_hint(ui, "glow", "How bright lights make the fog.", |ui| {
        ranged(ui, &mut fog.glow, 0.01, 0.0..=100.0);
    });
}

/// How much of the terrain the game holds at once.
fn terrain_streaming(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(mut def) = editor.terrain().cloned() else {
        return;
    };
    grid(ui, "terrain streaming", |ui| {
        row_hint(
            ui,
            "terrain distance",
            "The game keeps only the tiles this close to its cameras or stream anchors. \
             0 loads the whole terrain with the map. The editor always shows all of it.",
            |ui| drag(ui, &mut def.load_distance, 8.0, 0.0),
        );
    });
    editor.set_terrain(def, true);
}

/// Name, default flag and removal of the open map.
fn map_document(ui: &mut egui::Ui, editor: &mut Editor) {
    let name = editor.map().name.clone();
    let id = ui.id().with("map name");
    let mut text = ui
        .data_mut(|data| data.get_temp::<String>(id))
        .unwrap_or(name.clone());
    ui.horizontal(|ui| {
        ui.label("Name");
        let response = ui.text_edit_singleline(&mut text);
        if response.lost_focus() {
            if text != name {
                editor.rename_map(&text);
            }
            ui.data_mut(|data| data.remove::<String>(id));
        } else if response.has_focus() {
            ui.data_mut(|data| data.insert_temp(id, text));
        }
    });
    let mut is_default = editor.project.world.default_map.as_deref() == Some(name.as_str());
    if theme::labeled_switch(ui, &mut is_default, "Default map").changed() && is_default {
        editor.set_default_map(Some(name.clone()));
    }
    if editor.project.maps.len() > 1 {
        // a second click inside the menu confirms, the file is removed
        ui.menu_button("Delete map", |ui| {
            if ui.button(format!("Delete {name} and its file")).clicked() {
                editor.delete_map();
                ui.close();
            }
        });
    }
    ui.separator();
}

fn entity(ui: &mut egui::Ui, entity: &mut EntityDef, catalog: &Catalog) {
    if catalog.many > 1 {
        ui.label(theme::strong(format!("{} entities", catalog.many)));
        ui.weak("Changes go into all of them, components only some have are not shown.");
        if !catalog.mixed.is_empty() {
            let shown: Vec<&str> = catalog.mixed.iter().take(8).map(String::as_str).collect();
            let more = catalog.mixed.len().saturating_sub(shown.len());
            let more = match more {
                0 => String::new(),
                more => format!(" and {more} more"),
            };
            ui.weak(format!(
                "Differs between them, shown is the first: {}{more}",
                shown.join(", ")
            ))
            .on_hover_text(catalog.mixed.join("\n"));
        }
        ui.add_space(4.0);
    } else {
        grid(ui, "entity", |ui| {
            row(ui, "name", |ui| {
                ui.text_edit_singleline(&mut entity.name);
            });
            row(ui, "id", |ui| readout(ui, entity.id.0.to_string()));
        });
    }

    theme::fold(
        ui,
        "transform",
        "Transform",
        |_| {},
        |ui| transform_ui(ui, &mut entity.transform),
    );

    // the name and the tags stay each entity's own
    if catalog.many > 1 {
        return entity_rest(ui, entity, catalog);
    }
    let tags = format!("Tags ({})", entity.tags.len());
    let mut add = false;
    let mut remove = None;
    theme::fold(
        ui,
        "tags",
        &tags,
        |ui| add = theme::icon_button(ui, theme::icon::PLUS, "Add tag").clicked(),
        |ui| {
            for (index, tag) in entity.tags.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                            remove = Some(index);
                        }
                        ui.add(egui::TextEdit::singleline(tag).desired_width(f32::INFINITY));
                    });
                });
            }
            if entity.tags.is_empty() {
                ui.weak("No tags.");
            }
        },
    );
    if let Some(index) = remove {
        entity.tags.remove(index);
    }
    if add {
        entity.tags.push(String::new());
    }

    entity_rest(ui, entity, catalog);
}

/// Properties and components of an entity.
fn entity_rest(ui: &mut egui::Ui, entity: &mut EntityDef, catalog: &Catalog) {
    theme::fold(
        ui,
        "properties",
        "Properties",
        |_| {},
        |ui| properties_ui(ui, &mut entity.properties, catalog),
    );

    let mut remove = None;
    // index and direction of a component to move
    let mut shift: Option<(usize, bool)> = None;
    let count = entity.components.len();
    for (index, component) in entity.components.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            let salt = component_name(component).to_owned();
            let name = theme::title(&salt);
            let mut trashed = false;
            let header = theme::fold(
                ui,
                salt,
                &name,
                |ui| {
                    trashed =
                        theme::icon_button(ui, theme::icon::TRASH, "Remove component").clicked();
                },
                |ui| {
                    component_ui(ui, component, catalog);
                    if let ComponentDef::Collider(collider) = component {
                        collider_actions(ui, index, collider, catalog);
                    }
                },
            );
            if trashed {
                remove = Some(index);
            }
            header.context_menu(|ui| {
                use theme::icon;
                if theme::menu_item_enabled(ui, index > 0, icon::ARROW_UP, "Move Up") {
                    shift = Some((index, true));
                }
                if theme::menu_item_enabled(ui, index + 1 < count, icon::ARROW_DOWN, "Move Down") {
                    shift = Some((index, false));
                }
                ui.separator();
                if theme::menu_item(ui, icon::TRASH, "Remove Component") {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some((index, up)) = shift {
        let other = if up { index - 1 } else { index + 1 };
        entity.components.swap(index, other);
    }
    if let Some(index) = remove {
        entity.components.remove(index);
    }

    ui.add_space(8.0);
    ui.menu_button(
        theme::with_icon(theme::icon::PLUS, "Add Component", theme::TEXT),
        |ui| {
            let options: [(&str, fn() -> ComponentDef); 35] = [
                ("sprite animator", || {
                    ComponentDef::SpriteAnimator(mge_format::SpriteAnimatorDef::default())
                }),
                ("mesh", || {
                    ComponentDef::Mesh(MeshDef {
                        shape: MeshShape::Cuboid { size: Vec3::ONE },
                        material: None,
                        cast_shadows: true,
                    })
                }),
                ("model", || {
                    ComponentDef::Model(ModelDef {
                        source: AssetRef::new(""),
                        scene: 0,
                    })
                }),
                ("light", || {
                    ComponentDef::Light(LightDef {
                        kind: LightKind::Point {
                            intensity: 1_000_000.0,
                            range: 20.0,
                        },
                        color: Rgba::WHITE,
                        shadows: true,
                    })
                }),
                ("camera", || {
                    ComponentDef::Camera(CameraDef::Perspective {
                        fov_y: std::f32::consts::FRAC_PI_4,
                    })
                }),
                ("collider", || {
                    ComponentDef::Collider(ColliderDef::new(ColliderShape::Box { size: Vec3::ONE }))
                }),
                ("rigid body", || {
                    ComponentDef::RigidBody(RigidBodyDef::dynamic())
                }),
                ("level of detail", || {
                    ComponentDef::Lod(LodDef {
                        asset: AssetRef::new(""),
                    })
                }),
                ("depth of field", || {
                    ComponentDef::DepthOfField(DepthOfFieldDef::default())
                }),
                ("animator", || {
                    ComponentDef::Animator(mge_format::AnimatorRefDef {
                        asset: AssetRef::new(""),
                    })
                }),
                ("behavior", || {
                    ComponentDef::Behavior(mge_format::BehaviorRefDef {
                        asset: AssetRef::new(""),
                        values: BTreeMap::new(),
                    })
                }),
                ("marker", || ComponentDef::Marker(MarkerDef::default())),
                ("interactable", || {
                    ComponentDef::Interactable(InteractableDef::default())
                }),
                ("trigger", || ComponentDef::Trigger(TriggerDef::default())),
                ("audio source", || {
                    ComponentDef::AudioSource(mge_format::AudioSourceDef::default())
                }),
                ("audio listener", || ComponentDef::AudioListener),
                ("reverb zone", || {
                    ComponentDef::ReverbZone(mge_format::ReverbZoneDef::default())
                }),
                ("particle emitter", || {
                    ComponentDef::ParticleEmitter(mge_format::ParticleEmitterDef::default())
                }),
                ("joint", || {
                    ComponentDef::Joint(mge_format::JointDef::default())
                }),
                ("vehicle", || {
                    ComponentDef::Vehicle(mge_format::VehicleDef::car(1.8, 2.6, 0.25, 0.35))
                }),
                ("ragdoll", || {
                    ComponentDef::Ragdoll(mge_format::RagdollDef::default())
                }),
                ("character controller", || {
                    ComponentDef::CharacterController(mge_format::CharacterControllerDef::default())
                }),
                ("follow camera", || {
                    ComponentDef::FollowCamera(mge_format::FollowCameraDef::default())
                }),
                ("2d follow camera", || {
                    ComponentDef::Follow2d(mge_format::Follow2dDef::default())
                }),
                ("navigation agent", || {
                    ComponentDef::NavAgent(mge_format::NavAgentDef::default())
                }),
                ("perception", || {
                    ComponentDef::Perception(mge_format::PerceptionDef::default())
                }),
                ("navigation modifier", || {
                    ComponentDef::NavModifier(mge_format::NavModifierDef::default())
                }),
                ("navigation obstacle", || {
                    ComponentDef::NavObstacle(mge_format::NavObstacleDef::default())
                }),
                (
                    "path",
                    || ComponentDef::Path(mge_format::PathDef::default()),
                ),
                ("path follower", || {
                    ComponentDef::PathFollower(mge_format::PathFollowerDef::default())
                }),
                ("water", || {
                    ComponentDef::Water(mge_format::WaterDef::default())
                }),
                ("decal", || {
                    ComponentDef::Decal(mge_format::DecalDef::default())
                }),
                ("reflection probe", || {
                    ComponentDef::ReflectionProbe(mge_format::ReflectionProbeDef::default())
                }),
                ("light volume", || {
                    ComponentDef::LightVolume(mge_format::LightVolumeDef::default())
                }),
                ("fog volume", || {
                    ComponentDef::FogVolume(mge_format::FogVolumeDef::default())
                }),
            ];
            let first_image = catalog.images.first().copied().unwrap_or_default();
            let flat = [
                ("sprite", ComponentDef::Sprite(new_sprite(first_image))),
                (
                    "tilemap layer",
                    ComponentDef::TilemapLayer(new_tilemap(first_image)),
                ),
            ];
            let options = options
                .into_iter()
                .map(|(label, make)| (label, make()))
                .chain(flat);
            for (label, new) in options {
                // one rigid body per entity, several colliders are fine
                let taken = !matches!(new, ComponentDef::Collider(_))
                    && entity
                        .components
                        .iter()
                        .any(|c| std::mem::discriminant(c) == std::mem::discriminant(&new));
                // only a perspective camera can be out of focus
                let fits = !matches!(new, ComponentDef::DepthOfField(_))
                    || entity
                        .components
                        .iter()
                        .any(|c| matches!(c, ComponentDef::Camera(CameraDef::Perspective { .. })));
                if ui
                    .add_enabled(!taken && fits, egui::Button::new(theme::title(label)))
                    .clicked()
                {
                    entity.components.push(new);
                    ui.close();
                }
            }
            // what the game registered, one of each
            let game = catalog.schema.map_or(&[][..], |schema| &schema.components);
            if !game.is_empty() {
                ui.separator();
            }
            for component in game {
                let taken = entity
                    .components
                    .iter()
                    .any(|c| matches!(c, ComponentDef::Game(game) if game.name == component.name));
                let text =
                    theme::with_icon(theme::icon::PUZZLE_PIECE, &component.name, theme::TEXT);
                let mut button = ui.add_enabled(!taken, egui::Button::new(text));
                if !component.doc.is_empty() {
                    button = button.on_hover_text(&component.doc);
                }
                if button.clicked() {
                    entity
                        .components
                        .push(ComponentDef::Game(fields::new_game(component)));
                    ui.close();
                }
            }
        },
    );
}

fn transform_ui(ui: &mut egui::Ui, transform: &mut TransformDef) {
    grid(ui, "transform", |ui| {
        row(ui, "position", |ui| {
            vec3(ui, &mut transform.translation, 0.05)
        });
        row(ui, "rotation", |ui| euler(ui, &mut transform.rotation));
        row(ui, "scale", |ui| vec3(ui, &mut transform.scale, 0.01));
    });
}

fn component_ui(ui: &mut egui::Ui, component: &mut ComponentDef, catalog: &Catalog) {
    if let ComponentDef::PrefabInstance(instance) = component {
        instance_ui(ui, instance, catalog);
        return;
    }
    if let ComponentDef::Game(game) = component {
        fields::game_ui(ui, game, catalog);
        return;
    }
    if let ComponentDef::CharacterController(controller) = component {
        character_controller_ui(ui, controller, catalog);
        return;
    }
    grid(ui, "component", |ui| match component {
        ComponentDef::CharacterController(_) => {}
        ComponentDef::FollowCamera(camera) => follow_camera_ui(ui, camera, catalog),
        ComponentDef::Follow2d(camera) => {
            if !catalog.camera {
                row(ui, "", |ui| {
                    ui.colored_label(theme::WARN, "needs an orthographic camera on this entity");
                });
            }
            row(ui, "target", |ui| {
                fields::entity_field(ui, &mut camera.target, catalog)
            });
            let hide: &[&str] = if camera.bounded {
                &[]
            } else {
                &["low", "high"]
            };
            reflect_ui(ui, camera, hide);
        }
        ComponentDef::NavAgent(agent) => {
            // a character controller walks at its own speed
            if catalog.walks {
                row(ui, "", |ui| {
                    ui.weak("walks at the speed of its character controller");
                });
            }
            let hide: &[&str] = if catalog.walks { &["speed"] } else { &[] };
            reflect_ui(ui, agent, hide);
        }
        ComponentDef::Perception(perception) => reflect_ui(ui, perception, &[]),
        ComponentDef::NavModifier(modifier) => nav_modifier_ui(ui, modifier, catalog),
        ComponentDef::NavObstacle(obstacle) => reflect_ui(ui, obstacle, &[]),
        ComponentDef::Joint(joint) => joint_ui(ui, joint, catalog),
        ComponentDef::Vehicle(vehicle) => vehicle_ui(ui, vehicle, catalog),
        ComponentDef::Ragdoll(ragdoll) => ragdoll_ui(ui, ragdoll, catalog),
        ComponentDef::Path(path) => path_ui(ui, path, catalog),
        ComponentDef::PathFollower(follower) => path_follower_ui(ui, follower, catalog),
        ComponentDef::Water(water) => super::water::water_ui(ui, water, catalog),
        ComponentDef::Decal(decal) => super::decal::decal_ui(ui, decal, catalog),
        ComponentDef::ReflectionProbe(probe) => reflect_ui(ui, probe, &[]),
        ComponentDef::LightVolume(volume) => {
            reflect_ui(ui, volume, &[]);
            let fit = ui
                .button("Fit to Room")
                .on_hover_text("Casts rays from the middle to the walls and makes the volume fill the room between them.");
            if fit.clicked() {
                catalog.wish.set(Some(Wish::FitVolume));
            }
        }
        ComponentDef::FogVolume(fog) => fog_volume_ui(ui, fog),
        ComponentDef::SpriteAnimator(animator) => sprite_animator_ui(ui, animator, catalog),
        ComponentDef::Mesh(mesh) => mesh_ui(ui, mesh, catalog),
        ComponentDef::Model(model) => model_ui(ui, model, catalog),
        ComponentDef::Light(light) => light_ui(ui, light),
        ComponentDef::Camera(camera) => camera_ui(ui, camera),
        ComponentDef::Collider(collider) => collider_ui(ui, collider, catalog),
        ComponentDef::RigidBody(body) => body_ui(ui, body),
        ComponentDef::PrefabInstance(instance) => {
            row(ui, "prefab", |ui| readout(ui, instance.prefab.as_str()));
        }
        ComponentDef::Game(_) => {}
        ComponentDef::Marker(marker) => marker_ui(ui, marker, catalog),
        ComponentDef::Interactable(interactable) => interactable_ui(ui, interactable, catalog),
        ComponentDef::Trigger(trigger) => trigger_ui(ui, trigger, catalog),
        ComponentDef::Sprite(sprite) => sprite_ui(ui, sprite, catalog),
        ComponentDef::TilemapLayer(layer) => tilemap_ui(ui, layer, catalog),
        ComponentDef::Lod(lod) => lod_ui(ui, lod, catalog),
        ComponentDef::DepthOfField(dof) => reflect_ui(ui, dof, &[]),
        ComponentDef::AudioSource(source) => audio_source_ui(ui, source, catalog),
        ComponentDef::ReverbZone(zone) => reflect_ui(ui, zone, &[]),
        ComponentDef::ParticleEmitter(emitter) => particle_emitter_ui(ui, emitter, catalog),
        ComponentDef::AudioListener => {
            ui.weak("Sounds are heard from here. Without one the camera hears.");
        }
        ComponentDef::Behavior(behavior) => behavior_ui(ui, behavior, catalog),
        ComponentDef::Animator(animator) => {
            row(ui, "file", |ui| {
                pick_required(ui, "animator", &mut animator.asset, &catalog.animators);
            });
            row(ui, "", |ui| {
                let button = ui
                    .add_enabled(
                        !animator.asset.as_str().is_empty(),
                        egui::Button::new("Edit in Animation tab"),
                    )
                    .on_hover_text("Its states, and how the model gets from one to the next.");
                if button.clicked() {
                    catalog
                        .wish
                        .set(Some(Wish::EditAnimator(animator.asset.clone())));
                }
            });
        }
    });
}

/// The tree an entity thinks with, and what it knows from the start.
fn behavior_ui(ui: &mut egui::Ui, behavior: &mut mge_format::BehaviorRefDef, catalog: &Catalog) {
    use mge_format::KeyKind;
    row(ui, "file", |ui| {
        pick_required(ui, "behavior", &mut behavior.asset, &catalog.behaviors);
    });
    let chosen = !behavior.asset.as_str().is_empty();
    row(ui, "", |ui| {
        let button = ui
            .add_enabled(chosen, egui::Button::new("Edit in AI tab"))
            .on_hover_text("What it does, and what makes it do something else.");
        if button.clicked() {
            (catalog.wish).set(Some(Wish::EditBehavior(behavior.asset.clone())));
        }
    });
    let doc = (catalog.behavior_docs.iter()).find(|doc| doc.is(behavior.asset.as_str()));
    let Some(doc) = doc else {
        let unreadable = (catalog.unreadable).is_some_and(|files| files.contains(&behavior.asset));
        if unreadable {
            ui.colored_label(theme::DANGER, "The file cannot be read.");
        } else if chosen && catalog.behaviors.contains(&behavior.asset.as_str()) {
            catalog
                .wish
                .set(Some(Wish::LoadBehavior(behavior.asset.clone())));
        }
        return;
    };
    // what the tree does not know any more is of no use
    (behavior.values).retain(|name, _| doc.def.keys.iter().any(|key| key.name == *name));
    for key in &doc.def.keys {
        let stock = match &key.kind {
            KeyKind::Bool(value) => PropertyValue::Bool(*value),
            KeyKind::Int(value) => PropertyValue::Int((*value).into()),
            KeyKind::Float(value) => PropertyValue::Float((*value).into()),
            KeyKind::Text(value) => PropertyValue::String(value.clone()),
            KeyKind::Point(value) => PropertyValue::Vec3(value.unwrap_or_default()),
            KeyKind::Entity => PropertyValue::Entity(None),
        };
        // the kind of a key can change after a value was set
        if (behavior.values.get(&key.name))
            .is_some_and(|value| property_type(value) != property_type(&stock))
        {
            behavior.values.remove(&key.name);
        }
        row(ui, &key.name, |ui| {
            let mut own = behavior.values.contains_key(&key.name);
            let hint = "Its own value. Without it the entity starts with what the tree says.";
            if theme::switch(ui, &mut own).on_hover_text(hint).changed() {
                if own {
                    behavior.values.insert(key.name.clone(), stock.clone());
                } else {
                    behavior.values.remove(&key.name);
                }
            }
            match behavior.values.get_mut(&key.name) {
                Some(PropertyValue::Bool(value)) => {
                    theme::switch(ui, value);
                }
                Some(PropertyValue::Int(value)) => {
                    ui.add(DragValue::new(value));
                }
                Some(PropertyValue::Float(value)) => {
                    ui.add(DragValue::new(value).speed(0.05));
                }
                Some(PropertyValue::String(value)) => {
                    ui.text_edit_singleline(value);
                }
                Some(PropertyValue::Vec3(value)) => vec3(ui, value, 0.05),
                Some(PropertyValue::Entity(value)) => fields::entity_field(ui, value, catalog),
                _ => {
                    ui.weak(match &key.kind {
                        KeyKind::Point(None) => "nowhere".to_owned(),
                        KeyKind::Entity => "nobody".to_owned(),
                        _ => format!("{} from the tree", key.kind.label()),
                    });
                }
            }
        });
    }
}

fn character_controller_ui(
    ui: &mut egui::Ui,
    controller: &mut mge_format::CharacterControllerDef,
    catalog: &Catalog,
) {
    if catalog.physical {
        ui.horizontal(|ui| {
            ui.colored_label(theme::DANGER, "its rigid body and colliders are ignored");
            if ui.button("Remove them").clicked() {
                catalog.wish.set(Some(Wish::DropPhysics));
            }
        });
    }
    let part = |ui: &mut egui::Ui, title: &str| {
        ui.add_space(4.0);
        ui.weak(title);
    };
    part(ui, "Body");
    grid(ui, "character body", |ui| {
        row(ui, "radius", |ui| {
            drag(ui, &mut controller.radius, 0.01, 0.05)
        });
        row_hint(
            ui,
            "height",
            "From the feet to the top of the head.",
            |ui| {
                drag(ui, &mut controller.height, 0.01, 0.1);
            },
        );
    });
    // a capsule is never shorter than it is wide
    controller.height = controller.height.max(controller.radius * 2.0);
    part(ui, "Movement");
    grid(ui, "character movement", |ui| {
        row_hint(ui, "speed", "Metres a second.", |ui| {
            drag(ui, &mut controller.speed, 0.05, 0.0);
        });
        row(ui, "sprint speed", |ui| {
            drag(ui, &mut controller.sprint_speed, 0.05, 0.0)
        });
        row_hint(ui, "acceleration time", "Seconds to full speed.", |ui| {
            drag(ui, &mut controller.acceleration_time, 0.005, 0.0);
        });
        row_hint(
            ui,
            "air control",
            "How much of that is left in the air.",
            |ui| {
                ui.add(theme::Slider::new(&mut controller.air_control, 0.0..=1.0));
            },
        );
        row_hint(
            ui,
            "turn speed",
            "Degrees a second it turns to where it walks. At 0 the game sets where it looks.",
            |ui| drag(ui, &mut controller.turn_speed, 5.0, 0.0),
        );
    });
    part(ui, "Jump");
    grid(ui, "character jump", |ui| {
        row_hint(ui, "jump height", "Metres. At 0 it cannot jump.", |ui| {
            drag(ui, &mut controller.jump_height, 0.01, 0.0);
        });
        row_hint(
            ui,
            "gravity scale",
            "Falling pulls half as hard again.",
            |ui| {
                drag(ui, &mut controller.gravity_scale, 0.01, 0.0);
            },
        );
    });
    part(ui, "Ground");
    grid(ui, "character ground", |ui| {
        row_hint(ui, "max slope", "Steeper ground is slid down.", |ui| {
            let slider = theme::Slider::new(&mut controller.max_slope, 0.0..=80.0);
            ui.add(slider.suffix("°").fixed_decimals(0));
        });
        row_hint(
            ui,
            "step height",
            "Ledges up to this are walked onto.",
            |ui| {
                drag(ui, &mut controller.step_height, 0.01, 0.0);
            },
        );
    });
    part(ui, "Physics");
    grid(ui, "character physics", |ui| {
        row_hint(
            ui,
            "push force",
            "How hard it shoves what it walks into.",
            |ui| {
                drag(ui, &mut controller.push_force, 0.5, 0.0);
            },
        );
        row(ui, "layers", |ui| {
            bits(ui, &mut controller.layers.memberships)
        });
        row(ui, "collides with", |ui| {
            bits(ui, &mut controller.layers.filters)
        });
    });
}

/// A number that is only there when its switch is on.
fn optional(
    ui: &mut egui::Ui,
    value: &mut Option<f32>,
    new: f32,
    field: impl FnOnce(&mut egui::Ui, &mut f32),
) {
    let mut on = value.is_some();
    if theme::switch(ui, &mut on).changed() {
        *value = on.then_some(new);
    }
    if let Some(value) = value {
        field(ui, value);
    }
}

fn ragdoll_ui(ui: &mut egui::Ui, ragdoll: &mut mge_format::RagdollDef, catalog: &Catalog) {
    if catalog.model.is_none() {
        row(ui, "", |ui| {
            ui.colored_label(theme::WARN, "needs a model with the bones of a human");
        });
    }
    row_hint(
        ui,
        "active",
        "Falls from the start. The game switches it while it runs.",
        |ui| {
            theme::switch(ui, &mut ragdoll.active);
        },
    );
    row_hint(ui, "mass", "Kilograms of the whole body.", |ui| {
        drag(ui, &mut ragdoll.mass, 0.5, 0.1);
    });
    row_hint(
        ui,
        "thickness",
        "How thick the parts are, 1 for a body of usual build.",
        |ui| {
            ui.add(theme::Slider::new(&mut ragdoll.thickness, 0.3..=2.5).fixed_decimals(2));
        },
    );
    row_hint(
        ui,
        "damping",
        "How fast the parts come to rest, 0 lets them swing on.",
        |ui| {
            drag(ui, &mut ragdoll.damping, 0.01, 0.0);
        },
    );
    row(ui, "layers", |ui| bits(ui, &mut ragdoll.layers.memberships));
    row(ui, "collides with", |ui| {
        bits(ui, &mut ragdoll.layers.filters)
    });
}

fn vehicle_ui(ui: &mut egui::Ui, vehicle: &mut mge_format::VehicleDef, catalog: &Catalog) {
    if !catalog.body {
        row(ui, "", |ui| {
            ui.colored_label(theme::WARN, "needs a rigid body on this entity");
        });
    }
    row_hint(
        ui,
        "engine",
        "Newton the driven wheels push with, all of them together.",
        |ui| {
            drag(ui, &mut vehicle.engine, 50.0, 0.0);
        },
    );
    row_hint(
        ui,
        "top speed",
        "Metres a second at which the engine pushes no more.",
        |ui| {
            drag(ui, &mut vehicle.top_speed, 0.1, 0.0);
        },
    );
    row(ui, "reverse speed", |ui| {
        drag(ui, &mut vehicle.reverse_speed, 0.1, 0.0)
    });
    row_hint(
        ui,
        "brake",
        "Newton all wheels together brake with.",
        |ui| {
            drag(ui, &mut vehicle.brake, 50.0, 0.0);
        },
    );
    row_hint(ui, "parks", "Holds itself when nobody drives it.", |ui| {
        theme::switch(ui, &mut vehicle.parks);
    });
    row(ui, "steer angle", |ui| {
        ui.add(
            theme::Slider::new(&mut vehicle.steer_angle, 0.0..=60.0)
                .suffix("°")
                .fixed_decimals(0),
        );
    });
    row_hint(
        ui,
        "steer at speed",
        "How much of the angle is left at top speed.",
        |ui| {
            ui.add(theme::Slider::new(&mut vehicle.steer_at_speed, 0.05..=1.0));
        },
    );
    row_hint(
        ui,
        "steer time",
        "Seconds the wheels take from straight to all the way.",
        |ui| {
            drag(ui, &mut vehicle.steer_time, 0.01, 0.0);
        },
    );
    row_hint(ui, "grip", "1 is a dry road, less slides.", |ui| {
        ui.add(theme::Slider::new(&mut vehicle.grip, 0.05..=2.0));
    });
    row_hint(
        ui,
        "roll",
        "How much it leans in a turn, 0 for not at all.",
        |ui| {
            ui.add(theme::Slider::new(&mut vehicle.roll, 0.0..=1.0));
        },
    );
    row_hint(
        ui,
        "travel",
        "Metres a wheel moves up and down from where it rests.",
        |ui| {
            drag(ui, &mut vehicle.travel, 0.005, 0.01);
        },
    );
    row_hint(
        ui,
        "spring",
        "How often a second the body bounces on its springs. Higher is stiffer.",
        |ui| {
            ui.add(theme::Slider::new(&mut vehicle.spring, 0.5..=6.0));
        },
    );
    row_hint(ui, "damping", "1 comes to rest without bouncing.", |ui| {
        ui.add(theme::Slider::new(&mut vehicle.damping, 0.0..=1.5));
    });

    let mut gone = None;
    for (index, wheel) in vehicle.wheels.iter_mut().enumerate() {
        ui.push_id(("wheel", index), |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("wheel {}", index + 1)).strong());
                if theme::icon_button(ui, theme::icon::TRASH, "Remove this wheel").clicked() {
                    gone = Some(index);
                }
            });
            row_hint(
                ui,
                "place",
                "Where it rests, in the space of this entity. Forward is -z.",
                |ui| {
                    vec3(ui, &mut wheel.place, 0.01);
                },
            );
            row(ui, "radius", |ui| drag(ui, &mut wheel.radius, 0.005, 0.01));
            row(ui, "steers", |ui| {
                theme::switch(ui, &mut wheel.steers);
            });
            row(ui, "drives", |ui| {
                theme::switch(ui, &mut wheel.drives);
            });
            row(ui, "handbrake", |ui| {
                theme::switch(ui, &mut wheel.handbrake);
            });
            let hint =
                "The entity that is turned and moved to show the wheel, a child of this one.";
            row_hint(ui, "shown by", hint, |ui| {
                fields::entity_field(ui, &mut wheel.visual, catalog)
            });
        });
    }
    if let Some(index) = gone {
        vehicle.wheels.remove(index);
    }
    if ui.button("Add wheel").clicked() {
        vehicle.wheels.push(mge_format::WheelDef::default());
    }
}

fn joint_ui(ui: &mut egui::Ui, joint: &mut mge_format::JointDef, catalog: &Catalog) {
    use mge_format::{JointKind, JointMotorDef};

    let hint =
        "The entity with the other body. Without one the body is joined to the place it starts at.";
    row_hint(ui, "to", hint, |ui| {
        fields::entity_field(ui, &mut joint.other, catalog)
    });
    row(ui, "kind", |ui| {
        egui::ComboBox::from_id_salt("joint kind")
            .selected_text(joint.kind.label())
            .show_ui(ui, |ui| {
                for kind in JointKind::ALL {
                    if ui
                        .selectable_label(joint.kind == kind, kind.label())
                        .clicked()
                        && joint.kind != kind
                    {
                        joint.kind = kind;
                        // degrees of one kind are not the metres of another
                        joint.limits = None;
                        joint.motor = None;
                    }
                }
            });
    });
    row_hint(
        ui,
        "anchor",
        "Where the bodies are joined, seen from this entity.",
        |ui| {
            vec3(ui, &mut joint.anchor, 0.01);
        },
    );
    if joint.kind.has_axis() {
        let hint = match joint.kind {
            JointKind::Hinge => "What it turns around, seen from this entity.",
            JointKind::Slider => "What it slides along, seen from this entity.",
            _ => "What it twists around, seen from this entity.",
        };
        row_hint(ui, "axis", hint, |ui| vec3(ui, &mut joint.axis, 0.01));
    }
    let (unit, speed, hint) = match joint.kind {
        JointKind::Hinge => (
            "°",
            1.0,
            "How far it turns to either side of how it starts.",
        ),
        JointKind::Slider => (
            " m",
            0.01,
            "How far it slides to either side of where it starts.",
        ),
        JointKind::Distance => (
            " m",
            0.01,
            "The shortest and the longest it gets. Without, it stays as long as it starts.",
        ),
        _ => ("", 0.0, ""),
    };
    if !unit.is_empty() {
        row_hint(ui, "limits", hint, |ui| {
            let mut on = joint.limits.is_some();
            if theme::switch(ui, &mut on).changed() {
                joint.limits = on.then_some(match joint.kind {
                    JointKind::Hinge => [-45.0, 45.0],
                    JointKind::Slider => [-1.0, 1.0],
                    _ => [0.0, 2.0],
                });
            }
            if let Some([least, most]) = &mut joint.limits {
                let floor = if joint.kind == JointKind::Distance {
                    0.0
                } else {
                    f32::MIN
                };
                ui.add(
                    DragValue::new(least)
                        .speed(speed)
                        .range(floor..=*most)
                        .suffix(unit),
                );
                ui.add(
                    DragValue::new(most)
                        .speed(speed)
                        .range(*least..=f32::MAX)
                        .suffix(unit),
                );
            }
        });
    }
    if joint.kind == JointKind::Ball {
        row_hint(ui, "swing", "How far it leans away from its axis.", |ui| {
            optional(ui, &mut joint.swing, 45.0, |ui, value| {
                ui.add(
                    DragValue::new(value)
                        .speed(1.0)
                        .range(0.0..=180.0)
                        .suffix("°"),
                );
            });
        });
        row_hint(
            ui,
            "twist",
            "How far it turns around its axis, to either side.",
            |ui| {
                optional(ui, &mut joint.twist, 45.0, |ui, value| {
                    ui.add(
                        DragValue::new(value)
                            .speed(1.0)
                            .range(0.0..=180.0)
                            .suffix("°"),
                    );
                });
            },
        );
    }
    if joint.kind.has_motor() {
        let turns = joint.kind == JointKind::Hinge;
        row_hint(
            ui,
            "motor",
            "Drives it at a speed, as hard as its strength lets it.",
            |ui| {
                let mut on = joint.motor.is_some();
                if theme::switch(ui, &mut on).changed() {
                    let speed = if turns { 90.0 } else { 1.0 };
                    joint.motor = on.then_some(JointMotorDef {
                        speed,
                        ..Default::default()
                    });
                }
            },
        );
        if let Some(motor) = &mut joint.motor {
            row(ui, "speed", |ui| {
                let unit = if turns { "° /s" } else { " m/s" };
                fill(
                    ui,
                    DragValue::new(&mut motor.speed)
                        .speed(if turns { 1.0 } else { 0.01 })
                        .suffix(unit),
                );
            });
            let hint = if turns {
                "Newton metres it turns with at most."
            } else {
                "Newton it pushes with at most."
            };
            row_hint(ui, "strength", hint, |ui| {
                drag(ui, &mut motor.strength, 1.0, 0.0)
            });
        }
    }
    row_hint(
        ui,
        "softness",
        "Stiff at 0, more gives way like a spring.",
        |ui| {
            drag(ui, &mut joint.softness, 0.01, 0.0);
        },
    );
    row_hint(
        ui,
        "collide",
        "Whether the two bodies still bump into each other.",
        |ui| {
            theme::switch(ui, &mut joint.collide);
        },
    );
    row_hint(
        ui,
        "breaks at",
        "Newton it lets go at, 0 for never.",
        |ui| {
            drag(ui, &mut joint.breaks_at, 10.0, 0.0);
        },
    );
    if !catalog.body {
        row(ui, "", |ui| {
            ui.colored_label(theme::WARN, "needs a rigid body on this entity");
        });
    }
}

fn nav_modifier_ui(
    ui: &mut egui::Ui,
    modifier: &mut mge_format::NavModifierDef,
    catalog: &Catalog,
) {
    use mge_format::NavEffect;

    row(ui, "size", |ui| {
        vec3(ui, &mut modifier.size, 0.05);
        modifier.size = modifier.size.max(Vec3::splat(0.01));
    });
    let shown = [
        (theme::icon::PROHIBIT, "Block: nobody walks here"),
        (
            theme::icon::POLYGON,
            "Area: ground that costs more or less to cross",
        ),
    ];
    row(ui, "effect", |ui| {
        let now = usize::from(matches!(modifier.effect, NavEffect::Area(_)));
        if let Some(picked) = theme::segmented(ui, "nav effect", now, &shown) {
            modifier.effect = [NavEffect::Block, NavEffect::Area(1)][picked];
        }
    });
    if let NavEffect::Area(area) = &mut modifier.effect {
        row(ui, "area", |ui| {
            if catalog.nav_areas.is_empty() {
                ui.colored_label(theme::WARN, "the map settings name no areas");
                return;
            }
            let name = |area: u8| {
                (area as usize)
                    .checked_sub(1)
                    .and_then(|at| catalog.nav_areas.get(at))
            };
            let text = name(*area).copied().unwrap_or("missing");
            egui::ComboBox::from_id_salt("nav area")
                .selected_text(text)
                .show_ui(ui, |ui| {
                    for (index, option) in catalog.nav_areas.iter().enumerate() {
                        let number = index as u8 + 1;
                        if ui.selectable_label(*area == number, *option).clicked() {
                            *area = number;
                        }
                    }
                });
        });
    }
    row(ui, "", |ui| {
        ui.weak("counts when the navigation is baked");
    });
}

fn path_ui(ui: &mut egui::Ui, path: &mut mge_format::PathDef, catalog: &Catalog) {
    use mge_format::{PathCurve, PathDef};

    let curves = [PathCurve::Smooth, PathCurve::Straight];
    let shown = [
        (
            theme::icon::BEZIER_CURVE,
            "Smooth: a curve through the points",
        ),
        (
            theme::icon::LINE_SEGMENTS,
            "Straight: lines from point to point",
        ),
    ];
    row(ui, "curve", |ui| {
        let now = curves
            .iter()
            .position(|curve| *curve == path.curve)
            .unwrap_or(0);
        if let Some(picked) = theme::segmented(ui, "path curve", now, &shown) {
            path.curve = curves[picked];
        }
    });
    row_hint(
        ui,
        "closed",
        "The last point leads back to the first.",
        |ui| {
            theme::switch(ui, &mut path.closed);
        },
    );
    row_hint(ui, "colour", "Only the editor draws it.", |ui| {
        color_opaque(ui, &mut path.color)
    });
    row(ui, "length", |ui| {
        let length = mge_runtime::spline::Path::new(path.clone()).length();
        readout(ui, format!("{length:.1} m"));
    });
    let mut removed = None;
    let few = path.points.len() <= PathDef::FEWEST;
    for (index, point) in path.points.iter_mut().enumerate() {
        row(ui, &format!("point {}", index + 1), |ui| {
            ui.push_id(("path point", index), |ui| {
                ui.horizontal(|ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let width = (ui.available_width() - theme::CONTROL - gap).max(48.0);
                    ui.allocate_ui(egui::vec2(width, theme::CONTROL), |ui| {
                        vec3(ui, point, 0.05)
                    });
                    ui.add_enabled_ui(!few, |ui| {
                        if theme::icon_button(ui, theme::icon::TRASH, "Remove this point").clicked()
                        {
                            removed = Some(index);
                        }
                    });
                });
            });
        });
    }
    if let Some(index) = removed {
        path.remove(index);
    }
    row(ui, "", |ui| {
        ui.horizontal(|ui| {
            if theme::icon_button(ui, theme::icon::PLUS, "Add a point to the end").clicked() {
                let point = crate::path_edit::next_point(path);
                path.insert(path.points.len(), point);
            }
            let text = if catalog.editing_path {
                "Done"
            } else {
                "Edit points"
            };
            let button = theme::primary_button(ui, theme::icon::PENCIL_SIMPLE, text)
                .on_hover_text("Move, add and remove the points in the viewport (P)");
            if button.clicked() {
                catalog.wish.set(Some(Wish::EditPath));
            }
        });
    });
}

fn path_follower_ui(
    ui: &mut egui::Ui,
    follower: &mut mge_format::PathFollowerDef,
    catalog: &Catalog,
) {
    use mge_format::{PathAlign, PathEnd};

    row(ui, "path", |ui| {
        fields::entity_field_among(ui, &mut follower.path, &catalog.paths, catalog);
    });
    row_hint(
        ui,
        "speed",
        "Metres a second, negative runs backwards.",
        |ui| {
            fill(ui, DragValue::new(&mut follower.speed).speed(0.05));
        },
    );
    row_hint(
        ui,
        "start",
        "Where on the path it begins, from its start to its end.",
        |ui| {
            ui.add(theme::Slider::new(&mut follower.start, 0.0..=1.0));
        },
    );
    let ends = [
        ("stop", PathEnd::Stop),
        ("loop", PathEnd::Loop),
        ("ping pong", PathEnd::PingPong),
        ("despawn", PathEnd::Despawn),
    ];
    row_hint(
        ui,
        "at the end",
        "A closed path has no end and always goes round.",
        |ui| {
            let now = ends
                .iter()
                .find(|(_, end)| *end == follower.end)
                .map_or("stop", |(name, _)| *name);
            choice(ui, now, &mut follower.end, || ends.to_vec());
        },
    );
    let aligns = [PathAlign::None, PathAlign::Yaw, PathAlign::Full];
    let shown = [
        (theme::icon::PROHIBIT, "None: it keeps its rotation"),
        (
            theme::icon::COMPASS,
            "Yaw: it turns the way it goes and stays upright",
        ),
        (
            theme::icon::ARROW_BEND_UP_RIGHT,
            "Full: it also tilts with the path",
        ),
    ];
    row(ui, "align", |ui| {
        let now = aligns
            .iter()
            .position(|align| *align == follower.align)
            .unwrap_or(1);
        if let Some(picked) = theme::segmented(ui, "path align", now, &shown) {
            follower.align = aligns[picked];
        }
    });
    row_hint(
        ui,
        "offset",
        "Beside the path: x to the right, y up, z ahead.",
        |ui| {
            vec3(ui, &mut follower.offset, 0.05);
        },
    );
    row_hint(ui, "autoplay", "Moves as soon as it is there.", |ui| {
        theme::switch(ui, &mut follower.autoplay);
    });
}

fn follow_camera_ui(
    ui: &mut egui::Ui,
    camera: &mut mge_format::FollowCameraDef,
    catalog: &Catalog,
) {
    use mge_format::FollowMode;

    if !catalog.camera {
        row(ui, "", |ui| {
            ui.colored_label(theme::WARN, "needs a camera on this entity");
        });
    }
    row(ui, "target", |ui| {
        fields::entity_field(ui, &mut camera.target, catalog)
    });
    let modes = [
        FollowMode::Orbit,
        FollowMode::TopDown,
        FollowMode::Fixed,
        FollowMode::FirstPerson,
        FollowMode::Shoulder,
    ];
    let shown = [
        (theme::icon::ARROWS_CLOCKWISE, "Orbit: the player turns it"),
        (theme::icon::ARROW_DOWN, "Top down: from above, only zooms"),
        (theme::icon::LOCK, "Fixed: always from the same angle"),
        (
            theme::icon::EYE,
            "First person: from the eyes of the target",
        ),
        (theme::icon::USER, "Shoulder: close behind and to the side"),
    ];
    row(ui, "mode", |ui| {
        let now = modes
            .iter()
            .position(|mode| *mode == camera.mode)
            .unwrap_or(0);
        if let Some(picked) = theme::segmented(ui, "follow mode", now, &shown) {
            // the angle a mode starts with, unless it was set by hand
            if camera.pitch == mge_format::FollowCameraDef::pitch_of(camera.mode) {
                camera.pitch = mge_format::FollowCameraDef::pitch_of(modes[picked]);
            }
            camera.mode = modes[picked];
        }
    });
    if camera.mode != FollowMode::FirstPerson {
        row(ui, "distance", |ui| {
            drag(ui, &mut camera.distance, 0.05, 0.1)
        });
    }
    if camera.mode == FollowMode::Shoulder {
        row_hint(
            ui,
            "side",
            "Metres to the right, less than zero is the left shoulder.",
            |ui| {
                fill(ui, DragValue::new(&mut camera.side).speed(0.01));
            },
        );
    }
    row_hint(
        ui,
        "height",
        "How far above the target's origin it looks.",
        |ui| {
            drag(ui, &mut camera.height, 0.01, 0.0);
        },
    );
    let degrees = |ui: &mut egui::Ui, value: &mut f32, range| {
        ui.add(
            theme::Slider::new(value, range)
                .suffix("°")
                .fixed_decimals(0),
        );
    };
    row_hint(ui, "pitch", "Looking down is positive.", |ui| {
        degrees(ui, &mut camera.pitch, -89.0..=89.0);
    });
    row(ui, "yaw", |ui| degrees(ui, &mut camera.yaw, -180.0..=180.0));
    if camera.mode.turns() {
        row(ui, "min pitch", |ui| {
            degrees(ui, &mut camera.min_pitch, -89.0..=89.0)
        });
        row(ui, "max pitch", |ui| {
            degrees(ui, &mut camera.max_pitch, -89.0..=89.0)
        });
    }
    row_hint(
        ui,
        "smoothing",
        "Seconds it lags behind the target.",
        |ui| {
            drag(ui, &mut camera.smoothing, 0.005, 0.0);
        },
    );
    row_hint(
        ui,
        "collide",
        "Comes closer instead of looking through a wall.",
        |ui| {
            theme::switch(ui, &mut camera.collide);
        },
    );
}

fn particle_emitter_ui(
    ui: &mut egui::Ui,
    emitter: &mut mge_format::ParticleEmitterDef,
    catalog: &Catalog,
) {
    row(ui, "effect", |ui| {
        pick(ui, "effect", &mut emitter.effect, &catalog.effects);
    });
    row_hint(ui, "autoplay", "Starts with the map.", |ui| {
        theme::switch(ui, &mut emitter.autoplay);
    });
    row_hint(
        ui,
        "scale",
        "Sizes, speeds and the shape grow with it.",
        |ui| {
            drag(ui, &mut emitter.scale, 0.01, 0.01);
        },
    );
    row(ui, "", |ui| {
        let button = ui.add_enabled(emitter.effect.is_some(), egui::Button::new("Edit effect"));
        if button.clicked()
            && let Some(effect) = &emitter.effect
        {
            catalog.wish.set(Some(Wish::OpenEffect(effect.clone())));
        }
    });
}

fn audio_source_ui(ui: &mut egui::Ui, source: &mut mge_format::AudioSourceDef, catalog: &Catalog) {
    row(ui, "sound", |ui| {
        pick(ui, "sound", &mut source.sound, &catalog.sounds);
    });
    row_hint(ui, "autoplay", "Starts with the map.", |ui| {
        theme::switch(ui, &mut source.autoplay);
    });
    row(ui, "looping", |ui| {
        theme::switch(ui, &mut source.looping);
    });
    row(ui, "volume", |ui| {
        fill(
            ui,
            theme::Slider::new(&mut source.volume, 0.0..=2.0).fixed_decimals(2),
        );
    });
    row_hint(
        ui,
        "spatial",
        "Gets quieter with distance and comes from its direction.",
        |ui| {
            theme::switch(ui, &mut source.spatial);
        },
    );
    if source.spatial {
        row_hint(
            ui,
            "full volume",
            "Full volume up to this distance.",
            |ui| {
                drag(ui, &mut source.reference_distance, 0.05, 0.01);
            },
        );
        row_hint(ui, "silent", "Silent from this distance on.", |ui| {
            drag(ui, &mut source.max_distance, 0.1, 0.01);
        });
        source.max_distance = source.max_distance.max(source.reference_distance);
        let hint = "How much a wall between it and the listener dulls it, 0 for a sound that goes through everything.";
        row_hint(ui, "occlusion", hint, |ui| {
            fill(
                ui,
                theme::Slider::new(&mut source.occlusion, 0.0..=1.0).fixed_decimals(2),
            );
        });
    }
    row(ui, "", |ui| {
        let Some(sound) = &source.sound else {
            ui.add_enabled(false, egui::Button::new("Play"));
            return;
        };
        let playing = catalog.playing == Some(sound.as_str());
        let text = if playing { "Stop" } else { "Play" };
        let button = ui
            .button(text)
            .on_hover_text("Plays it here, not where it stands in the map.");
        if button.clicked() {
            catalog.wish.set(Some(Wish::Listen(sound.clone())));
        }
    });
}

pub(super) fn new_sprite(image: &str) -> SpriteDef {
    SpriteDef {
        image: AssetRef::new(image),
        color: Rgba::WHITE,
        size: Some(Vec2::ONE),
        flip_x: false,
        flip_y: false,
        material: None,
        ..SpriteDef::new("")
    }
}

pub(super) fn new_tilemap(tileset: &str) -> TilemapLayerDef {
    TilemapLayerDef {
        tileset: AssetRef::new(tileset),
        tile_size: UVec2::splat(16),
        world_tile_size: Vec2::ONE,
        chunk_size: 32,
        chunks: Vec::new(),
        autotiles: Vec::new(),
    }
}

fn sprite_ui(ui: &mut egui::Ui, sprite: &mut SpriteDef, catalog: &Catalog) {
    row_hint(
        ui,
        "sheet",
        "A sheet gives the sprite frames and animations.",
        |ui| {
            pick(ui, "sprite sheet", &mut sprite.sheet, &catalog.sheets);
        },
    );
    match &sprite.sheet {
        None => row(ui, "image", |ui| {
            pick_required(ui, "sprite image", &mut sprite.image, &catalog.images);
        }),
        Some(sheet) => {
            let def = catalog.sheet(sheet);
            row(ui, "frame", |ui| {
                let names = def.into_iter().flat_map(|def| &def.frames);
                names_choice(
                    ui,
                    "sprite frame",
                    &mut sprite.frame,
                    names.map(|frame| frame.name.as_str()),
                );
            });
            row(ui, "", |ui| {
                if ui.button("Edit sheet").clicked() {
                    catalog.wish.set(Some(Wish::OpenSheet(sheet.clone())));
                }
            });
        }
    }
    row(ui, "color", |ui| color(ui, &mut sprite.color));
    row(ui, "size", |ui| {
        let mut custom = sprite.size.is_some();
        if theme::switch(ui, &mut custom).changed() {
            sprite.size = custom.then_some(Vec2::ONE);
        }
        match &mut sprite.size {
            Some(size) => vec2(ui, size, 0.05),
            None => {
                ui.weak("Image size");
            }
        }
    });
    row(ui, "flip", |ui| {
        theme::labeled_switch(ui, &mut sprite.flip_x, "X");
        theme::labeled_switch(ui, &mut sprite.flip_y, "Y");
    });
    let hint =
        "Where the sprite is held, 0 to 1 from the bottom left. Off uses the pivot of the frame.";
    row_hint(ui, "anchor", hint, |ui| {
        let mut custom = sprite.anchor.is_some();
        if theme::switch(ui, &mut custom).changed() {
            sprite.anchor = custom.then_some(Vec2::splat(0.5));
        }
        match &mut sprite.anchor {
            Some(anchor) => {
                vec2(ui, anchor, 0.01);
                *anchor = anchor.clamp(Vec2::ZERO, Vec2::ONE);
            }
            None => {
                ui.weak(if sprite.sheet.is_some() {
                    "Pivot of the frame"
                } else {
                    "Center"
                });
            }
        }
    });
    if sprite.sheet.is_none() {
        return;
    }
    use mge_format::SpriteDraw;
    row_hint(
        ui,
        "fill",
        "How the frame fills a size other than its own.",
        |ui| {
            use theme::icon;
            let draws = [
                (icon::ARROWS_OUT, "Stretched"),
                (icon::FRAME_CORNERS, "Sliced, the borders keep their size"),
                (icon::GRID_FOUR, "Tiled"),
            ];
            let current = match sprite.draw {
                SpriteDraw::Normal => 0,
                SpriteDraw::Sliced => 1,
                SpriteDraw::Tiled { .. } => 2,
            };
            if let Some(picked) = theme::segmented(ui, "sprite draw", current, &draws) {
                sprite.draw = [
                    SpriteDraw::Normal,
                    SpriteDraw::Sliced,
                    SpriteDraw::Tiled { x: true, y: true },
                ][picked];
            }
        },
    );
    if let SpriteDraw::Tiled { x, y } = &mut sprite.draw {
        row(ui, "repeat", |ui| {
            theme::labeled_switch(ui, x, "X");
            theme::labeled_switch(ui, y, "Y");
        });
    }
}

fn sprite_animator_ui(
    ui: &mut egui::Ui,
    animator: &mut mge_format::SpriteAnimatorDef,
    catalog: &Catalog,
) {
    let Some(sheet) = catalog.sprite_sheet else {
        row(ui, "", |ui| {
            ui.weak("needs a sprite with a sheet");
        });
        return;
    };
    row(ui, "animation", |ui| {
        let names = sheet.animations.iter().map(|anim| anim.name.as_str());
        names_choice(ui, "sprite animation", &mut animator.animation, names);
    });
    row_hint(ui, "autoplay", "Starts with the map.", |ui| {
        theme::switch(ui, &mut animator.autoplay);
    });
    row(ui, "speed", |ui| drag(ui, &mut animator.speed, 0.01, 0.0));
    row_hint(
        ui,
        "random start",
        "Starts somewhere in the animation so a crowd does not move as one.",
        |ui| {
            theme::switch(ui, &mut animator.random_start);
        },
    );
}

/// Dropdown over names, one that is gone stays shown.
fn names_choice<'n>(
    ui: &mut egui::Ui,
    salt: &str,
    value: &mut String,
    names: impl Iterator<Item = &'n str>,
) {
    let text = if value.is_empty() {
        "none"
    } else {
        value.as_str()
    }
    .to_owned();
    egui::ComboBox::from_id_salt(salt)
        .selected_text(text)
        .show_ui(ui, |ui| {
            let mut any = false;
            for name in names {
                any = true;
                if ui.selectable_label(value == name, name).clicked() {
                    *value = name.to_owned();
                }
            }
            if !any {
                ui.weak("The sheet has none");
            }
        });
}

fn tilemap_ui(ui: &mut egui::Ui, layer: &mut TilemapLayerDef, catalog: &Catalog) {
    row(ui, "tileset", |ui| {
        pick_required(ui, "tileset", &mut layer.tileset, &catalog.images);
    });
    row(ui, "tile pixels", |ui| uvec2(ui, &mut layer.tile_size));
    row(ui, "tile size", |ui| {
        vec2(ui, &mut layer.world_tile_size, 0.05)
    });
    row(ui, "chunk size", |ui| {
        // the placed tiles are stored per chunk
        ui.add_enabled_ui(catalog.tiles == 0, |ui| {
            fill(ui, DragValue::new(&mut layer.chunk_size).range(1..=256));
        });
    });
    row(ui, "tiles", |ui| {
        ui.label(catalog.tiles.to_string());
        if ui.small_button("Clear").clicked() {
            catalog.wish.set(Some(Wish::ClearTiles));
        }
    });
}

fn same_kind(a: &ComponentDef, b: &ComponentDef) -> bool {
    // game components are told apart by their name
    if let (ComponentDef::Game(a), ComponentDef::Game(b)) = (a, b) {
        return a.name == b.name;
    }
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Overrides an instance puts on the entities of its prefab.
fn instance_ui(ui: &mut egui::Ui, instance: &mut PrefabInstanceDef, catalog: &Catalog) {
    grid(ui, "instance", |ui| {
        row(ui, "prefab", |ui| readout(ui, instance.prefab.as_str()));
    });
    let Some(prefab) = catalog
        .prefabs
        .iter()
        .find(|prefab| prefab.path == instance.prefab)
    else {
        ui.weak("Prefab is not part of the project");
        return;
    };
    theme::section(ui, "Overrides");
    ui.horizontal(|ui| {
        let any = !instance.overrides.is_empty();
        let apply = ui.add_enabled(any, egui::Button::new("Apply to Prefab"));
        if apply
            .on_hover_text("Writes these changes into the prefab, for every instance of it")
            .clicked()
        {
            catalog.wish.set(Some(Wish::ApplyInstance));
        }
        let revert = ui.add_enabled(any, egui::Button::new("Revert"));
        if revert
            .on_hover_text("Drops these changes, the instance is like the prefab again")
            .clicked()
        {
            instance.overrides.clear();
        }
    });
    let entities = prefab.def.entities.clone();
    targets_ui(ui, instance, &entities, &[], catalog);
    added_ui(ui, instance, catalog);
}

/// Entities of a prefab an instance can change, those of nested prefabs inside them.
fn targets_ui(
    ui: &mut egui::Ui,
    instance: &mut PrefabInstanceDef,
    entities: &[EntityDef],
    path: &[EntityId],
    catalog: &Catalog,
) {
    // a prefab that contains itself would go on for ever
    if path.len() >= 8 {
        return;
    }
    for target in entities {
        let at = |o: &PrefabOverride| o.path == path && o.target == target.id;
        let removed =
            (instance.overrides.iter()).any(|o| at(o) && matches!(o.patch, OverridePatch::Removed));
        let count = instance.overrides.iter().filter(|o| at(o)).count();
        let title = match (removed, count) {
            (true, _) => format!("{} (left out)", target.name),
            (false, 0) => target.name.clone(),
            (false, count) => format!("{} ({count})", target.name),
        };
        let salt = (path.iter().map(|id| id.0).collect::<Vec<_>>(), target.id.0);
        ui.push_id(salt, |ui| {
            egui::CollapsingHeader::new(title)
                .id_salt("target")
                .show(ui, |ui| {
                    let mut keep = !removed;
                    let toggle = ui.checkbox(&mut keep, "Part of this instance");
                    if toggle
                        .on_hover_text("Unticked the entity and its children are left out")
                        .changed()
                    {
                        if keep {
                            (instance.overrides)
                                .retain(|o| !(at(o) && matches!(o.patch, OverridePatch::Removed)));
                        } else {
                            instance.overrides.push(PrefabOverride {
                                path: path.to_vec(),
                                target: target.id,
                                patch: OverridePatch::Removed,
                            });
                        }
                    }
                    if !keep {
                        return;
                    }
                    override_ui(ui, instance, path, target, catalog);
                    let nested = target
                        .components
                        .iter()
                        .find_map(|component| match component {
                            ComponentDef::PrefabInstance(nested) => Some(nested),
                            _ => None,
                        });
                    let inner = nested.and_then(|nested| {
                        (catalog.prefabs.iter()).find(|prefab| prefab.path == nested.prefab)
                    });
                    if let Some(inner) = inner {
                        theme::section(ui, "Inside");
                        let mut deeper = path.to_vec();
                        deeper.push(target.id);
                        targets_ui(ui, instance, &inner.def.entities, &deeper, catalog);
                    }
                });
        });
    }
}

/// Ids of added entities start far above those of prefabs.
const ADDED_IDS: u64 = 1 << 40;

/// Entities an instance has that its prefab does not.
fn added_ui(ui: &mut egui::Ui, instance: &mut PrefabInstanceDef, catalog: &Catalog) {
    theme::section(ui, "Added");
    let mut gone = None;
    for (index, added) in instance.overrides.iter_mut().enumerate() {
        let OverridePatch::Added(entity) = &mut added.patch else {
            continue;
        };
        if !added.path.is_empty() {
            continue;
        }
        ui.push_id(("added", added.target.0), |ui| {
            egui::CollapsingHeader::new(entity.name.clone())
                .id_salt("added")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut entity.name);
                        if theme::icon_button(ui, theme::icon::TRASH, "Leave it out again")
                            .clicked()
                        {
                            gone = Some(index);
                        }
                    });
                    transform_ui(ui, &mut entity.transform);
                    entity_rest(ui, entity, catalog);
                });
        });
    }
    if let Some(index) = gone {
        instance.overrides.remove(index);
    }
    if ui
        .button("Add entity")
        .on_hover_text("An entity only this instance has")
        .clicked()
    {
        let next = (instance.overrides.iter())
            .map(|o| o.target.0 + 1)
            .filter(|id| *id > ADDED_IDS)
            .max()
            .unwrap_or(ADDED_IDS + 1);
        let entity = EntityDef::new(EntityId(next), "entity");
        instance.overrides.push(PrefabOverride::new(
            EntityId(next),
            OverridePatch::Added(Box::new(entity)),
        ));
    }
}

fn override_ui(
    ui: &mut egui::Ui,
    instance: &mut PrefabInstanceDef,
    path: &[EntityId],
    target: &EntityDef,
    catalog: &Catalog,
) {
    let at = |o: &PrefabOverride| o.path == path && o.target == target.id;
    let mut transform = None;
    let mut components = Vec::new();
    let mut properties = BTreeMap::new();
    for patch in instance
        .overrides
        .iter()
        .filter(|o| at(o))
        .map(|o| &o.patch)
    {
        match patch {
            OverridePatch::Transform(value) => transform = Some(*value),
            OverridePatch::Component(value) => components.push(value.clone()),
            OverridePatch::Property(name, value) => {
                properties.insert(name.clone(), value.clone());
            }
            // the hierarchy shows what is added or left out
            OverridePatch::Removed | OverridePatch::Added(_) => {}
        }
    }
    let before = (transform, components.clone(), properties.clone());

    let mut on = transform.is_some();
    if theme::labeled_switch(ui, &mut on, "Transform").changed() {
        transform = on.then_some(target.transform);
    }
    if let Some(transform) = &mut transform {
        transform_ui(ui, transform);
    }

    // a patch replaces the first component of its kind, so one row per kind
    let mut kinds: Vec<ComponentDef> = Vec::new();
    for component in target.components.iter().chain(&components) {
        let nested = matches!(component, ComponentDef::PrefabInstance(_));
        if !nested && !kinds.iter().any(|kind| same_kind(kind, component)) {
            kinds.push(component.clone());
        }
    }
    for (index, base) in kinds.iter().enumerate() {
        ui.push_id(index, |ui| {
            let slot = components.iter().position(|c| same_kind(c, base));
            let mut on = slot.is_some();
            if theme::labeled_switch(ui, &mut on, component_name(base)).changed() {
                match slot {
                    Some(slot) => {
                        components.remove(slot);
                    }
                    None => components.push(base.clone()),
                }
            }
            if let Some(component) = components.iter_mut().find(|c| same_kind(c, base)) {
                component_ui(ui, component, catalog);
            }
        });
    }

    theme::section(ui, "Properties");
    properties_ui(ui, &mut properties, catalog);

    if (&transform, &components, &properties) != (&before.0, &before.1, &before.2) {
        // what is left out or added is no field of the entity
        let fields = |o: &PrefabOverride| {
            at(o) && !matches!(o.patch, OverridePatch::Removed | OverridePatch::Added(_))
        };
        instance.overrides.retain(|o| !fields(o));
        let patches = transform
            .map(OverridePatch::Transform)
            .into_iter()
            .chain(components.into_iter().map(OverridePatch::Component))
            .chain(
                properties
                    .into_iter()
                    .map(|(name, value)| OverridePatch::Property(name, value)),
            );
        instance
            .overrides
            .extend(patches.map(|patch| PrefabOverride {
                path: path.to_vec(),
                target: target.id,
                patch,
            }));
    }
}

const PROPERTY_TYPES: [(&str, fn() -> PropertyValue); 10] = [
    ("bool", || PropertyValue::Bool(false)),
    ("int", || PropertyValue::Int(0)),
    ("float", || PropertyValue::Float(0.0)),
    ("text", || PropertyValue::String(String::new())),
    ("vec3", || PropertyValue::Vec3(Vec3::ZERO)),
    ("color", || PropertyValue::Color(Rgba::WHITE)),
    ("asset", || PropertyValue::Asset(AssetRef(String::new()))),
    ("vec2", || PropertyValue::Vec2(Vec2::ZERO)),
    ("entity", || PropertyValue::Entity(None)),
    ("list", || PropertyValue::List(Vec::new())),
];

fn property_type(value: &PropertyValue) -> &'static str {
    match value {
        PropertyValue::Bool(_) => "bool",
        PropertyValue::Int(_) => "int",
        PropertyValue::Float(_) => "float",
        PropertyValue::String(_) => "text",
        PropertyValue::Vec3(_) => "vec3",
        PropertyValue::Color(_) => "color",
        PropertyValue::Asset(_) => "asset",
        PropertyValue::Vec2(_) => "vec2",
        PropertyValue::Entity(_) => "entity",
        PropertyValue::List(_) => "list",
        PropertyValue::Enum(_) => "enum",
        PropertyValue::Struct(_) => "struct",
        PropertyValue::Big(_) => "big",
        PropertyValue::Growth(_) => "growth",
        PropertyValue::Modifier(_) => "modifier",
    }
}

/// Free form values a game reads from the spawned entity.
fn properties_ui(
    ui: &mut egui::Ui,
    properties: &mut BTreeMap<String, PropertyValue>,
    catalog: &Catalog,
) {
    let mut remove = None;
    for (index, (name, value)) in properties.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(name);
                property_value(ui, value, catalog);
                if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                    remove = Some(name.clone());
                }
            });
        });
    }
    if let Some(name) = remove {
        properties.remove(&name);
    }

    // the name of the next property lives in the ui until it is added
    let id = ui.id().with("new property");
    let mut name = ui
        .data_mut(|data| data.get_temp::<String>(id))
        .unwrap_or_default();
    // the button keeps its place, the name takes what is left.
    // one row high, a bare layout would take all the height that is left
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        let key = name.trim().to_owned();
        let free = !key.is_empty() && !properties.contains_key(&key);
        let add = ui.add_enabled(free, egui::Button::new("Add")).clicked();
        ui.add(
            egui::TextEdit::singleline(&mut name)
                .desired_width(f32::INFINITY)
                .hint_text("property name"),
        );
        if add {
            properties.insert(key, PropertyValue::Bool(false));
            name.clear();
        }
    });
    ui.data_mut(|data| data.insert_temp(id, name));
}

fn property_value(ui: &mut egui::Ui, value: &mut PropertyValue, catalog: &Catalog) {
    let current = property_type(value);
    egui::ComboBox::from_id_salt("type")
        .selected_text(current)
        .width(PROPERTY_TYPE_WIDTH)
        .show_ui(ui, |ui| {
            for (label, make) in PROPERTY_TYPES {
                if ui.selectable_label(label == current, label).clicked() && label != current {
                    *value = make();
                }
            }
        });
    match value {
        PropertyValue::Bool(value) => {
            theme::switch(ui, value);
        }
        PropertyValue::Int(value) => {
            ui.add(DragValue::new(value));
        }
        PropertyValue::Float(value) => {
            ui.add(DragValue::new(value).speed(0.05));
        }
        PropertyValue::String(value) => {
            ui.text_edit_singleline(value);
        }
        PropertyValue::Vec3(value) => vec3(ui, value, 0.05),
        PropertyValue::Color(value) => color(ui, value),
        PropertyValue::Asset(value) => {
            ui.text_edit_singleline(&mut value.0);
        }
        PropertyValue::Vec2(value) => vec2(ui, value, 0.05),
        PropertyValue::Entity(value) => {
            let size = egui::vec2(200.0, ui.spacing().interact_size.y);
            ui.allocate_ui(size, |ui| fields::entity_field(ui, value, catalog));
        }
        PropertyValue::List(items) => {
            let mut remove = None;
            ui.vertical(|ui| {
                for (index, item) in items.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            property_value(ui, item, catalog);
                            if theme::icon_button(ui, theme::icon::TRASH, "Remove item").clicked() {
                                remove = Some(index);
                            }
                        });
                    });
                }
                if theme::icon_button(ui, theme::icon::PLUS, "Add item").clicked() {
                    // more of what the list holds already
                    let new = items.last().map_or(PropertyValue::Float(0.0), |last| {
                        let kind = property_type(last);
                        let make = PROPERTY_TYPES.iter().find(|(label, _)| *label == kind);
                        make.map_or_else(|| last.clone(), |(_, make)| make())
                    });
                    items.push(new);
                }
            });
            if let Some(index) = remove {
                items.remove(index);
            }
        }
        // only game components make these
        PropertyValue::Enum(_)
        | PropertyValue::Struct(_)
        | PropertyValue::Big(_)
        | PropertyValue::Growth(_)
        | PropertyValue::Modifier(_) => {
            ui.label(fields::summary(value));
        }
    }
}

fn component_name(component: &ComponentDef) -> &str {
    match component {
        ComponentDef::Model(_) => "model",
        ComponentDef::Mesh(_) => "mesh",
        ComponentDef::Sprite(_) => "sprite",
        ComponentDef::TilemapLayer(_) => "tilemap layer",
        ComponentDef::Light(_) => "light",
        ComponentDef::Camera(_) => "camera",
        ComponentDef::Collider(_) => "collider",
        ComponentDef::RigidBody(_) => "rigid body",
        ComponentDef::PrefabInstance(_) => "prefab instance",
        ComponentDef::Lod(_) => "level of detail",
        ComponentDef::DepthOfField(_) => "depth of field",
        ComponentDef::Animator(_) => "animator",
        ComponentDef::Behavior(_) => "behavior",
        ComponentDef::Game(game) => &game.name,
        ComponentDef::Marker(_) => "marker",
        ComponentDef::Interactable(_) => "interactable",
        ComponentDef::Trigger(_) => "trigger",
        ComponentDef::AudioSource(_) => "audio source",
        ComponentDef::AudioListener => "audio listener",
        ComponentDef::ReverbZone(_) => "reverb zone",
        ComponentDef::ParticleEmitter(_) => "particle emitter",
        ComponentDef::CharacterController(_) => "character controller",
        ComponentDef::FollowCamera(_) => "follow camera",
        ComponentDef::Follow2d(_) => "2d follow camera",
        ComponentDef::NavAgent(_) => "navigation agent",
        ComponentDef::Perception(_) => "perception",
        ComponentDef::NavModifier(_) => "navigation modifier",
        ComponentDef::NavObstacle(_) => "navigation obstacle",
        ComponentDef::Joint(_) => "joint",
        ComponentDef::Vehicle(_) => "vehicle",
        ComponentDef::Ragdoll(_) => "ragdoll",
        ComponentDef::Path(_) => "path",
        ComponentDef::PathFollower(_) => "path follower",
        ComponentDef::Water(_) => "water",
        ComponentDef::Decal(_) => "decal",
        ComponentDef::ReflectionProbe(_) => "reflection probe",
        ComponentDef::LightVolume(_) => "light volume",
        ComponentDef::FogVolume(_) => "fog volume",
        ComponentDef::SpriteAnimator(_) => "sprite animator",
    }
}

/// The kinds the markers of a map have, each once and sorted.
fn marker_kinds(entities: &[EntityDef]) -> Vec<&str> {
    let components = entities.iter().flat_map(|entity| &entity.components);
    let mut kinds: Vec<&str> = components
        .filter_map(|component| match component {
            ComponentDef::Marker(marker) if !marker.kind.is_empty() => Some(marker.kind.as_str()),
            _ => None,
        })
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

/// The collider a new trigger zone reports through.
pub(super) fn sensor_box() -> ColliderDef {
    ColliderDef {
        sensor: true,
        ..ColliderDef::new(ColliderShape::Box {
            size: Vec3::splat(2.0),
        })
    }
}

fn trigger_ui(ui: &mut egui::Ui, trigger: &mut TriggerDef, catalog: &Catalog) {
    if !catalog.sensor {
        ui.horizontal(|ui| {
            ui.colored_label(theme::WARN, "needs a sensor collider");
            if ui.button("Add").clicked() {
                catalog.wish.set(Some(Wish::AddSensor));
            }
        });
    }
    grid(ui, "trigger", |ui| {
        row_hint(ui, "name", "What the game tells zones apart by.", |ui| {
            let width = ui.available_width();
            theme::text_field(ui, &mut trigger.name, "", width);
        });
        row_hint(
            ui,
            "once",
            "Stops reporting after the first entity entered.",
            |ui| {
                theme::switch(ui, &mut trigger.once);
            },
        );
    });
    let title = format!("Only tags ({})", trigger.tags.len());
    let mut add = false;
    let mut remove = None;
    theme::fold(
        ui,
        "trigger tags",
        &title,
        |ui| add = theme::icon_button(ui, theme::icon::PLUS, "Add tag").clicked(),
        |ui| {
            for (index, tag) in trigger.tags.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                            remove = Some(index);
                        }
                        ui.add(egui::TextEdit::singleline(tag).desired_width(f32::INFINITY));
                    });
                });
            }
            if trigger.tags.is_empty() {
                ui.weak("Everything counts.");
            }
        },
    );
    if let Some(index) = remove {
        trigger.tags.remove(index);
    }
    if add {
        trigger.tags.push(String::new());
    }
}

fn interactable_ui(ui: &mut egui::Ui, interactable: &mut InteractableDef, catalog: &Catalog) {
    if !catalog.visible && !catalog.solid {
        ui.colored_label(theme::WARN, "nothing to click, add a model, mesh or sprite");
    }
    grid(ui, "interactable", |ui| {
        row(ui, "enabled", |ui| {
            theme::switch(ui, &mut interactable.enabled);
        });
        row_hint(ui, "shape", "What the pointer has to hit.", |ui| {
            let usable = catalog.solid || interactable.shape == InteractShape::Collider;
            ui.add_enabled_ui(usable, |ui| {
                let current = match interactable.shape {
                    InteractShape::Visual => "visual",
                    InteractShape::Collider => "collider",
                };
                choice(ui, current, &mut interactable.shape, || {
                    vec![
                        ("visual", InteractShape::Visual),
                        ("collider", InteractShape::Collider),
                    ]
                });
            })
            .response
            .on_disabled_hover_text("add a collider first");
        });
        row_hint(
            ui,
            "max distance",
            "How far the camera may be away, 0 for any distance.",
            |ui| {
                let drag = DragValue::new(&mut interactable.max_distance)
                    .speed(0.1)
                    .range(0.0..=f32::MAX)
                    .custom_formatter(|value, _| {
                        if value <= 0.0 {
                            "unlimited".to_owned()
                        } else {
                            format!("{value:.1}")
                        }
                    });
                ui.add_sized(ui.available_size(), drag);
            },
        );
        row_hint(
            ui,
            "highlight",
            "Glow while the pointer is over it.",
            |ui| {
                let mut on = interactable.highlight.is_some();
                if theme::switch(ui, &mut on).changed() {
                    interactable.highlight = on.then(|| Rgba::rgb(0.25, 0.25, 0.25));
                }
                if let Some(tint) = &mut interactable.highlight {
                    color_opaque(ui, tint);
                }
            },
        );
        row(ui, "cursor", |ui| {
            let current = match interactable.cursor {
                InteractCursor::Default => "default",
                InteractCursor::Pointer => "pointer",
                InteractCursor::Grab => "grab",
            };
            choice(ui, current, &mut interactable.cursor, || {
                vec![
                    ("default", InteractCursor::Default),
                    ("pointer", InteractCursor::Pointer),
                    ("grab", InteractCursor::Grab),
                ]
            });
        });
        row_hint(
            ui,
            "repeat",
            "Clicks per second while the button is held, 0 for none.",
            |ui| {
                let drag = DragValue::new(&mut interactable.repeat)
                    .speed(0.1)
                    .range(0.0..=60.0)
                    .suffix(" /s");
                ui.add_sized(ui.available_size(), drag);
            },
        );
        row_hint(ui, "hint", "Text the game may show while hovering.", |ui| {
            let width = ui.available_width();
            theme::text_field(ui, &mut interactable.hint, "", width);
        });
    });
}

fn marker_ui(ui: &mut egui::Ui, marker: &mut MarkerDef, catalog: &Catalog) {
    row_hint(ui, "kind", "What the game looks this marker up by.", |ui| {
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let width = (ui.available_width() - theme::CONTROL - gap).max(24.0);
            theme::text_field(ui, &mut marker.kind, "player_start", width);
            // the kinds already in the map, so they are not typed twice
            let others = !catalog.marker_kinds.is_empty();
            ui.add_enabled_ui(others, |ui| {
                let list = theme::icon_button(ui, theme::icon::CARET_DOWN, "Kinds in this map");
                egui::Popup::menu(&list).show(|ui| {
                    for kind in &catalog.marker_kinds {
                        if ui.selectable_label(*kind == marker.kind, *kind).clicked() {
                            marker.kind = (*kind).to_owned();
                        }
                    }
                });
            });
        });
    });
    let current = match marker.shape {
        MarkerShape::Point => "point",
        MarkerShape::Box { .. } => "box",
        MarkerShape::Sphere { .. } => "sphere",
    };
    row(ui, "shape", |ui| {
        choice(ui, current, &mut marker.shape, || {
            vec![
                ("point", MarkerShape::Point),
                ("box", MarkerShape::Box { size: Vec3::ONE }),
                ("sphere", MarkerShape::Sphere { radius: 0.5 }),
            ]
        });
    });
    match &mut marker.shape {
        MarkerShape::Point => {}
        MarkerShape::Box { size } => row(ui, "size", |ui| vec3(ui, size, 0.05)),
        MarkerShape::Sphere { radius } => row(ui, "radius", |ui| drag(ui, radius, 0.05, 0.0)),
    }
    row(ui, "color", |ui| color_opaque(ui, &mut marker.color));
}

fn mesh_ui(ui: &mut egui::Ui, mesh: &mut MeshDef, catalog: &Catalog) {
    let current = match mesh.shape {
        MeshShape::Cuboid { .. } => "cuboid",
        MeshShape::Sphere { .. } => "sphere",
        MeshShape::Capsule { .. } => "capsule",
        MeshShape::Cylinder { .. } => "cylinder",
        MeshShape::Plane { .. } => "plane",
        MeshShape::Asset { .. } => "asset",
    };
    row(ui, "shape", |ui| {
        choice(ui, current, &mut mesh.shape, || {
            vec![
                ("cuboid", MeshShape::Cuboid { size: Vec3::ONE }),
                ("sphere", MeshShape::Sphere { radius: 0.5 }),
                (
                    "capsule",
                    MeshShape::Capsule {
                        radius: 0.5,
                        height: 2.0,
                    },
                ),
                (
                    "cylinder",
                    MeshShape::Cylinder {
                        radius: 0.5,
                        height: 1.0,
                    },
                ),
                (
                    "plane",
                    MeshShape::Plane {
                        size: Vec2::splat(10.0),
                    },
                ),
                (
                    "asset",
                    MeshShape::Asset {
                        source: AssetRef::new(""),
                        mesh: 0,
                        primitive: 0,
                    },
                ),
            ]
        });
    });
    match &mut mesh.shape {
        MeshShape::Cuboid { size } => row(ui, "size", |ui| vec3(ui, size, 0.05)),
        MeshShape::Sphere { radius } => row(ui, "radius", |ui| drag(ui, radius, 0.02, 0.0)),
        MeshShape::Capsule { radius, height } | MeshShape::Cylinder { radius, height } => {
            row(ui, "radius", |ui| drag(ui, radius, 0.02, 0.0));
            row(ui, "height", |ui| drag(ui, height, 0.02, 0.0));
        }
        MeshShape::Plane { size } => row(ui, "size", |ui| vec2(ui, size, 0.05)),
        MeshShape::Asset {
            source,
            mesh,
            primitive,
        } => {
            row(ui, "file", |ui| {
                pick_required(ui, "file", source, &catalog.models)
            });
            row(ui, "mesh", |ui| {
                fill(ui, DragValue::new(mesh));
            });
            row(ui, "primitive", |ui| {
                fill(ui, DragValue::new(primitive));
            });
        }
    }
    row(ui, "material", |ui| {
        pick(ui, "material", &mut mesh.material, &catalog.materials);
    });
    row(ui, "cast shadows", |ui| {
        theme::switch(ui, &mut mesh.cast_shadows);
    });
}

fn model_ui(ui: &mut egui::Ui, model: &mut ModelDef, catalog: &Catalog) {
    row(ui, "file", |ui| {
        pick_required(ui, "file", &mut model.source, &catalog.models);
    });
    row(ui, "scene", |ui| {
        fill(ui, DragValue::new(&mut model.scene));
    });
}

/// The detail levels belong to the model file of the entity, the file is named after it.
fn lod_ui(ui: &mut egui::Ui, lod: &mut LodDef, catalog: &Catalog) {
    let Some((model, _)) = catalog
        .lod_model
        .as_ref()
        .filter(|(model, _)| !model.as_str().is_empty())
    else {
        match &catalog.lod_prefab {
            Some(prefab) => prefab_lod_ui(ui, lod, prefab, catalog),
            None => row(ui, "file", |ui| {
                ui.weak("needs a model, a mesh from a file or a prefab on this node");
            }),
        }
        return;
    };
    if lod.asset.as_str().is_empty() {
        lod.asset = LodAssetDef::path_for(model);
    }
    row(ui, "file", |ui| readout(ui, lod.asset.as_str()));
    row(ui, "", |ui| {
        let button = ui
            .button("Edit in LOD tab")
            .on_hover_text("Sets up the simpler versions the model is drawn with from afar.");
        if button.clicked() {
            catalog.wish.set(Some(Wish::EditLod(lod.asset.clone())));
        }
    });
}

/// From afar a placed prefab is drawn as a picture of all of it, the models in
/// it keep their own levels up to there.
fn prefab_lod_ui(
    ui: &mut egui::Ui,
    lod: &mut LodDef,
    (prefab, stand_in, baking, setup): &(AssetRef, Option<f32>, bool, crate::impostor::Setup),
    catalog: &Catalog,
) {
    if lod.asset.as_str().is_empty() {
        lod.asset = LodAssetDef::path_for(prefab);
    }
    row(ui, "file", |ui| readout(ui, lod.asset.as_str()));
    row(ui, "impostor", |ui| {
        if let Some(mut distance) = *stand_in {
            let dragged = ui
                .add(
                    DragValue::new(&mut distance)
                        .speed(1.0)
                        .range(1.0..=f32::MAX)
                        .prefix("from ")
                        .suffix(" m"),
                )
                .on_hover_text("Distance the picture takes over at");
            if dragged.changed() {
                catalog
                    .wish
                    .set(Some(Wish::LodDistance(lod.asset.clone(), distance)));
            }
        }
        let label = match (*baking, stand_in) {
            (true, _) => "Baking…",
            (false, Some(_)) => "Bake Again",
            (false, None) => "Bake",
        };
        let button = ui
            .add_enabled(!*baking, egui::Button::new(label))
            .on_hover_text("Takes pictures of the prefab it is drawn with from afar");
        if button.clicked() {
            catalog.wish.set(Some(Wish::BakeLod(prefab.clone())));
        }
    });
    let mut wanted = *setup;
    super::lod::impostor_setup_ui(ui, &mut wanted);
    if wanted != *setup {
        catalog
            .wish
            .set(Some(Wish::LodSetup(prefab.clone(), wanted)));
    }
}

fn light_ui(ui: &mut egui::Ui, light: &mut LightDef) {
    let current = match light.kind {
        LightKind::Directional { .. } => "directional",
        LightKind::Point { .. } => "point",
        LightKind::Spot { .. } => "spot",
    };
    row(ui, "kind", |ui| {
        choice(ui, current, &mut light.kind, || {
            vec![
                (
                    "directional",
                    LightKind::Directional {
                        illuminance: 10_000.0,
                    },
                ),
                (
                    "point",
                    LightKind::Point {
                        intensity: 1_000_000.0,
                        range: 20.0,
                    },
                ),
                (
                    "spot",
                    LightKind::Spot {
                        intensity: 1_000_000.0,
                        range: 20.0,
                        inner_angle: 0.5,
                        outer_angle: 0.7,
                    },
                ),
            ]
        });
    });
    match &mut light.kind {
        LightKind::Directional { illuminance } => {
            row(ui, "illuminance", |ui| drag(ui, illuminance, 50.0, 0.0));
        }
        LightKind::Point { intensity, range } => {
            row(ui, "intensity", |ui| drag(ui, intensity, 1000.0, 0.0));
            row(ui, "range", |ui| drag(ui, range, 0.1, 0.0));
        }
        LightKind::Spot {
            intensity,
            range,
            inner_angle,
            outer_angle,
        } => {
            row(ui, "intensity", |ui| drag(ui, intensity, 1000.0, 0.0));
            row(ui, "range", |ui| drag(ui, range, 0.1, 0.0));
            row(ui, "inner angle", |ui| degrees(ui, inner_angle));
            row(ui, "outer angle", |ui| degrees(ui, outer_angle));
        }
    }
    row(ui, "color", |ui| color_opaque(ui, &mut light.color));
    row(ui, "shadows", |ui| {
        theme::switch(ui, &mut light.shadows);
    });
}

fn camera_ui(ui: &mut egui::Ui, camera: &mut CameraDef) {
    let current = match camera {
        CameraDef::Perspective { .. } => "perspective",
        CameraDef::Orthographic { .. } => "orthographic",
    };
    row(ui, "projection", |ui| {
        choice(ui, current, camera, || {
            vec![
                (
                    "perspective",
                    CameraDef::Perspective {
                        fov_y: std::f32::consts::FRAC_PI_4,
                    },
                ),
                ("orthographic", CameraDef::Orthographic { height: 10.0 }),
            ]
        });
    });
    match camera {
        CameraDef::Perspective { fov_y } => row(ui, "fov", |ui| degrees(ui, fov_y)),
        CameraDef::Orthographic { height } => row(ui, "height", |ui| drag(ui, height, 0.1, 0.0)),
    }
}

/// Buttons under a collider that reach beyond its own values.
fn collider_actions(
    ui: &mut egui::Ui,
    index: usize,
    collider: &mut ColliderDef,
    catalog: &Catalog,
) {
    ui.add_space(2.0);
    ui.horizontal_wrapped(|ui| {
        let mut grabbed = catalog.grabbed == Some(index);
        let toggle = ui
            .toggle_value(&mut grabbed, "Move with gizmo")
            .on_hover_text("The gizmo moves this collider instead of the node. Esc lets go.");
        if toggle.changed() {
            catalog.wish.set(Some(Wish::Grab(grabbed.then_some(index))));
        }
        let Some((model, _)) = &catalog.model else {
            return;
        };
        let button = ui
            .button("Edit in Collider tab")
            .on_hover_text("Generates the shapes from the model, with all the details.");
        if button.clicked() {
            let asset = match &collider.shape {
                ColliderShape::Baked { asset } if !asset.as_str().is_empty() => asset.clone(),
                _ => ColliderAssetDef::path_for(model),
            };
            collider.shape = ColliderShape::Baked {
                asset: asset.clone(),
            };
            catalog.wish.set(Some(Wish::Edit(asset)));
        }
    });
}

fn collider_ui(ui: &mut egui::Ui, collider: &mut ColliderDef, catalog: &Catalog) {
    let baked = catalog
        .model
        .as_ref()
        .map(|(model, _)| ColliderAssetDef::path_for(model))
        .or_else(|| catalog.colliders.first().map(|file| AssetRef::new(*file)));
    let current = match collider.shape {
        ColliderShape::Baked { .. } => "baked",
        ColliderShape::Box { .. } => "box",
        ColliderShape::Sphere { .. } => "sphere",
        ColliderShape::Capsule { .. } => "capsule",
        ColliderShape::Cylinder { .. } => "cylinder",
        ColliderShape::ConvexHull { .. } => "convex hull",
        ColliderShape::Trimesh { .. } => "trimesh",
        ColliderShape::Rect { .. } => "rect (2d)",
        ColliderShape::Circle { .. } => "circle (2d)",
        ColliderShape::Capsule2d { .. } => "capsule (2d)",
        ColliderShape::Polygon { .. } => "polygon (2d)",
    };
    row(ui, "shape", |ui| {
        choice(ui, current, &mut collider.shape, || {
            let mut shapes = shapes_3d_and_2d();
            if let Some(asset) = baked {
                shapes.insert(6, ("baked", ColliderShape::Baked { asset }));
            }
            shapes
        });
    });
    match &mut collider.shape {
        ColliderShape::Baked { asset } => {
            row(ui, "file", |ui| {
                pick_required(ui, "collider file", asset, &catalog.colliders);
            });
        }
        ColliderShape::Box { size } => row(ui, "size", |ui| vec3(ui, size, 0.05)),
        ColliderShape::Sphere { radius } | ColliderShape::Circle { radius } => {
            row(ui, "radius", |ui| drag(ui, radius, 0.02, 0.0));
        }
        ColliderShape::Capsule { radius, height }
        | ColliderShape::Cylinder { radius, height }
        | ColliderShape::Capsule2d { radius, height } => {
            row(ui, "radius", |ui| drag(ui, radius, 0.02, 0.0));
            row(ui, "height", |ui| drag(ui, height, 0.02, 0.0));
        }
        ColliderShape::ConvexHull { mesh } | ColliderShape::Trimesh { mesh } => {
            row(ui, "mesh", |ui| {
                pick(ui, "collider mesh", mesh, &catalog.models)
            });
            row(ui, "", |ui| {
                ui.weak("Empty uses the visible mesh");
            });
        }
        ColliderShape::Rect { size } => row(ui, "size", |ui| vec2(ui, size, 0.05)),
        ColliderShape::Polygon { points } => {
            let mut remove = None;
            let removable = points.len() > 3;
            for (index, point) in points.iter_mut().enumerate() {
                row(ui, &format!("point {index}"), |ui| {
                    ui.horizontal(|ui| {
                        vec2(ui, point, 0.05);
                        if ui
                            .add_enabled(
                                removable,
                                egui::Button::new(
                                    egui::RichText::new(theme::icon::X)
                                        .font(theme::icon_font(12.0)),
                                )
                                .small(),
                            )
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                points.remove(index);
            }
            row(ui, "", |ui| {
                if ui.small_button("Add point").clicked() {
                    points.push(points.last().copied().unwrap_or_default());
                }
            });
        }
    }
    row(ui, "offset", |ui| {
        vec3(ui, &mut collider.offset.translation, 0.05)
    });
    row(ui, "offset rotation", |ui| {
        euler(ui, &mut collider.offset.rotation)
    });
    row(ui, "sensor", |ui| {
        theme::switch(ui, &mut collider.sensor);
    });
    row(ui, "friction", |ui| {
        drag(ui, &mut collider.friction, 0.01, 0.0)
    });
    row(ui, "restitution", |ui| {
        drag(ui, &mut collider.restitution, 0.01, 0.0)
    });
    row(ui, "density", |ui| {
        drag(ui, &mut collider.density, 0.05, 0.0)
    });
    row(ui, "layers", |ui| {
        bits(ui, &mut collider.layers.memberships)
    });
    row(ui, "collides with", |ui| {
        bits(ui, &mut collider.layers.filters)
    });
}

fn shapes_3d_and_2d() -> Vec<(&'static str, ColliderShape)> {
    vec![
        ("box", ColliderShape::Box { size: Vec3::ONE }),
        ("sphere", ColliderShape::Sphere { radius: 0.5 }),
        (
            "capsule",
            ColliderShape::Capsule {
                radius: 0.5,
                height: 2.0,
            },
        ),
        (
            "cylinder",
            ColliderShape::Cylinder {
                radius: 0.5,
                height: 1.0,
            },
        ),
        ("convex hull", ColliderShape::ConvexHull { mesh: None }),
        ("trimesh", ColliderShape::Trimesh { mesh: None }),
        ("rect (2d)", ColliderShape::Rect { size: Vec2::ONE }),
        ("circle (2d)", ColliderShape::Circle { radius: 0.5 }),
        (
            "capsule (2d)",
            ColliderShape::Capsule2d {
                radius: 0.5,
                height: 2.0,
            },
        ),
        (
            "polygon (2d)",
            ColliderShape::Polygon {
                points: vec![
                    Vec2::new(-0.5, -0.5),
                    Vec2::new(0.5, -0.5),
                    Vec2::new(0.0, 0.5),
                ],
            },
        ),
    ]
}

fn body_ui(ui: &mut egui::Ui, body: &mut RigidBodyDef) {
    row(ui, "kind", |ui| {
        ui.horizontal(|ui| {
            for (label, kind) in [
                ("static", BodyKind::Static),
                ("dynamic", BodyKind::Dynamic),
                ("kinematic", BodyKind::Kinematic),
            ] {
                ui.selectable_value(&mut body.kind, kind, label);
            }
        });
    });
    row(ui, "mass", |ui| {
        ui.horizontal(|ui| {
            let mut explicit = matches!(body.mass, MassDef::Explicit(_));
            if theme::labeled_switch(ui, &mut explicit, "Explicit").changed() {
                body.mass = if explicit {
                    MassDef::Explicit(1.0)
                } else {
                    MassDef::Auto
                };
            }
            match &mut body.mass {
                MassDef::Explicit(mass) => drag(ui, mass, 0.5, 0.001),
                MassDef::Auto => {
                    ui.weak("From collider density");
                }
            }
        });
    });
    row(ui, "linear damping", |ui| {
        drag(ui, &mut body.linear_damping, 0.01, 0.0)
    });
    row(ui, "angular damping", |ui| {
        drag(ui, &mut body.angular_damping, 0.01, 0.0)
    });
    row(ui, "gravity scale", |ui| {
        fill(ui, DragValue::new(&mut body.gravity_scale).speed(0.01));
    });
    row(ui, "lock position", |ui| {
        axes(ui, &mut body.locked_axes.translation)
    });
    row(ui, "lock rotation", |ui| {
        axes(ui, &mut body.locked_axes.rotation)
    });
    row(ui, "ccd", |ui| {
        theme::switch(ui, &mut body.ccd);
    });
    row(ui, "start velocity", |ui| {
        vec3(ui, &mut body.initial_linear_velocity, 0.05)
    });
    row(ui, "start spin", |ui| {
        vec3(ui, &mut body.initial_angular_velocity, 0.05)
    });
}

/// Panels narrower than this put the label above its value.
const STACK_BELOW: f32 = 190.0;
const AXIS_COLORS: [egui::Color32; 3] = [
    egui::Color32::from_rgb(0xe0, 0x5f, 0x5f),
    egui::Color32::from_rgb(0x6c, 0xbf, 0x5c),
    egui::Color32::from_rgb(0x4f, 0x8c, 0xff),
];

/// Rows of labelled values that share the width of the panel.
pub(super) fn grid(ui: &mut egui::Ui, id: &str, content: impl FnOnce(&mut egui::Ui)) {
    // widgets inside derive their ids from the grid name
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        content(ui);
    });
}

/// One line of a [`grid`]: the label in a fixed column, the value fills the rest.
pub(super) fn row(ui: &mut egui::Ui, label: &str, content: impl FnOnce(&mut egui::Ui)) {
    row_hint(ui, label, "", content);
}

/// A [`row`] whose label explains itself when hovered.
pub(super) fn row_hint(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    content: impl FnOnce(&mut egui::Ui),
) {
    let labelled = |ui: &mut egui::Ui, text: egui::RichText| {
        let label = ui.add(egui::Label::new(text).truncate());
        if !hint.is_empty() {
            label.on_hover_text(hint);
        }
    };
    let width = ui.available_width();
    let height = ui.spacing().interact_size.y;
    let gap = ui.spacing().item_spacing.x;
    let text = egui::RichText::new(theme::title(label)).color(theme::TEXT_WEAK);
    let value = |ui: &mut egui::Ui, width: f32| {
        // the value gets its own child and takes exactly its width in the
        // row: a widget a few pixels too wide would otherwise widen the whole
        // panel, and with it every row after it, until the switches and
        // buttons at the right edge of the panel are pushed out of it
        let origin = ui.available_rect_before_wrap().min;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(label)
                .max_rect(egui::Rect::from_min_size(origin, egui::vec2(width, height)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.set_min_width(width);
        let spacing = child.spacing_mut();
        spacing.combo_width = width;
        spacing.text_edit_width = width;
        spacing.slider_width = (width - spacing.interact_size.x - spacing.item_spacing.x).max(24.0);
        content(&mut child);
        let used = child.min_rect().height().max(height);
        ui.allocate_rect(
            egui::Rect::from_min_size(origin, egui::vec2(width, used)),
            egui::Sense::hover(),
        );
    };
    if width < STACK_BELOW {
        labelled(ui, text.small());
        value(ui, width);
        ui.add_space(2.0);
        return;
    }
    let label_width = (width * 0.36).clamp(64.0, 132.0);
    ui.horizontal(|ui| {
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(label_width, height), layout, |ui| {
            ui.set_min_width(label_width);
            labelled(ui, text);
        });
        value(ui, (width - label_width - gap).max(0.0));
    });
}

/// A widget as wide as the space that is left in its row.
pub(super) fn fill(ui: &mut egui::Ui, widget: impl egui::Widget) -> egui::Response {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.add_sized(size, widget)
}

/// Value that is shown but cannot be edited: sunken, without the look of a field.
pub(super) fn readout(ui: &mut egui::Ui, text: impl Into<String>) {
    let text = text.into();
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), theme::BG);
    ui.painter()
        .with_clip_rect(rect.shrink2(egui::vec2(6.0, 0.0)))
        .text(
            egui::pos2(rect.left() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &text,
            egui::FontId::monospace(12.0),
            theme::TEXT_WEAK,
        );
    response.on_hover_text(text);
}

/// Fields next to each other that split the width evenly, each marked with
/// the colour of its axis.
fn fields<const N: usize>(
    ui: &mut egui::Ui,
    mut field: impl FnMut(&mut egui::Ui, usize, egui::Vec2) -> egui::Response,
) {
    const GAP: f32 = 4.0;
    let width = ((ui.available_width() - GAP * (N as f32 - 1.0)) / N as f32).max(16.0);
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let origin = ui.available_rect_before_wrap().min;
    let row = egui::Rect::from_min_size(
        origin,
        egui::vec2(width * N as f32 + GAP * (N as f32 - 1.0), size.y),
    );
    ui.allocate_rect(row, egui::Sense::hover());
    for index in 0..N {
        // each field keeps to its share: a long number does not push the next
        // one, and with it the row, past the edge of the panel
        let cell =
            egui::Rect::from_min_size(origin + egui::vec2(index as f32 * (width + GAP), 0.0), size);
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(index).max_rect(cell));
        child.set_clip_rect(cell.intersect(ui.clip_rect()));
        let rect = field(&mut child, index, size).rect;
        let strip = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top() + 4.0),
            egui::pos2(rect.left() + 2.0, rect.bottom() - 4.0),
        );
        ui.painter().rect_filled(strip, 1.0, AXIS_COLORS[index % 3]);
    }
}

/// Two fields that share the value column.
pub(super) fn pair(
    ui: &mut egui::Ui,
    left: impl egui::Widget,
    right: impl egui::Widget,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let width = ((ui.available_width() - 4.0) / 2.0).max(16.0);
        let size = egui::vec2(width, ui.spacing().interact_size.y);
        ui.add_sized(size, left) | ui.add_sized(size, right)
    })
    .inner
}

pub(super) fn drag(ui: &mut egui::Ui, value: &mut f32, speed: f64, min: f32) {
    fill(ui, DragValue::new(value).speed(speed).range(min..=f32::MAX));
}

fn uvec2(ui: &mut egui::Ui, value: &mut UVec2) {
    let mut parts = [&mut value.x, &mut value.y];
    fields::<2>(ui, |ui, index, size| {
        ui.add_sized(size, DragValue::new(&mut *parts[index]).range(1..=4096))
    });
}

pub(super) fn vec2(ui: &mut egui::Ui, value: &mut Vec2, speed: f64) {
    let mut parts = [&mut value.x, &mut value.y];
    fields::<2>(ui, |ui, index, size| {
        ui.add_sized(size, DragValue::new(&mut *parts[index]).speed(speed))
    });
}

pub(super) fn vec3(ui: &mut egui::Ui, value: &mut Vec3, speed: f64) {
    let mut parts = [&mut value.x, &mut value.y, &mut value.z];
    fields::<3>(ui, |ui, index, size| {
        ui.add_sized(size, DragValue::new(&mut *parts[index]).speed(speed))
    });
}

fn degrees(ui: &mut egui::Ui, radians: &mut f32) {
    let mut value = radians.to_degrees();
    let field = DragValue::new(&mut value)
        .speed(0.5)
        .range(0.0..=179.0)
        .suffix("°");
    if fill(ui, field).changed() {
        *radians = value.to_radians();
    }
}

/// Edits a rotation as euler angles, only writing back on change to avoid drift.
pub(super) fn euler(ui: &mut egui::Ui, rotation: &mut Quat) {
    let (y, x, z) = rotation.to_euler(EulerRot::YXZ);
    let mut angles = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
    let mut changed = false;
    fields::<3>(ui, |ui, index, size| {
        let field = DragValue::new(&mut angles[index]).speed(0.5).suffix("°");
        let response = ui.add_sized(size, field);
        changed |= response.changed();
        response
    });
    if changed {
        *rotation = Quat::from_euler(
            EulerRot::YXZ,
            angles[1].to_radians(),
            angles[0].to_radians(),
            angles[2].to_radians(),
        );
    }
}

pub(super) fn color(ui: &mut egui::Ui, color: &mut Rgba) {
    ui.add(super::color::ColorField::new(color));
}

/// For colors whose alpha means nothing, like light or sky colors.
pub(super) fn color_opaque(ui: &mut egui::Ui, color: &mut Rgba) {
    ui.add(super::color::ColorField::new(color).alpha(false));
}

/// Opaque color whose channels may go above one.
pub(super) fn color_hdr(ui: &mut egui::Ui, color: &mut Rgba) {
    ui.add(super::color::ColorField::new(color).alpha(false).hdr(true));
}

fn axes(ui: &mut egui::Ui, axes: &mut [bool; 3]) {
    ui.horizontal(|ui| {
        for (axis, label) in axes.iter_mut().zip(["x", "y", "z"]) {
            theme::labeled_switch(ui, axis, label);
        }
    });
}

fn bits(ui: &mut egui::Ui, value: &mut u32) {
    fill(ui, DragValue::new(value).binary(8, false));
}

/// Dropdown over project files, with an entry for no file.
pub(super) fn pick(
    ui: &mut egui::Ui,
    salt: &str,
    reference: &mut Option<AssetRef>,
    options: &[&str],
) {
    let current = reference
        .as_ref()
        .map_or("none", AssetRef::as_str)
        .to_owned();
    egui::ComboBox::from_id_salt(salt)
        .selected_text(&current)
        .show_ui(ui, |ui| {
            if ui.selectable_label(reference.is_none(), "None").clicked() {
                *reference = None;
            }
            for option in options {
                if ui.selectable_label(current == *option, *option).clicked() {
                    *reference = Some(AssetRef::new(*option));
                }
            }
        });
}

/// Dropdown over project files for a reference that cannot be empty.
pub(super) fn pick_required(
    ui: &mut egui::Ui,
    salt: &str,
    reference: &mut AssetRef,
    options: &[&str],
) {
    let current = reference.as_str().to_owned();
    let text = if current.is_empty() {
        "choose a file"
    } else {
        &current
    };
    egui::ComboBox::from_id_salt(salt)
        .selected_text(text)
        .show_ui(ui, |ui| {
            for option in options {
                if ui.selectable_label(current == *option, *option).clicked() {
                    *reference = AssetRef::new(*option);
                }
            }
            if options.is_empty() {
                ui.weak("No matching files in the project");
            }
        });
}

/// Dropdown replacing `value` with the default of another variant.
pub(super) fn choice<T>(
    ui: &mut egui::Ui,
    current: &str,
    value: &mut T,
    options: impl FnOnce() -> Vec<(&'static str, T)>,
) {
    egui::ComboBox::from_id_salt("choice")
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (label, option) in options() {
                if ui.selectable_label(label == current, label).clicked() && label != current {
                    *value = option;
                }
            }
        });
}
