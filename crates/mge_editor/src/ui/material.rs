//! Editor of the selected material. Edits are written to disk right away.

use bevy::math::Vec4;
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AlphaModeDef, AssetRef, BlendDef, CustomMaterialDef, GraphMaterialDef, MAX_SHADER_PARAMS, MAX_SHADER_TEXTURES,
    MaterialDef, ShaderParam, ShaderTexture, StandardMaterialDef,
};

use super::inspector::{
    Catalog, choice, color, color_hdr, fill, grid, pair, pick, pick_required, row,
};
use crate::{
    state::{Doomed, Editor},
    theme,
};

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor, index: usize) {
    let Some(material) = editor.project.materials.get(index) else {
        editor.selected_material = None;
        return;
    };
    let before = material.def.clone();
    let mut after = before.clone();
    let catalog = Catalog::new(&editor.project);

    let mut delete = false;
    let mut duplicate = false;
    let full = editor
        .project
        .root
        .join(material.path.as_str())
        .display()
        .to_string();
    let header = ui
        .horizontal(|ui| {
            ui.heading(&material.name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                delete |= theme::icon_button(ui, theme::icon::TRASH, "Delete material").clicked();
                duplicate |=
                    theme::icon_button(ui, theme::icon::COPY, "Duplicate material").clicked();
            });
        })
        .response;
    let path = ui.weak(material.path.as_str());
    header
        .union(path)
        .interact(egui::Sense::click())
        .context_menu(|ui| {
            duplicate |= theme::menu_item(ui, theme::icon::COPY, "Duplicate");
            theme::copy_item(ui, "Copy Name", &material.name);
            theme::copy_item(ui, "Copy Path", &full);
            ui.separator();
            delete |= theme::menu_item(ui, theme::icon::TRASH, "Delete");
        });
    ui.separator();
    if delete || duplicate {
        if delete {
            editor.confirm = Some(Doomed::Material(index));
        } else {
            editor.duplicate_material(index);
        }
        return;
    }

    let current = match after {
        MaterialDef::Standard(_) => "standard",
        MaterialDef::Custom(_) => "shader",
        MaterialDef::Graph(_) => "graph",
    };
    let base = after.base().clone();
    // a shader material needs a shader to point at
    let shader = catalog.shaders.first().copied();
    grid(ui, "kind", |ui| {
        row(ui, "kind", |ui| {
            choice(ui, current, &mut after, || {
                let mut kinds = vec![("standard", MaterialDef::Standard(base.clone()))];
                if let Some(shader) = shader {
                    kinds.push((
                        "shader",
                        MaterialDef::Custom(CustomMaterialDef {
                            shader: AssetRef::new(shader),
                            base: base.clone(),
                            params: Vec::new(),
                            textures: Vec::new(),
                        }),
                    ));
                }
                kinds.push(("graph", MaterialDef::Graph(graph_from(&base))));
                kinds
            });
        });
    });

    match &mut after {
        MaterialDef::Standard(standard) => standard_ui(ui, standard, &catalog, true),
        MaterialDef::Custom(custom) => custom_ui(ui, custom, &catalog),
        MaterialDef::Graph(graph) => {
            if let Err(error) = graph.compile() {
                ui.colored_label(theme::WARN, format!("The graph can not be drawn: {error}"));
            }
            theme::section(ui, "Node");
            super::material_graph::node_ui(ui, editor.material_graph.picked, graph, &catalog);
            ui.weak("The nodes are edited in the Material graph panel next to the assets");
            theme::section(ui, "Standard inputs");
            ui.weak("What the output takes where no link comes in");
            standard_ui(ui, &mut graph.base, &catalog, false);
        }
    }

    if after != before {
        editor.set_material(index, after);
    }
}

/// A graph that starts with the color and textures of the material.
fn graph_from(base: &StandardMaterialDef) -> GraphMaterialDef {
    GraphMaterialDef {
        base: base.clone(),
        ..GraphMaterialDef::default()
    }
}

