//! Panels of the terraform workspace: tools, brush, layers and objects.

use bevy::math::IVec2;
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AssetRef, LodAssetDef, MAX_TERRAIN_LAYERS, ScatterKindDef, TerrainDef, TerrainLayerDef,
};
use mge_runtime::terrain::Landscape;

use super::inspector::{Catalog, drag, fill, grid, pair, pick, row};
use crate::{
    state::{Editor, RenameTarget},
    terraform::{HeightmapIo, MAX_RADIUS, MIN_RADIUS, Tool},
    theme,
};

const NO_TERRAIN: &str = "Terrain is only available in 3D maps.";

/// Current tool and what it does, shown in the toolbar.
pub fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    let tool = editor.terraform.tool;
    ui.label(theme::with_icon(
        theme::icon::PAINT_BRUSH,
        tool.label(),
        theme::TEXT_STRONG,
    ));
    ui.label(egui::RichText::new(tool.hint()).color(theme::TEXT_WEAK));
}

/// Icons to pick the tool, along the left edge of the viewport.
pub fn tool_strip(ctx: &egui::Context, viewport: egui::Rect, editor: &mut Editor) {
    const MARGIN: f32 = 10.0;
    if !editor.terrain_allowed() || editor.terrain().is_none() {
        return;
    }
    let area = egui::Area::new(egui::Id::new("terrain tool strip"))
        .order(egui::Order::Foreground)
        .fixed_pos(viewport.left_top() + egui::vec2(MARGIN, MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::BORDER))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS))
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.vertical(|ui| {
                        let mut group = Tool::ALL[0].group();
                        for tool in Tool::ALL {
                            if tool.group() != group {
                                group = tool.group();
                                ui.separator();
                            }
                            let on = editor.terraform.tool == tool;
                            let tip = format!("{}\n{}", tool.label(), tool.hint());
                            if strip_button(ui, on, tool.icon(), &tip).clicked() {
                                editor.terraform.tool = tool;
                            }
                        }
                    });
                });
        });
    // clicks on the strip do not paint
    if area.response.contains_pointer() {
        editor.viewport_hovered = false;
    }
}

/// Icon toggle of the tool strip, larger than the usual one.
fn strip_button(ui: &mut egui::Ui, on: bool, icon: &str, tip: &str) -> egui::Response {
    const SIZE: f32 = theme::CONTROL * 1.5;
    const FADE: f32 = 0.12;
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(SIZE), egui::Sense::click());
    let ctx = ui.ctx();
    let lit = ctx.animate_bool_with_time(response.id.with("on"), on, FADE);
    let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), FADE);
    let fill = egui::Color32::TRANSPARENT
        .lerp_to_gamma(theme::SURFACE_HOVER, hover)
        .lerp_to_gamma(theme::ACCENT_SOFT, lit);
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), fill);
    let color = theme::TEXT_WEAK
        .lerp_to_gamma(theme::TEXT_STRONG, hover)
        .lerp_to_gamma(theme::ACCENT_HOVER, lit);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        theme::icon_font(24.0),
        color,
    );
    response.on_hover_text(tip)
}

