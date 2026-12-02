//! Properties of the selected entity, or of the map when nothing is selected.

use std::collections::BTreeMap;

use bevy::math::{EulerRot, Quat, UVec2, Vec2, Vec3};
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AssetRef, BodyKind, CameraDef, ColliderDef, ColliderShape, ComponentDef, EMPTY_TILE, EntityDef,
    LightDef, LightKind, MassDef, MeshDef, MeshShape, ModelDef, OverridePatch, PrefabInstanceDef,
    PrefabOverride, PropertyValue, Rgba, RigidBodyDef, SpriteDef, TilemapLayerDef, TransformDef,
};

use super::material;
use crate::{
    project::{MapDoc, Project},
    state::Editor,
    theme,
};

const MODEL_EXTENSIONS: [&str; 2] = ["glb", "gltf"];
const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "ktx2", "hdr", "exr"];
const SHADER_EXTENSIONS: [&str; 2] = ["wesl", "wgsl"];
/// Edge length a tile is drawn with in the palette.
const PALETTE_TILE: f32 = 32.0;
const NEW_PROPERTY_WIDTH: f32 = 120.0;
const PROPERTY_TYPE_WIDTH: f32 = 60.0;

fn has_extension(file: &str, extensions: &[&str]) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, extension)| extensions.contains(&extension.to_lowercase().as_str()))
}

pub(super) fn is_model(file: &str) -> bool {
    has_extension(file, &MODEL_EXTENSIONS)
}

/// Project files the pickers offer, by kind.
pub(super) struct Catalog<'a> {
    pub materials: Vec<&'a str>,
    pub models: Vec<&'a str>,
    pub images: Vec<&'a str>,
    pub shaders: Vec<&'a str>,
    pub prefabs: &'a [MapDoc],
}

impl<'a> Catalog<'a> {
    pub fn new(project: &'a Project) -> Self {
        let files = |extensions: &'static [&'static str]| {
            project
                .assets
                .iter()
                .map(String::as_str)
                .filter(|file| has_extension(file, extensions))
                .collect()
        };
        Self {
            materials: project.materials.iter().map(|m| m.path.as_str()).collect(),
            models: files(&MODEL_EXTENSIONS),
            images: files(&IMAGE_EXTENSIONS),
            shaders: files(&SHADER_EXTENSIONS),
            prefabs: &project.prefabs,
        }
    }
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    if let Some(index) = editor.selected_material {
        material::ui(ui, editor, index);
        return;
    }
    let Some(before) = editor.selection.and_then(|id| editor.entity(id)).cloned() else {
        map_settings(ui, editor);
        return;
    };
    let mut after = before.clone();
    entity(ui, &mut after, &Catalog::new(&editor.project));
    if after != before {
        editor.set_entity(after, true);
    }
    tile_palette(ui, editor);
}

/// Brush and tile picker of the selected tile layer.
fn tile_palette(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(tile_size) = editor.selected_layer().map(|layer| layer.tile_size) else {
        return;
    };
    ui.separator();
    theme::section(ui, "Tiles");
    ui.horizontal(|ui| {
        if ui
            .selectable_label(editor.tile_brush.is_none(), "Select")
            .clicked()
        {
            editor.tile_brush = None;
        }
        if ui
            .selectable_label(editor.tile_brush == Some(EMPTY_TILE), "erase")
            .clicked()
        {
            editor.tile_brush = Some(EMPTY_TILE);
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
                    let button =
                        egui::Button::image(image).selected(editor.tile_brush == Some(tile));
                    if ui.add(button).clicked() {
                        editor.tile_brush = Some(tile);
                    }
                }
                ui.end_row();
            }
        });
    ui.weak("Hold the left button in the viewport to paint");
}

