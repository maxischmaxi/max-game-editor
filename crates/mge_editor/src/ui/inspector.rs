//! Properties of the selected entity, or of the map when nothing is selected.

use std::cell::Cell;
use std::collections::BTreeMap;

use bevy::math::{EulerRot, Quat, UVec2, Vec2, Vec3};
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AssetRef, BodyKind, CameraDef, ColliderAssetDef, ColliderDef, ColliderShape, ComponentDef,
    DepthOfFieldDef, DofMode, EMPTY_TILE, EntityDef, EntityId, LightDef, LightKind, LodAssetDef, LodDef,
    InteractCursor, InteractShape, InteractableDef, MarkerDef, MarkerShape, MassDef, MeshDef, MeshShape, ModelDef, OverridePatch, PrefabInstanceDef, PrefabOverride, TriggerDef,
    PropertyValue, Rgba, RigidBodyDef, SchemaDef, SpriteDef, TilemapLayerDef, TransformDef,
};

use super::{fields, material};
use crate::{
    project::{MapDoc, Project},
    state::Editor,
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
    /// Every file below `assets`.
    pub files: &'a [String],
    /// What the game registered.
    pub schema: Option<&'a SchemaDef>,
    /// Entities of the inspected map, for fields that point at one.
    pub entities: Vec<(EntityId, &'a str)>,
    /// Kinds the markers of the inspected map have, sorted.
    pub marker_kinds: Vec<&'a str>,
    /// The selected entity shows something.
    pub visible: bool,
    /// The selected entity has a collider.
    pub solid: bool,
    /// The selected entity has a sensor collider.
    pub sensor: bool,
    /// Model of the inspected entity.
    pub model: Option<(AssetRef, u32)>,
    /// File the detail levels of the inspected entity are made from, a model or a mesh.
    pub lod_model: Option<(AssetRef, u32)>,
    /// Prefab the inspected entity places, with the distance its picture takes
    /// over at, whether one is baked right now and how it is baked.
    pub lod_prefab: Option<(AssetRef, Option<f32>, bool, crate::impostor::Setup)>,
    /// Component index of the collider the gizmo moves.
    pub grabbed: Option<usize>,
    /// Tiles placed on the inspected layer, the widgets work on a copy without them.
    pub tiles: usize,
    /// What a collider asked for, the caller has the editor to do it.
    pub wish: Cell<Option<Wish>>,
}

pub(super) enum Wish {
    Grab(Option<usize>),
    /// Open this collider file in its workspace.
    Edit(AssetRef),
    /// Open this detail level file in its workspace.
    EditLod(AssetRef),
    EditAnimator(AssetRef),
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
}

impl<'a> Catalog<'a> {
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
            files: &project.assets,
            schema: project.schema.as_ref(),
            entities: Vec::new(),
            marker_kinds: Vec::new(),
            visible: false,
            solid: false,
            sensor: false,
            model: None,
            lod_model: None,
            lod_prefab: None,
            grabbed: None,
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
    let Some(before) = editor.selection.and_then(|id| editor.entity(id)).map(light) else {
        map_settings(ui, editor);
        return;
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
    catalog.grabbed = editor.sub_selection;
    let entities = &editor.map().def.entities;
    catalog.entities = entities.iter().map(|e| (e.id, e.name.as_str())).collect();
    catalog.marker_kinds = marker_kinds(entities);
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
    catalog.tiles = editor.selected_layer().map_or(0, |layer| {
        let tiles = layer.chunks.iter().flat_map(|chunk| &chunk.tiles);
        tiles.filter(|tile| **tile != EMPTY_TILE).count()
    });
    entity(ui, &mut after, &catalog);
    let wish = catalog.wish.take();
    if matches!(wish, Some(Wish::AddSensor)) {
        after.components.push(ComponentDef::Collider(sensor_box()));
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
    if after != before {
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
        Some(Wish::BakeLod(prefab)) => crate::impostor::request(editor, prefab),
        Some(Wish::LodSetup(prefab, setup)) => crate::impostor::set_setup(editor, &prefab, setup),
        Some(Wish::LodDistance(lod, distance)) => {
            crate::impostor::set_distance(editor, &lod, distance)
        }
        Some(Wish::Select(id)) => editor.select(Some(id)),
        Some(Wish::ClearTiles | Wish::AddSensor) | None => {}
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
    grid(ui, "entity", |ui| {
        row(ui, "name", |ui| {
            ui.text_edit_singleline(&mut entity.name);
        });
        row(ui, "id", |ui| readout(ui, entity.id.0.to_string()));
    });

    theme::fold(
        ui,
        "transform",
        "Transform",
        |_| {},
        |ui| transform_ui(ui, &mut entity.transform),
    );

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
            let options: [(&str, fn() -> ComponentDef); 12] = [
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
                ("marker", || ComponentDef::Marker(MarkerDef::default())),
                ("interactable", || {
                    ComponentDef::Interactable(InteractableDef::default())
                }),
                ("trigger", || ComponentDef::Trigger(TriggerDef::default())),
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
                let taken = entity.components.iter().any(
                    |c| matches!(c, ComponentDef::Game(game) if game.name == component.name),
                );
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
    grid(ui, "component", |ui| match component {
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
        ComponentDef::DepthOfField(dof) => dof_ui(ui, dof),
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
    properties_ui(ui, &mut properties, catalog);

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
                            if theme::icon_button(ui, theme::icon::TRASH, "Remove item").clicked()
                            {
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
        | PropertyValue::Growth(_) => {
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
        ComponentDef::Game(game) => &game.name,
        ComponentDef::Marker(_) => "marker",
        ComponentDef::Interactable(_) => "interactable",
        ComponentDef::Trigger(_) => "trigger",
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
        row_hint(ui, "once", "Stops reporting after the first entity entered.", |ui| {
            theme::switch(ui, &mut trigger.once);
        });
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
        row_hint(ui, "highlight", "Glow while the pointer is over it.", |ui| {
            let mut on = interactable.highlight.is_some();
            if theme::switch(ui, &mut on).changed() {
                interactable.highlight = on.then(|| Rgba::rgb(0.25, 0.25, 0.25));
            }
            if let Some(tint) = &mut interactable.highlight {
                color_opaque(ui, tint);
            }
        });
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
        ui.checkbox(&mut mesh.cast_shadows, "");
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

fn dof_ui(ui: &mut egui::Ui, dof: &mut DepthOfFieldDef) {
    let current = match dof.mode {
        DofMode::Gaussian => "gaussian",
        DofMode::Bokeh => "bokeh",
    };
    row(ui, "mode", |ui| {
        choice(ui, current, &mut dof.mode, || {
            vec![("gaussian", DofMode::Gaussian), ("bokeh", DofMode::Bokeh)]
        });
    });
    row(ui, "focus distance", |ui| {
        drag(ui, &mut dof.focal_distance, 0.05, 0.01)
    });
    row(ui, "aperture", |ui| {
        drag(ui, &mut dof.aperture_f_stops, 0.01, 0.01);
    });
    row(ui, "sensor height", |ui| {
        let mut millimeters = dof.sensor_height * 1000.0;
        drag(ui, &mut millimeters, 0.1, 0.1);
        dof.sensor_height = millimeters / 1000.0;
    });
    row(ui, "max blur", |ui| {
        drag(ui, &mut dof.max_blur, 0.5, 0.0);
    });
    row(ui, "max depth", |ui| {
        drag(ui, &mut dof.max_depth, 0.5, 0.0);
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
    row(ui, "color", |ui| color_opaque(ui, &mut light.color));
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
        fill(ui, DragValue::new(&mut body.gravity_scale).speed(0.01));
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
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(width, height), layout, |ui| {
            ui.set_min_width(width);
            let spacing = ui.spacing_mut();
            spacing.combo_width = width;
            spacing.text_edit_width = width;
            spacing.slider_width =
                (width - spacing.interact_size.x - spacing.item_spacing.x).max(24.0);
            // rows of one grid share a parent, the label keeps their widgets apart
            ui.push_id(label, content);
        });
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
    ui.spacing_mut().item_spacing.x = GAP;
    for index in 0..N {
        let rect = field(ui, index, size).rect;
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
            ui.checkbox(axis, label);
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