pub fn tools(ui: &mut egui::Ui, editor: &mut Editor) {
    if !editor.terrain_allowed() {
        ui.weak(NO_TERRAIN);
        return;
    }
    let Some(terrain) = editor.terrain().cloned() else {
        create(ui, editor);
        return;
    };

    theme::section(ui, "Brush");
    ui.label(egui::RichText::new(editor.terraform.tool.hint()).color(theme::TEXT_WEAK));
    ui.add_space(2.0);
    let state = &mut editor.terraform;
    grid(ui, "brush", |ui| {
        row(ui, "radius", |ui| {
            ui.add(
                theme::Slider::new(&mut state.brush.radius, MIN_RADIUS..=MAX_RADIUS)
                    .logarithmic(true),
            )
            .on_hover_text("Ctrl and the mouse wheel, or [ and ]");
        });
        row(ui, "strength", |ui| {
            ui.add(theme::Slider::new(&mut state.brush.strength, 0.01..=1.0))
                .on_hover_text("Shift and the mouse wheel");
        });
        row(ui, "hardness", |ui| {
            ui.add(theme::Slider::new(&mut state.brush.hardness, 0.0..=1.0))
                .on_hover_text(
                    "Part of the radius that gets the full strength. Alt and the mouse wheel",
                );
        });
        match state.tool {
            Tool::Noise => row(ui, "bump size", |ui| {
                ui.add(theme::Slider::new(&mut state.noise_scale, 1.0..=100.0).logarithmic(true));
            }),
            Tool::Erode => row(ui, "steepest slope", |ui| {
                ui.add(theme::Slider::new(&mut state.talus, 5.0..=80.0).suffix("°"))
                    .on_hover_text("Slopes steeper than this slide down");
            }),
            Tool::Scatter => {
                row(ui, "density", |ui| {
                    ui.add(theme::Slider::new(&mut state.density, 0.1..=50.0).logarithmic(true))
                        .on_hover_text("Objects per 100 square units");
                });
            }
            _ => {}
        }
    });

    match editor.terraform.tool {
        Tool::Paint => paint_with(ui, editor, &terrain),
        Tool::Scatter => scatter_with(ui, editor, &terrain),
        _ => {}
    }

    theme::section(ui, "Terrain");
    let tiles = editor.field().coords().len();
    let size = terrain.tile_size;
    ui.label(
        egui::RichText::new(format!(
            "{tiles} tiles of {size} × {size} units, {} cells each",
            terrain.cells
        ))
        .color(theme::TEXT_WEAK),
    );
    generate_section(ui, editor);

    theme::section(ui, "Heightmap");
    grid(ui, "heightmap", |ui| {
        row(ui, "black is", |ui| {
            drag(ui, &mut editor.terraform.height_low, 0.5, f32::MIN);
        });
        row(ui, "white is", |ui| {
            drag(ui, &mut editor.terraform.height_high, 0.5, f32::MIN);
        });
    });
    ui.horizontal(|ui| {
        if ui
            .button(theme::with_icon(
                theme::icon::DOWNLOAD_SIMPLE,
                "Import…",
                theme::TEXT,
            ))
            .on_hover_text("Stretch a png or r16 picture over all tiles")
            .clicked()
        {
            editor.terraform.heightmap_requested = Some(HeightmapIo::Import);
        }
        if ui
            .button(theme::with_icon(
                theme::icon::EXPORT,
                "Export…",
                theme::TEXT,
            ))
            .on_hover_text("Write all tiles as a 16 bit png or r16 picture")
            .clicked()
        {
            editor.terraform.heightmap_requested = Some(HeightmapIo::Export);
        }
    });

    ui.add_space(12.0);
    if theme::danger_button(ui, theme::icon::TRASH, "Remove terrain")
        .on_hover_text("Can be undone")
        .clicked()
    {
        editor.remove_terrain();
    }
}

/// Layer the paint tool uses, picked right next to the brush.
fn paint_with(ui: &mut egui::Ui, editor: &mut Editor, terrain: &TerrainDef) {
    theme::section(ui, "Paint with");
    for (index, layer) in terrain.layers.iter().enumerate() {
        ui.push_id(("paint with", index), |ui| {
            let on = index == usize::from(editor.terraform.layer);
            let material = layer
                .material
                .as_ref()
                .map_or("no material", |m| m.as_str());
            let text = format!("{}  ·  {material}", layer.name);
            if theme::list_row(ui, on, 0, theme::icon::STACK, &text).clicked() {
                editor.terraform.layer = index as u8;
            }
        });
    }
    let note = match terrain.layers.len() {
        0 => "There is nothing to paint with yet.",
        1 => "The first layer covers the whole ground. Add a second one to paint over it.",
        _ => "",
    };
    if !note.is_empty() {
        ui.label(egui::RichText::new(note).color(theme::WARN));
    }
    if terrain.layers.len() < MAX_TERRAIN_LAYERS {
        ui.add_space(4.0);
        let add = theme::with_icon(theme::icon::PLUS, "Add layer", theme::TEXT);
        if ui.button(add).clicked() {
            let mut def = terrain.clone();
            def.layers.push(TerrainLayerDef {
                name: format!("layer {}", def.layers.len() + 1),
                ..Default::default()
            });
            editor.terraform.layer = (def.layers.len() - 1) as u8;
            editor.set_terrain(def, false);
        }
    }
}