fn map_settings(ui: &mut egui::Ui, editor: &mut Editor) {
    let before = editor.map().def.settings;
    let mut after = before;
    ui.heading("Map");
    if editor.active_prefab.is_none() {
        map_document(ui, editor);
    }
    grid(ui, "map", |ui| {
        row(ui, "clear color", |ui| color(ui, &mut after.clear_color));
        row(ui, "ambient color", |ui| {
            color(ui, &mut after.ambient_color)
        });
        row(ui, "ambient brightness", |ui| {
            drag(ui, &mut after.ambient_brightness, 1.0, 0.0);
        });
        row(ui, "gravity", |ui| vec3(ui, &mut after.gravity, 0.05));
    });
    if after != before {
        editor.set_settings(after);
    }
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
    if ui.checkbox(&mut is_default, "Default map").changed() && is_default {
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
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut entity.name);
    });
    ui.weak(format!("Id {}", entity.id.0));

    ui.separator();
    transform_ui(ui, &mut entity.transform);

    ui.separator();
    theme::section(ui, "Tags");
    let mut remove = None;
    for (index, tag) in entity.tags.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.text_edit_singleline(tag);
            if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        entity.tags.remove(index);
    }
    if ui.small_button("Add tag").clicked() {
        entity.tags.push(String::new());
    }

    ui.separator();
    theme::section(ui, "Properties");
    properties_ui(ui, &mut entity.properties);

    ui.separator();
    let mut remove = None;
    // index and direction of a component to move
    let mut shift: Option<(usize, bool)> = None;
    let count = entity.components.len();
    for (index, component) in entity.components.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            let header = ui
                .horizontal(|ui| {
                    ui.label(theme::strong(theme::title(component_name(component))));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::icon_button(ui, theme::icon::TRASH, "Remove component").clicked()
                        {
                            remove = Some(index);
                        }
                    });
                })
                .response;
            header.interact(egui::Sense::click()).context_menu(|ui| {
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
            component_ui(ui, component, catalog);
            ui.separator();
        });
    }
    if let Some((index, up)) = shift {
        let other = if up { index - 1 } else { index + 1 };
        entity.components.swap(index, other);
    }
    if let Some(index) = remove {
        entity.components.remove(index);
    }

    ui.menu_button(
        theme::with_icon(theme::icon::PLUS, "Add Component", theme::TEXT),
        |ui| {
            let options: [(&str, fn() -> ComponentDef); 6] = [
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
                if ui
                    .add_enabled(!taken, egui::Button::new(theme::title(label)))
                    .clicked()
                {
                    entity.components.push(new);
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
    grid(ui, "component", |ui| match component {
        ComponentDef::Mesh(mesh) => mesh_ui(ui, mesh, catalog),
        ComponentDef::Model(model) => model_ui(ui, model, catalog),
        ComponentDef::Light(light) => light_ui(ui, light),
        ComponentDef::Camera(camera) => camera_ui(ui, camera),
        ComponentDef::Collider(collider) => collider_ui(ui, collider, catalog),
        ComponentDef::RigidBody(body) => body_ui(ui, body),
        ComponentDef::PrefabInstance(instance) => {
            row(ui, "prefab", |ui| {
                ui.label(instance.prefab.as_str());
            });
        }
        ComponentDef::Sprite(sprite) => sprite_ui(ui, sprite, catalog),
        ComponentDef::TilemapLayer(layer) => tilemap_ui(ui, layer, catalog),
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
    }
}

pub(super) fn new_tilemap(tileset: &str) -> TilemapLayerDef {
    TilemapLayerDef {
        tileset: AssetRef::new(tileset),
        tile_size: UVec2::splat(16),
        world_tile_size: Vec2::ONE,
        chunk_size: 32,
        chunks: Vec::new(),
    }
}

fn sprite_ui(ui: &mut egui::Ui, sprite: &mut SpriteDef, catalog: &Catalog) {
    row(ui, "image", |ui| {
        pick_required(ui, "sprite image", &mut sprite.image, &catalog.images);
    });
    row(ui, "color", |ui| color(ui, &mut sprite.color));
    row(ui, "size", |ui| {
        let mut custom = sprite.size.is_some();
        if ui.checkbox(&mut custom, "").changed() {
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
        ui.checkbox(&mut sprite.flip_x, "X");
        ui.checkbox(&mut sprite.flip_y, "Y");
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
        ui.add_enabled(
            layer.chunks.is_empty(),
            DragValue::new(&mut layer.chunk_size).range(1..=256),
        );
    });
    row(ui, "tiles", |ui| {
        let placed = layer
            .chunks
            .iter()
            .flat_map(|chunk| &chunk.tiles)
            .filter(|tile| **tile != EMPTY_TILE)
            .count();
        ui.label(placed.to_string());
        if ui.small_button("Clear").clicked() {
            layer.chunks.clear();
        }
    });
}

fn same_kind(a: &ComponentDef, b: &ComponentDef) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Overrides an instance puts on the entities of its prefab.
fn instance_ui(ui: &mut egui::Ui, instance: &mut PrefabInstanceDef, catalog: &Catalog) {
    ui.label(instance.prefab.as_str());
    let Some(prefab) = catalog
        .prefabs
        .iter()
        .find(|prefab| prefab.path == instance.prefab)
    else {
        ui.weak("Prefab is not part of the project");
        return;
    };
    theme::section(ui, "Overrides");
    for target in &prefab.def.entities {
        ui.push_id(target.id.0, |ui| {
            let count = instance
                .overrides
                .iter()
                .filter(|o| o.target == target.id)
                .count();
            let title = if count == 0 {
                target.name.clone()
            } else {
                format!("{} ({count})", target.name)
            };
            egui::CollapsingHeader::new(title)
                .id_salt("target")
                .show(ui, |ui| override_ui(ui, instance, target, catalog));
        });
    }
}

fn override_ui(
    ui: &mut egui::Ui,
    instance: &mut PrefabInstanceDef,
    target: &EntityDef,
    catalog: &Catalog,
) {
    let mut transform = None;
    let mut components = Vec::new();
    let mut properties = BTreeMap::new();
    for patch in instance
        .overrides
        .iter()
        .filter(|o| o.target == target.id)
        .map(|o| &o.patch)
    {
        match patch {
            OverridePatch::Transform(value) => transform = Some(*value),
            OverridePatch::Component(value) => components.push(value.clone()),
            OverridePatch::Property(name, value) => {
                properties.insert(name.clone(), value.clone());
            }
        }
    }
    let before = (transform, components.clone(), properties.clone());

    let mut on = transform.is_some();
    if ui.checkbox(&mut on, "Transform").changed() {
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
            if ui.checkbox(&mut on, component_name(base)).changed() {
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
    properties_ui(ui, &mut properties);

    if (&transform, &components, &properties) != (&before.0, &before.1, &before.2) {
        instance.overrides.retain(|o| o.target != target.id);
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
                target: target.id,
                patch,
            }));
    }
}

const PROPERTY_TYPES: [(&str, fn() -> PropertyValue); 7] = [
    ("bool", || PropertyValue::Bool(false)),
    ("int", || PropertyValue::Int(0)),
    ("float", || PropertyValue::Float(0.0)),
    ("text", || PropertyValue::String(String::new())),
    ("vec3", || PropertyValue::Vec3(Vec3::ZERO)),
    ("color", || PropertyValue::Color(Rgba::WHITE)),
    ("asset", || PropertyValue::Asset(AssetRef(String::new()))),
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
    }
}

/// Free form values a game reads from the spawned entity.
fn properties_ui(ui: &mut egui::Ui, properties: &mut BTreeMap<String, PropertyValue>) {
    let mut remove = None;
    for (index, (name, value)) in properties.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                ui.label(name);
                property_value(ui, value);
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
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut name)
                .desired_width(NEW_PROPERTY_WIDTH)
                .hint_text("property name"),
        );
        let key = name.trim();
        let free = !key.is_empty() && !properties.contains_key(key);
        if ui.add_enabled(free, egui::Button::new("Add")).clicked() {
            properties.insert(key.to_owned(), PropertyValue::Bool(false));
            name.clear();
        }
    });
    ui.data_mut(|data| data.insert_temp(id, name));
}

