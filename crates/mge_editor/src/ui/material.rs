//! Editor of the selected material. Edits are written to disk right away.

use std::mem::discriminant;

use bevy::math::Vec4;
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    AlphaModeDef, AssetRef, CustomMaterialDef, MAX_SHADER_PARAMS, MAX_SHADER_TEXTURES,
    MaterialDef, ShaderParam, ShaderTexture, StandardMaterialDef,
};

use super::inspector::{Catalog, choice, color, grid, pick, pick_required, row};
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
    let full = editor.project.root.join(material.path.as_str()).display().to_string();
    let header = ui
        .horizontal(|ui| {
            ui.heading(&material.name);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                delete |= theme::icon_button(ui, theme::icon::TRASH, "Delete material").clicked();
                duplicate |= theme::icon_button(ui, theme::icon::COPY, "Duplicate material").clicked();
            });
        })
        .response;
    let path = ui.weak(material.path.as_str());
    header.union(path).interact(egui::Sense::click()).context_menu(|ui| {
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

    // a shader material needs a shader to point at
    if let Some(shader) = catalog.shaders.first() {
        let current = match after {
            MaterialDef::Standard(_) => "standard",
            MaterialDef::Custom(_) => "shader",
        };
        let base = after.base().clone();
        grid(ui, "kind", |ui| {
            row(ui, "kind", |ui| {
                choice(ui, current, &mut after, || {
                    vec![
                        ("standard", MaterialDef::Standard(base.clone())),
                        (
                            "shader",
                            MaterialDef::Custom(CustomMaterialDef {
                                shader: AssetRef::new(*shader),
                                base: base.clone(),
                                params: Vec::new(),
                                textures: Vec::new(),
                            }),
                        ),
                    ]
                });
            });
        });
    }

    match &mut after {
        MaterialDef::Standard(standard) => standard_ui(ui, standard, &catalog),
        MaterialDef::Custom(custom) => custom_ui(ui, custom, &catalog),
    }

    if after != before {
        if discriminant(&after) != discriminant(&before) {
            editor.rebuild_after_reload = true;
        }
        editor.project.set_material(index, after);
    }
}

fn standard_ui(ui: &mut egui::Ui, material: &mut StandardMaterialDef, catalog: &Catalog) {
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
        row(ui, "emissive", |ui| color(ui, &mut material.emissive));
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
            ui.checkbox(&mut material.double_sided, "");
        });
        row(ui, "unlit", |ui| {
            ui.checkbox(&mut material.unlit, "");
        });
    });
}

fn custom_ui(ui: &mut egui::Ui, material: &mut CustomMaterialDef, catalog: &Catalog) {
    grid(ui, "shader", |ui| {
        row(ui, "shader", |ui| {
            pick_required(ui, "shader", &mut material.shader, &catalog.shaders);
        });
    });

    ui.separator();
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

    ui.separator();
    theme::section(ui, "Textures");
    let mut remove = None;
    for (index, texture) in material.textures.iter_mut().enumerate() {
        ui.push_id(("texture", index), |ui| {
            ui.horizontal(|ui| {
                ui.weak(format!("{index}"));
                ui.add(egui::TextEdit::singleline(&mut texture.name).desired_width(90.0));
                pick_required(ui, "file", &mut texture.texture, &catalog.images);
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
        });
    }
    if catalog.images.is_empty() {
        ui.weak("Import an image to add textures");
    }

    ui.separator();
    theme::section(ui, "Standard inputs");
    standard_ui(ui, &mut material.base, catalog);
}

fn unit(ui: &mut egui::Ui, value: &mut f32) {
    ui.add(egui::Slider::new(value, 0.0..=1.0));
}