/// Variation needs the built-in shader, a shader material brings its own.
fn standard_ui(
    ui: &mut egui::Ui,
    material: &mut StandardMaterialDef,
    catalog: &Catalog,
    variation: bool,
) {
    let images = &catalog.images;
    grid(ui, "standard", |ui| {
        row(ui, "base color", |ui| color(ui, &mut material.base_color));
        row(ui, "base color texture", |ui| {
            pick(ui, "base", &mut material.base_color_texture, images);
        });
        row(ui, "metallic", |ui| unit(ui, &mut material.metallic));
        row(ui, "roughness", |ui| {
            unit(ui, &mut material.perceptual_roughness);
        });
        row(ui, "metallic roughness texture", |ui| {
            pick(ui, "mr", &mut material.metallic_roughness_texture, images);
        });
        row(ui, "normal map", |ui| {
            pick(ui, "normal", &mut material.normal_map_texture, images);
        });
        row(ui, "occlusion texture", |ui| {
            pick(ui, "occlusion", &mut material.occlusion_texture, images);
        });
        row(ui, "emissive", |ui| color_hdr(ui, &mut material.emissive));
        row(ui, "emissive texture", |ui| {
            pick(ui, "emissive", &mut material.emissive_texture, images);
        });
        let current = match material.alpha_mode {
            AlphaModeDef::Opaque => "opaque",
            AlphaModeDef::Mask(_) => "mask",
            AlphaModeDef::Blend => "blend",
            AlphaModeDef::Add => "add",
            AlphaModeDef::Multiply => "multiply",
        };
        row(ui, "alpha mode", |ui| {
            choice(ui, current, &mut material.alpha_mode, || {
                vec![
                    ("opaque", AlphaModeDef::Opaque),
                    ("mask", AlphaModeDef::Mask(0.5)),
                    ("blend", AlphaModeDef::Blend),
                    ("add", AlphaModeDef::Add),
                    ("multiply", AlphaModeDef::Multiply),
                ]
            });
        });
        if let AlphaModeDef::Mask(cutoff) = &mut material.alpha_mode {
            row(ui, "alpha cutoff", |ui| unit(ui, cutoff));
        }
        row(ui, "double sided", |ui| {
            theme::switch(ui, &mut material.double_sided);
        });
        row(ui, "unlit", |ui| {
            theme::switch(ui, &mut material.unlit);
        });
    });

    theme::section(ui, "Tiling");
    let triplanar = variation && material.triplanar.enabled;
    grid(ui, "tiling", |ui| {
        let uv = &mut material.uv;
        row(ui, "tiling", |ui| {
            let hint = if triplanar {
                "Repeats of the textures per world unit"
            } else {
                "Repeats of the textures across the surface"
            };
            pair(
                ui,
                DragValue::new(&mut uv.tiling.x).speed(0.05).prefix("x "),
                DragValue::new(&mut uv.tiling.y).speed(0.05).prefix("y "),
            )
            .on_hover_text(hint);
        });
        row(ui, "offset", |ui| {
            pair(
                ui,
                DragValue::new(&mut uv.offset.x).speed(0.01).prefix("x "),
                DragValue::new(&mut uv.offset.y).speed(0.01).prefix("y "),
            );
        });
        row(ui, "rotation", |ui| {
            fill(ui, DragValue::new(&mut uv.rotation).speed(1.0).suffix("°"));
        });
    });
    if !variation {
        return;
    }

    grid(ui, "triplanar", |ui| {
        let triplanar = &mut material.triplanar;
        row(ui, "triplanar", |ui| {
            theme::switch(ui, &mut triplanar.enabled).on_hover_text(
                "Lays the textures along the world axes instead of the uvs of the mesh, \
                 without stretching or seams",
            );
        });
        if triplanar.enabled {
            row(ui, "edge sharpness", |ui| {
                unit(ui, &mut triplanar.sharpness)
            });
        }
    });

    theme::section(ui, "Detail");
    grid(ui, "detail", |ui| {
        let detail = &mut material.detail;
        row(ui, "detail color", |ui| {
            pick(ui, "detail color", &mut detail.color_texture, images)
        });
        row(ui, "detail normal", |ui| {
            pick(ui, "detail normal", &mut detail.normal_texture, images)
        });
        if detail.active() {
            row(ui, "detail tiling", |ui| {
                let hint = "Repeats of the detail textures per tile";
                pair(
                    ui,
                    DragValue::new(&mut detail.tiling.x).speed(0.1).prefix("x "),
                    DragValue::new(&mut detail.tiling.y).speed(0.1).prefix("y "),
                )
                .on_hover_text(hint);
            });
            if detail.color_texture.is_some() {
                row(ui, "color strength", |ui| {
                    unit(ui, &mut detail.color_strength)
                });
            }
            if detail.normal_texture.is_some() {
                row(ui, "normal strength", |ui| {
                    ui.add(theme::Slider::new(&mut detail.normal_strength, 0.0..=2.0));
                });
            }
            row(ui, "fade distance", |ui| {
                fill(
                    ui,
                    DragValue::new(&mut detail.fade_distance)
                        .speed(0.5)
                        .range(0.0..=10000.0),
                )
                .on_hover_text("Distance at which the detail is gone, 0 keeps it everywhere");
            });
        }
    });

    theme::section(ui, "Variation");
    grid(ui, "variation", |ui| {
        let variation = &mut material.variation;
        row(ui, "stochastic", |ui| {
            theme::switch(ui, &mut variation.stochastic)
                .on_hover_text("Shifts the textures randomly per patch to hide the repetition");
        });
        if variation.stochastic {
            row(ui, "patch size", |ui| {
                ui.add(theme::Slider::new(&mut variation.patch_size, 0.05..=4.0).logarithmic(true))
                    .on_hover_text("Size of a patch in tiles");
            });
            row(ui, "blend sharpness", |ui| {
                unit(ui, &mut variation.blend_sharpness)
            });
        }
        row(ui, "macro strength", |ui| {
            ui.add(theme::Slider::new(&mut variation.macro_strength, 0.0..=1.0))
                .on_hover_text("Large patches of different brightness, seen from far away");
        });
        if variation.macro_strength > 0.0 {
            row(ui, "macro size", |ui| {
                ui.add(
                    theme::Slider::new(&mut variation.macro_size, 0.5..=100.0).logarithmic(true),
                )
                .on_hover_text("Size of the brightness patches in world units");
            });
        }
    });
    // only these two read a texture more than once
    if material.variation.stochastic || material.triplanar.enabled {
        grid(ui, "blend", |ui| {
            row(ui, "blending", |ui| {
                let current = match material.blend {
                    BlendDef::Dithered => "dithered",
                    BlendDef::Smooth => "smooth",
                };
                choice(ui, current, &mut material.blend, || {
                    vec![
                        ("dithered", BlendDef::Dithered),
                        ("smooth", BlendDef::Smooth),
                    ]
                });
            });
        });
    }
}

