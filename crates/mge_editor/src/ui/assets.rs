//! Asset browser: materials, prefabs and imported files of the project.

use bevy_egui::egui;
use mge_format::{AssetRef, ComponentDef, MaterialDef, ModelDef};

use super::inspector::is_model;
use crate::{state::Editor, theme};

enum Action {
    Import,
    Refresh,
    NewMaterial,
    NewShaderMaterial,
    SelectMaterial(usize),
    ApplyMaterial(usize),
    Place(String),
    NewPrefab,
    EditPrefab(usize),
    PlacePrefab(usize),
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut action = None;
    let has_mesh = editor
        .selection
        .and_then(|id| editor.entity(id))
        .is_some_and(|entity| {
            entity
                .components
                .iter()
                .any(|component| matches!(component, ComponentDef::Mesh(_)))
        });

    use theme::icon;
    ui.horizontal(|ui| {
        let button = |ui: &mut egui::Ui, icon: &str, text: &str, tip: &str| {
            ui.button(theme::with_icon(icon, text, theme::TEXT))
                .on_hover_text(tip)
                .clicked()
        };
        if button(ui, icon::DOWNLOAD_SIMPLE, "Import", "Copy files into the project") {
            action = Some(Action::Import);
        }
        theme::divider(ui);
        if button(ui, icon::PALETTE, "Material", "New material") {
            action = Some(Action::NewMaterial);
        }
        if button(ui, icon::CODE, "Shader Material", "New material with its own shader") {
            action = Some(Action::NewShaderMaterial);
        }
        if button(ui, icon::PACKAGE, "Prefab", "New prefab") {
            action = Some(Action::NewPrefab);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, icon::ARROWS_COUNTER_CLOCKWISE, "Rescan the project folder")
                .clicked()
            {
                action = Some(Action::Refresh);
            }
            ui.weak("Files can also be dropped onto the window");
        });
    });
    ui.add_space(4.0);

    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.columns(3, |columns| {
            let ui = &mut columns[0];
            theme::section(ui, "Materials");
            for (index, material) in editor.project.materials.iter().enumerate() {
                let selected = editor.selected_material == Some(index);
                let kind = match material.def {
                    MaterialDef::Custom(_) => icon::CODE,
                    _ => icon::PALETTE,
                };
                let apply = has_mesh.then_some((icon::PAINT_BRUSH, "Apply to the selection"));
                let (row, extra) = entry(ui, selected, kind, &material.name, apply);
                if row {
                    action = Some(Action::SelectMaterial(index));
                }
                if extra {
                    action = Some(Action::ApplyMaterial(index));
                }
            }
            if editor.project.materials.is_empty() {
                ui.weak("No materials yet");
            }

            let ui = &mut columns[1];
            theme::section(ui, "Prefabs");
            for (index, prefab) in editor.project.prefabs.iter().enumerate() {
                let edited = editor.active_prefab == Some(index);
                let label = super::map_label(&prefab.name, prefab.dirty);
                // a prefab cannot contain itself
                let place = (!edited).then_some((icon::PLUS, "Place in the map"));
                let (row, extra) = entry(ui, edited, icon::PACKAGE, &label, place);
                if row {
                    action = Some(Action::EditPrefab(index));
                }
                if extra {
                    action = Some(Action::PlacePrefab(index));
                }
            }
            if editor.project.prefabs.is_empty() {
                ui.weak("No prefabs yet");
            }

            let ui = &mut columns[2];
            theme::section(ui, "Files");
            for file in &editor.project.assets {
                let name = file.strip_prefix("assets/").unwrap_or(file);
                let place = is_model(file).then_some((icon::PLUS, "Place in the map"));
                let (_, extra) = entry(ui, false, file_icon(file), name, place);
                if extra {
                    action = Some(Action::Place(file.clone()));
                }
            }
            if editor.project.assets.is_empty() {
                ui.weak("No files yet");
            }
        });
    });

    match action {
        None => {}
        Some(Action::Import) => editor.import_requested = true,
        Some(Action::Refresh) => editor.project.scan_assets(),
        Some(Action::NewMaterial) => {
            let result = editor.project.add_material(MaterialDef::default());
            created(editor, result);
        }
        Some(Action::NewShaderMaterial) => {
            let result = editor.project.add_shader_material();
            created(editor, result);
        }
        Some(Action::SelectMaterial(index)) => editor.selected_material = Some(index),
        Some(Action::ApplyMaterial(index)) => apply(editor, index),
        Some(Action::Place(file)) => {
            let name = file
                .rsplit('/')
                .next()
                .and_then(|name| name.split('.').next())
                .unwrap_or("model")
                .to_owned();
            let model = ComponentDef::Model(ModelDef {
                source: AssetRef::new(file),
                scene: 0,
            });
            editor.add_entity(&name, None, vec![model]);
            editor.selected_material = None;
        }
        Some(Action::NewPrefab) => match editor.project.add_prefab(Vec::new()) {
            Ok(index) => editor.open_prefab(index),
            Err(error) => editor.status = format!("could not create prefab: {error}"),
        },
        Some(Action::EditPrefab(index)) => editor.open_prefab(index),
        Some(Action::PlacePrefab(index)) => {
            editor.place_prefab(index);
            editor.selected_material = None;
        }
    }
}

fn created(editor: &mut Editor, result: crate::project::Result<usize>) {
    match result {
        Ok(index) => editor.selected_material = Some(index),
        Err(error) => editor.status = format!("could not create material: {error}"),
    }
}

/// Puts the material on every mesh of the selected entity.
fn apply(editor: &mut Editor, index: usize) {
    let path = editor.project.materials[index].path.clone();
    let Some(mut entity) = editor.selection.and_then(|id| editor.entity(id)).cloned() else {
        return;
    };
    for component in &mut entity.components {
        if let ComponentDef::Mesh(mesh) = component {
            mesh.material = Some(path.clone());
        }
    }
    editor.set_entity(entity, false);
}

/// List row with an optional icon button at its right end.
/// Returns whether the row and the button were clicked.
fn entry(
    ui: &mut egui::Ui,
    selected: bool,
    icon: &str,
    text: &str,
    extra: Option<(&str, &str)>,
) -> (bool, bool) {
    let size = egui::vec2(ui.available_width(), theme::CONTROL);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let extra = extra.is_some_and(|(icon, tip)| theme::icon_button(ui, icon, tip).clicked());
        let row = theme::list_row(ui, selected, 0, icon, text).clicked();
        (row, extra)
    })
    .inner
}

fn file_icon(file: &str) -> &'static str {
    use theme::icon;
    let extension = file.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "ktx2" | "hdr" | "exr" => icon::FILE_IMAGE,
        "wesl" | "wgsl" => icon::FILE_CODE,
        _ if is_model(file) => icon::CUBE,
        _ => icon::FILE,
    }
}