fn property_value(ui: &mut egui::Ui, value: &mut PropertyValue) {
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
            ui.checkbox(value, "");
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
    }
}

fn component_name(component: &ComponentDef) -> &'static str {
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
    }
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
                ui.add(DragValue::new(mesh));
            });
            row(ui, "primitive", |ui| {
                ui.add(DragValue::new(primitive));
            });
        }
    }
    row(ui, "material", |ui| {
        pick(ui, "material", &mut mesh.material, &catalog.materials);
    });
    row(ui, "cast shadows", |ui| {
        ui.checkbox(&mut mesh.cast_shadows, "");
    });
}

fn model_ui(ui: &mut egui::Ui, model: &mut ModelDef, catalog: &Catalog) {
    row(ui, "file", |ui| {
        pick_required(ui, "file", &mut model.source, &catalog.models);
    });
    row(ui, "scene", |ui| {
        ui.add(DragValue::new(&mut model.scene));
    });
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
    row(ui, "color", |ui| color(ui, &mut light.color));
    row(ui, "shadows", |ui| {
        ui.checkbox(&mut light.shadows, "");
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

fn collider_ui(ui: &mut egui::Ui, collider: &mut ColliderDef, catalog: &Catalog) {
    let current = match collider.shape {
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
        });
    });
    match &mut collider.shape {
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
        ui.checkbox(&mut collider.sensor, "");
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
            if ui.checkbox(&mut explicit, "Explicit").changed() {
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
        ui.add(DragValue::new(&mut body.gravity_scale).speed(0.01));
    });
    row(ui, "lock position", |ui| {
        axes(ui, &mut body.locked_axes.translation)
    });
    row(ui, "lock rotation", |ui| {
        axes(ui, &mut body.locked_axes.rotation)
    });
    row(ui, "ccd", |ui| {
        ui.checkbox(&mut body.ccd, "");
    });
    row(ui, "start velocity", |ui| {
        vec3(ui, &mut body.initial_linear_velocity, 0.05)
    });
    row(ui, "start spin", |ui| {
        vec3(ui, &mut body.initial_angular_velocity, 0.05)
    });
}