/// Object the scatter tool places.
fn scatter_with(ui: &mut egui::Ui, editor: &mut Editor, terrain: &TerrainDef) {
    theme::section(ui, "Scatter");
    for (index, kind) in terrain.scatter.iter().enumerate() {
        ui.push_id(("scatter with", index), |ui| {
            let on = index == usize::from(editor.terraform.scatter_kind);
            if theme::list_row(ui, on, 0, theme::icon::PACKAGE, &kind.name).clicked() {
                editor.terraform.scatter_kind = index as u16;
            }
        });
    }
    if terrain.scatter.is_empty() {
        ui.label(
            egui::RichText::new("Add an object in the Layers panel first.").color(theme::WARN),
        );
    }
}

/// Sizes of a terrain that does not exist yet.
fn create(ui: &mut egui::Ui, editor: &mut Editor) {
    theme::section(ui, "New terrain");
    ui.label(
        egui::RichText::new("This map has no terrain yet. Tiles are added where you sculpt.")
            .color(theme::TEXT_WEAK),
    );
    ui.add_space(4.0);
    let def = &mut editor.terraform.new_terrain;
    grid(ui, "new terrain", |ui| {
        row(ui, "tile size", |ui| {
            fill(
                ui,
                DragValue::new(&mut def.tile_size)
                    .speed(1.0)
                    .range(8.0..=1024.0),
            )
            .on_hover_text("Edge of one tile in world units");
        });
        row(ui, "cells", |ui| {
            fill(ui, DragValue::new(&mut def.cells).speed(1.0).range(8..=255))
                .on_hover_text("Cells along the edge of a tile. More cells give finer detail");
        });
    });
    ui.add_space(6.0);
    if theme::primary_button(ui, theme::icon::PLUS, "Create terrain").clicked() {
        let def = editor.terraform.new_terrain.clone();
        editor.create_terrain(def);
    }
}