fn custom_ui(ui: &mut egui::Ui, material: &mut CustomMaterialDef, catalog: &Catalog) {
    grid(ui, "shader", |ui| {
        row(ui, "shader", |ui| {
            pick_required(ui, "shader", &mut material.shader, &catalog.shaders);
        });
    });

    theme::section(ui, "Parameters");
    let mut remove = None;
    for (index, param) in material.params.iter_mut().enumerate() {
        ui.push_id(("param", index), |ui| {
            ui.horizontal(|ui| {
                ui.weak(format!("{index}"));
                ui.add(egui::TextEdit::singleline(&mut param.name).desired_width(90.0));
                for value in param.value.as_mut() {
                    ui.add(DragValue::new(value).speed(0.01));
                }
                if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        material.params.remove(index);
    }
    if material.params.len() < MAX_SHADER_PARAMS && ui.small_button("Add parameter").clicked() {
        material.params.push(ShaderParam {
            name: format!("param_{}", material.params.len()),
            value: Vec4::ZERO,
        });
    }
    ui.weak("The shader reads them as params.values[index]");

    theme::section(ui, "Textures");
    let mut remove = None;
    for (index, texture) in material.textures.iter_mut().enumerate() {
        ui.push_id(("texture", index), |ui| {
            ui.horizontal(|ui| {
                ui.weak(format!("{index}"));
                ui.add(egui::TextEdit::singleline(&mut texture.name).desired_width(90.0));
                pick_required(ui, "file", &mut texture.texture, &catalog.images);
                theme::labeled_switch(ui, &mut texture.data, "data")
                    .on_hover_text("Normals, roughness and the like: read linear, not as colour");
                if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        material.textures.remove(index);
    }
    // a slot without an image would not load
    if let Some(image) = catalog.images.first()
        && material.textures.len() < MAX_SHADER_TEXTURES
        && ui.small_button("Add texture").clicked()
    {
        material.textures.push(ShaderTexture {
            name: format!("texture_{}", material.textures.len()),
            texture: AssetRef::new(*image),
            data: false,
        });
    }
    if catalog.images.is_empty() {
        ui.weak("Import an image to add textures");
    }

    theme::section(ui, "Standard inputs");
    standard_ui(ui, &mut material.base, catalog, false);
}

fn unit(ui: &mut egui::Ui, value: &mut f32) {
    ui.add(theme::Slider::new(value, 0.0..=1.0));
}