pub(super) fn grid(ui: &mut egui::Ui, id: &str, content: impl FnOnce(&mut egui::Ui)) {
    // widgets inside derive their ids from the grid name
    ui.push_id(id, |ui| {
        egui::Grid::new(id).num_columns(2).show(ui, content);
    });
}

pub(super) fn row(ui: &mut egui::Ui, label: &str, content: impl FnOnce(&mut egui::Ui)) {
    ui.label(egui::RichText::new(theme::title(label)).color(theme::TEXT_WEAK));
    // rows of one grid share a parent, the label keeps their widgets apart
    ui.push_id(label, content);
    ui.end_row();
}

pub(super) fn drag(ui: &mut egui::Ui, value: &mut f32, speed: f64, min: f32) {
    ui.add(DragValue::new(value).speed(speed).range(min..=f32::MAX));
}

fn uvec2(ui: &mut egui::Ui, value: &mut UVec2) {
    ui.horizontal(|ui| {
        ui.add(DragValue::new(&mut value.x).range(1..=4096));
        ui.add(DragValue::new(&mut value.y).range(1..=4096));
    });
}

fn vec2(ui: &mut egui::Ui, value: &mut Vec2, speed: f64) {
    ui.horizontal(|ui| {
        ui.add(DragValue::new(&mut value.x).speed(speed));
        ui.add(DragValue::new(&mut value.y).speed(speed));
    });
}

fn vec3(ui: &mut egui::Ui, value: &mut Vec3, speed: f64) {
    ui.horizontal(|ui| {
        ui.add(DragValue::new(&mut value.x).speed(speed));
        ui.add(DragValue::new(&mut value.y).speed(speed));
        ui.add(DragValue::new(&mut value.z).speed(speed));
    });
}

fn degrees(ui: &mut egui::Ui, radians: &mut f32) {
    let mut value = radians.to_degrees();
    if ui
        .add(
            DragValue::new(&mut value)
                .speed(0.5)
                .range(0.0..=179.0)
                .suffix("°"),
        )
        .changed()
    {
        *radians = value.to_radians();
    }
}

/// Edits a rotation as euler angles, only writing back on change to avoid drift.
fn euler(ui: &mut egui::Ui, rotation: &mut Quat) {
    let (y, x, z) = rotation.to_euler(EulerRot::YXZ);
    let mut angles = Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees());
    let mut changed = false;
    ui.horizontal(|ui| {
        for angle in [&mut angles.x, &mut angles.y, &mut angles.z] {
            changed |= ui
                .add(DragValue::new(angle).speed(0.5).suffix("°"))
                .changed();
        }
    });
    if changed {
        *rotation = Quat::from_euler(
            EulerRot::YXZ,
            angles.y.to_radians(),
            angles.x.to_radians(),
            angles.z.to_radians(),
        );
    }
}

pub(super) fn color(ui: &mut egui::Ui, color: &mut Rgba) {
    ui.color_edit_button_rgba_unmultiplied(&mut color.0);
}

fn axes(ui: &mut egui::Ui, axes: &mut [bool; 3]) {
    ui.horizontal(|ui| {
        for (axis, label) in axes.iter_mut().zip(["x", "y", "z"]) {
            ui.checkbox(axis, label);
        }
    });
}

fn bits(ui: &mut egui::Ui, value: &mut u32) {
    ui.add(DragValue::new(value).binary(8, false));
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