pub fn layers(ui: &mut egui::Ui, editor: &mut Editor) {
    if !editor.terrain_allowed() {
        ui.weak(NO_TERRAIN);
        return;
    }
    let Some(mut def) = editor.terrain().cloned() else {
        ui.weak("Create a terrain to give it layers.");
        return;
    };
    let catalog = Catalog::new(&editor.project);
    let mut sources: Vec<&str> = catalog.prefabs.iter().map(|p| p.path.as_str()).collect();
    sources.extend(&catalog.models);
    let mut layer = usize::from(editor.terraform.layer);
    let mut kind = usize::from(editor.terraform.scatter_kind);
    let mut remove_layer = None;
    let mut remove_kind = None;
    let mut rename = editor.rename.take();
    let mut renamed = None;
    let mut start = None;

    theme::section(ui, "Layers");
    if def.layers.is_empty() {
        ui.label(
            egui::RichText::new("Layers are materials you paint onto the ground.")
                .color(theme::TEXT_WEAK),
        );
    }
    for index in 0..def.layers.len() {
        ui.push_id(("layer", index), |ui| {
            let here = |target: &RenameTarget| *target == RenameTarget::Layer(index);
            if super::rename_field(ui, &mut rename, here, 0, &mut renamed) {
                return;
            }
            let name = def.layers[index].name.clone();
            let response = theme::list_row(ui, index == layer, 0, theme::icon::STACK, &name);
            if response.clicked() {
                layer = index;
                editor.terraform.tool = Tool::Paint;
            }
            response.context_menu(|ui| {
                if theme::menu_item(ui, theme::icon::TEXTBOX, "Rename") {
                    start = Some(RenameTarget::Layer(index));
                }
                if theme::menu_item(ui, theme::icon::TRASH, "Remove Layer") {
                    remove_layer = Some(index);
                }
            });
        });
    }
    if let Some(selected) = def.layers.get_mut(layer) {
        layer_ui(ui, selected, &catalog);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_enabled_ui(def.layers.len() < MAX_TERRAIN_LAYERS, |ui| {
            if ui
                .button(theme::with_icon(
                    theme::icon::PLUS,
                    "Add layer",
                    theme::TEXT,
                ))
                .on_disabled_hover_text("A terrain has at most 8 layers")
                .clicked()
            {
                def.layers.push(TerrainLayerDef {
                    name: format!("layer {}", def.layers.len() + 1),
                    ..Default::default()
                });
                layer = def.layers.len() - 1;
            }
        });
        if layer < def.layers.len()
            && theme::icon_button(ui, theme::icon::TRASH, "Remove the selected layer").clicked()
        {
            remove_layer = Some(layer);
        }
    });

    theme::section(ui, "Objects");
    if def.scatter.is_empty() {
        ui.label(
            egui::RichText::new("Prefabs or models the scatter tool places on the ground.")
                .color(theme::TEXT_WEAK),
        );
    }
    for index in 0..def.scatter.len() {
        ui.push_id(("kind", index), |ui| {
            let here = |target: &RenameTarget| *target == RenameTarget::Scatter(index);
            if super::rename_field(ui, &mut rename, here, 0, &mut renamed) {
                return;
            }
            let name = def.scatter[index].name.clone();
            let response = theme::list_row(ui, index == kind, 0, theme::icon::PACKAGE, &name);
            if response.clicked() {
                kind = index;
                editor.terraform.tool = Tool::Scatter;
            }
            response.context_menu(|ui| {
                if theme::menu_item(ui, theme::icon::TEXTBOX, "Rename") {
                    start = Some(RenameTarget::Scatter(index));
                }
                if theme::menu_item(ui, theme::icon::TRASH, "Remove Object") {
                    remove_kind = Some(index);
                }
            });
        });
    }
    let mut act = None;
    if let Some(selected) = def.scatter.get_mut(kind) {
        // where the picture of a prefab takes over
        let stand_in = selected
            .lod
            .as_ref()
            .and_then(|lod| crate::impostor::stand_in(&editor.project, lod));
        let baking = crate::impostor::busy(editor);
        let prefab = selected.source.clone().filter(crate::impostor::is_prefab);
        let setup =
            prefab.map(|prefab| crate::impostor::setup(&mut editor.lod, &editor.project, &prefab));
        act = kind_ui(ui, selected, &sources, stand_in, baking, setup);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui
            .button(theme::with_icon(
                theme::icon::PLUS,
                "Add object",
                theme::TEXT,
            ))
            .clicked()
        {
            def.scatter.push(ScatterKindDef {
                name: format!("object {}", def.scatter.len() + 1),
                ..Default::default()
            });
            kind = def.scatter.len() - 1;
        }
        if kind < def.scatter.len()
            && theme::icon_button(ui, theme::icon::TRASH, "Remove the selected object").clicked()
        {
            remove_kind = Some(kind);
        }
    });

    editor.terraform.layer = layer as u8;
    editor.terraform.scatter_kind = kind as u16;
    // the file of the detail levels has to be there before the preview asks for it
    for kind in &def.scatter {
        if let (Some(lod), Some(source)) = (&kind.lod, &kind.source) {
            editor.project.lod(lod, source, 0);
        }
    }
    editor.set_terrain(def, true);
    match act {
        Some(KindAct::Edit(lod, source)) => editor.open_lod(&lod, &source, 0),
        Some(KindAct::Bake(source)) => crate::impostor::request(editor, source),
        Some(KindAct::Setup(source, setup)) => crate::impostor::set_setup(editor, &source, setup),
        Some(KindAct::Distance(lod, distance)) => {
            crate::impostor::set_distance(editor, &lod, distance)
        }
        None => {}
    }
    if let Some(error) = &editor.lod.impostor_error {
        ui.colored_label(theme::DANGER, error);
    }
    editor.rename = rename;
    if let Some(keep) = renamed {
        editor.finish_rename(keep);
    }
    if let Some(target) = start {
        editor.start_rename(target);
    }
    if let Some(index) = remove_layer {
        editor.remove_terrain_layer(index);
    }
    if let Some(index) = remove_kind {
        editor.remove_scatter_kind(index);
    }
}

fn layer_ui(ui: &mut egui::Ui, layer: &mut TerrainLayerDef, catalog: &Catalog) {
    grid(ui, "layer", |ui| {
        row(ui, "name", |ui| {
            ui.text_edit_singleline(&mut layer.name);
        });
        row(ui, "material", |ui| {
            pick(
                ui,
                "layer material",
                &mut layer.material,
                &catalog.materials,
            );
        });
        row(ui, "size", |ui| {
            fill(
                ui,
                DragValue::new(&mut layer.size)
                    .speed(0.05)
                    .range(0.05..=1000.0),
            )
            .on_hover_text("World units one repeat of the textures covers");
        });
    });
}

/// What the user wants done with the detail levels of a scattered object.
enum KindAct {
    /// The detail level file and its model, to edit in the tab of their own.
    Edit(AssetRef, AssetRef),
    /// Takes the pictures of this prefab.
    Bake(AssetRef),
    /// Changes how the pictures of this prefab are taken.
    Setup(AssetRef, crate::impostor::Setup),
    /// Moves the distance the picture of a prefab takes over at.
    Distance(AssetRef, f32),
}

/// `stand_in` is the distance the picture of a prefab takes over at, once it is baked.
fn kind_ui(
    ui: &mut egui::Ui,
    kind: &mut ScatterKindDef,
    sources: &[&str],
    stand_in: Option<f32>,
    baking: bool,
    setup: Option<crate::impostor::Setup>,
) -> Option<KindAct> {
    let mut act = None;
    let source = kind
        .source
        .clone()
        .filter(|source| !source.as_str().is_empty());
    // detail levels are made from a model file, a prefab has a picture of itself
    let prefab = source.clone().filter(crate::impostor::is_prefab);
    let model = source.filter(|source| !source.is_document());
    match model.as_ref().or(prefab.as_ref()) {
        Some(source) if kind.lod.is_some() => kind.lod = Some(LodAssetDef::path_for(source)),
        Some(_) => {}
        None => kind.lod = None,
    }
    grid(ui, "kind", |ui| {
        row(ui, "name", |ui| {
            ui.text_edit_singleline(&mut kind.name);
        });
        row(ui, "source", |ui| {
            pick(ui, "kind source", &mut kind.source, sources);
        });
        row(ui, "scale", |ui| {
            pair(
                ui,
                DragValue::new(&mut kind.scale_min)
                    .speed(0.01)
                    .range(0.01..=100.0)
                    .prefix("min "),
                DragValue::new(&mut kind.scale_max)
                    .speed(0.01)
                    .range(0.01..=100.0)
                    .prefix("max "),
            );
        });
        row(ui, "random turn", |ui| {
            ui.checkbox(&mut kind.random_yaw, "");
        });
        row(ui, "follow slope", |ui| {
            ui.add(theme::Slider::new(&mut kind.align_to_normal, 0.0..=1.0))
                .on_hover_text("0 stands upright, 1 leans with the ground");
        });
        row(ui, "sway", |ui| {
            ui.add(theme::Slider::new(&mut kind.sway, 0.0..=3.0))
                .on_hover_text(
                    "How much the wind of the map moves it: 0 is stiff, 1 a tree, more is grass. \
                     Only what is near sways.",
                );
        });
        row(ui, "visible up to", |ui| {
            fill(
                ui,
                DragValue::new(&mut kind.cull_distance)
                    .speed(1.0)
                    .range(0.0..=100_000.0),
            )
            .on_hover_text("Distance in world units, 0 shows it at any distance");
        });
        if let Some(prefab) = &prefab {
            row(ui, "impostor", |ui| {
                ui.horizontal(|ui| {
                    let mut on = kind.lod.is_some();
                    ui.checkbox(&mut on, "").on_hover_text(
                        "Draws the whole prefab as a few flat pictures from afar. \
                         Models in the prefab keep their own detail levels up to there.",
                    );
                    if on != kind.lod.is_some() {
                        kind.lod = on.then(|| LodAssetDef::path_for(prefab));
                        // the first pictures are taken right away
                        if on && stand_in.is_none() && !baking {
                            act = Some(KindAct::Bake(prefab.clone()));
                        }
                    }
                    let Some(lod) = &kind.lod else {
                        return;
                    };
                    if let Some(mut distance) = stand_in {
                        let drag = ui
                            .add(
                                DragValue::new(&mut distance)
                                    .speed(1.0)
                                    .range(1.0..=100_000.0)
                                    .prefix("from "),
                            )
                            .on_hover_text("Distance the pictures take over at");
                        if drag.changed() {
                            act = Some(KindAct::Distance(lod.clone(), distance));
                        }
                    }
                    let label = match (baking, stand_in) {
                        (true, _) => "Baking…",
                        (false, Some(_)) => "Bake Again",
                        (false, None) => "Bake",
                    };
                    if ui.add_enabled(!baking, egui::Button::new(label)).clicked() {
                        act = Some(KindAct::Bake(prefab.clone()));
                    }
                    if let Some(mut wanted) = setup {
                        ui.menu_button("Setup", |ui| {
                            grid(ui, "kind impostor", |ui| {
                                super::lod::impostor_setup_ui(ui, &mut wanted)
                            });
                        })
                        .response
                        .on_hover_text("How the pictures are taken, used by the next bake");
                        if Some(wanted) != setup {
                            act = Some(KindAct::Setup(prefab.clone(), wanted));
                        }
                    }
                });
            });
        }
        row(ui, "level of detail", |ui| {
            if prefab.is_some() {
                ui.weak("taken from the models in the prefab");
                return;
            }
            let Some(model) = &model else {
                ui.weak("needs a model as source");
                return;
            };
            ui.horizontal(|ui| {
                let mut on = kind.lod.is_some();
                ui.checkbox(&mut on, "").on_hover_text(
                    "Draws simpler versions of the model from afar. \
                     The levels are shared with every node that uses the model.",
                );
                if on != kind.lod.is_some() {
                    kind.lod = on.then(|| LodAssetDef::path_for(model));
                }
                if let Some(lod) = &kind.lod
                    && ui.button("Edit in LOD tab").clicked()
                {
                    act = Some(KindAct::Edit(lod.clone(), model.clone()));
                }
            });
        });
    });
    kind.scale_max = kind.scale_max.max(kind.scale_min);
    act
}

const LANDSCAPES: [(&str, Landscape); 4] = [
    ("Hills", Landscape::Hills),
    ("Mountains", Landscape::Mountains),
    ("Island", Landscape::Island),
    ("Flat", Landscape::Flat),
];

/// Settings for filling the whole terrain at once.
fn generate_section(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut run = false;
    theme::fold(
        ui,
        "terrain generate",
        "Generate",
        |_| {},
        |ui| {
            let settings = &mut editor.terraform.generate;
            grid(ui, "generate", |ui| {
                row(ui, "landscape", |ui| {
                    let current = LANDSCAPES
                        .iter()
                        .find(|(_, landscape)| *landscape == settings.landscape)
                        .map_or("Hills", |(label, _)| label);
                    egui::ComboBox::from_id_salt("landscape")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (label, landscape) in LANDSCAPES {
                                ui.selectable_value(&mut settings.landscape, landscape, label);
                            }
                        });
                });
                row(ui, "seed", |ui| {
                    fill(ui, DragValue::new(&mut settings.seed).speed(1.0));
                });
                row(ui, "height", |ui| {
                    fill(
                        ui,
                        DragValue::new(&mut settings.height)
                            .speed(0.5)
                            .range(0.0..=5000.0),
                    )
                    .on_hover_text("Height of the highest peaks");
                });
                row(ui, "feature size", |ui| {
                    fill(
                        ui,
                        DragValue::new(&mut settings.feature_size)
                            .speed(1.0)
                            .range(1.0..=10_000.0),
                    )
                    .on_hover_text("Size of the largest hills");
                });
                row(ui, "tiles", |ui| {
                    pair(
                        ui,
                        DragValue::new(&mut settings.tiles.x)
                            .range(1..=64)
                            .prefix("x "),
                        DragValue::new(&mut settings.tiles.y)
                            .range(1..=64)
                            .prefix("y "),
                    );
                });
                row(ui, "erosion", |ui| {
                    fill(
                        ui,
                        DragValue::new(&mut settings.erosion)
                            .speed(50.0)
                            .range(0..=20_000),
                    )
                    .on_hover_text("Water droplets per tile that carve valleys, 0 for none");
                });
            });
            settings.tiles = settings.tiles.max(IVec2::ONE);
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Replaces all heights. Painted layers and objects stay.")
                    .color(theme::TEXT_WEAK),
            );
            ui.add_space(6.0);
            match &editor.generating {
                Some(made) => {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::ProgressBar::new(made.fraction())
                                .desired_width(160.0)
                                .desired_height(6.0),
                        );
                        if ui.small_button("Stop").clicked() {
                            made.cancel();
                        }
                    });
                }
                None => {
                    run = theme::primary_button(ui, theme::icon::PLUS, "Generate").clicked();
                }
            }
        },
    );
    if run {
        editor.generating = crate::terraform::Generating::start(editor);
    }
}
