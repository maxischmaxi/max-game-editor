//! Asset browser: materials, prefabs and imported files of the project.

use bevy_egui::egui;
use mge_format::{AssetRef, ComponentDef, MaterialDef, ModelDef};

use super::inspector::is_model;
use crate::{
    state::{Doomed, Editor, ImportPick, RenameTarget},
    theme,
};

enum Action {
    Import(ImportPick),
    Refresh,
    NewMaterial,
    NewShaderMaterial,
    SelectMaterial(usize),
    ApplyMaterial(usize),
    Place(String),
    NewPrefab,
    EditPrefab(usize),
    PlacePrefab(usize),
    Delete(Doomed),
    DuplicateMaterial(usize),
    Rename(RenameTarget),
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
        if button(ui, icon::DOWNLOAD_SIMPLE, "Import", "Pick files to import") {
            action = Some(Action::Import(ImportPick::Files));
        }
        if button(
            ui,
            icon::FOLDER_OPEN,
            "Import Folder",
            "Import everything inside a folder",
        ) {
            action = Some(Action::Import(ImportPick::Folder));
        }
        theme::divider(ui);
        if button(ui, icon::PALETTE, "Material", "New material") {
            action = Some(Action::NewMaterial);
        }
        if button(
            ui,
            icon::CODE,
            "Shader Material",
            "New material with its own shader",
        ) {
            action = Some(Action::NewShaderMaterial);
        }
        if button(ui, icon::PACKAGE, "Prefab", "New prefab") {
            action = Some(Action::NewPrefab);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(
                ui,
                icon::ARROWS_COUNTER_CLOCKWISE,
                "Rescan the project folder",
            )
            .clicked()
            {
                action = Some(Action::Refresh);
            }
            ui.weak("Files can also be dropped onto the window");
        });
    });
    ui.add_space(4.0);

    let mut rename = editor.rename.take();
    let mut renamed = None;
    let root = &editor.project.root;
    // registered first, so the rows stay on top of it
    let background = ui.interact(
        ui.available_rect_before_wrap(),
        ui.id().with("background"),
        egui::Sense::click(),
    );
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
                let here = |target: &RenameTarget| *target == RenameTarget::Material(index);
                if super::rename_field(ui, &mut rename, here, 0, &mut renamed) {
                    continue;
                }
                let apply = has_mesh.then_some((icon::PAINT_BRUSH, "Apply to the selection"));
                let (row, extra, delete) = entry(ui, selected, kind, &material.name, apply);
                if row.clicked() {
                    action = Some(Action::SelectMaterial(index));
                }
                if extra {
                    action = Some(Action::ApplyMaterial(index));
                }
                if delete {
                    action = Some(Action::Delete(Doomed::Material(index)));
                }
                row.context_menu(|ui| {
                    if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Edit") {
                        action = Some(Action::SelectMaterial(index));
                    }
                    if theme::menu_item_enabled(
                        ui,
                        has_mesh,
                        icon::PAINT_BRUSH,
                        "Apply to Selection",
                    ) {
                        action = Some(Action::ApplyMaterial(index));
                    }
                    if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
                        action = Some(Action::Rename(RenameTarget::Material(index)));
                    }
                    if theme::menu_item(ui, icon::COPY, "Duplicate") {
                        action = Some(Action::DuplicateMaterial(index));
                    }
                    theme::copy_item(ui, "Copy Name", &material.name);
                    theme::copy_item(ui, "Copy Path", &full_path(root, material.path.as_str()));
                    ui.separator();
                    if theme::menu_item(ui, icon::TRASH, "Delete") {
                        action = Some(Action::Delete(Doomed::Material(index)));
                    }
                });
            }
            if editor.project.materials.is_empty() {
                ui.weak("No materials yet");
            }

            let ui = &mut columns[1];
            theme::section(ui, "Prefabs");
            for (index, prefab) in editor.project.prefabs.iter().enumerate() {
                let here = |target: &RenameTarget| *target == RenameTarget::Prefab(index);
                if super::rename_field(ui, &mut rename, here, 0, &mut renamed) {
                    continue;
                }
                let edited = editor.active_prefab == Some(index);
                let label = super::map_label(&prefab.name, prefab.dirty);
                // a prefab cannot contain itself
                let place = (!edited).then_some((icon::PLUS, "Place in the map"));
                let (row, extra, delete) = entry(ui, edited, icon::PACKAGE, &label, place);
                if row.clicked() {
                    action = Some(Action::EditPrefab(index));
                }
                if extra {
                    action = Some(Action::PlacePrefab(index));
                }
                if delete {
                    action = Some(Action::Delete(Doomed::Prefab(index)));
                }
                row.context_menu(|ui| {
                    if theme::menu_item_enabled(ui, !edited, icon::PENCIL_SIMPLE, "Edit") {
                        action = Some(Action::EditPrefab(index));
                    }
                    if theme::menu_item_enabled(ui, !edited, icon::PLUS, "Place in Map") {
                        action = Some(Action::PlacePrefab(index));
                    }
                    if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
                        action = Some(Action::Rename(RenameTarget::Prefab(index)));
                    }
                    theme::copy_item(ui, "Copy Name", &prefab.name);
                    theme::copy_item(ui, "Copy Path", &full_path(root, prefab.path.as_str()));
                    ui.separator();
                    if theme::menu_item_enabled(ui, !edited, icon::TRASH, "Delete") {
                        action = Some(Action::Delete(Doomed::Prefab(index)));
                    }
                });
            }
            if editor.project.prefabs.is_empty() {
                ui.weak("No prefabs yet");
            }

            let ui = &mut columns[2];
            theme::section(ui, "Files");
            for file in &editor.project.assets {
                let here =
                    |target: &RenameTarget| matches!(target, RenameTarget::File(f) if f == file);
                if super::rename_field(ui, &mut rename, here, 0, &mut renamed) {
                    continue;
                }
                let name = file.strip_prefix("assets/").unwrap_or(file);
                let place = is_model(file).then_some((icon::PLUS, "Place in the map"));
                let (row, extra, delete) = entry(ui, false, file_icon(file), name, place);
                if extra {
                    action = Some(Action::Place(file.clone()));
                }
                if delete {
                    action = Some(Action::Delete(Doomed::File(file.clone())));
                }
                row.context_menu(|ui| {
                    if is_model(file) && theme::menu_item(ui, icon::PLUS, "Place in Map") {
                        action = Some(Action::Place(file.clone()));
                    }
                    if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
                        action = Some(Action::Rename(RenameTarget::File(file.clone())));
                    }
                    // the form references in materials and shaders use
                    theme::copy_item(ui, "Copy Project Path", file);
                    theme::copy_item(ui, "Copy Path", &full_path(root, file));
                    ui.separator();
                    if theme::menu_item(ui, icon::TRASH, "Delete") {
                        action = Some(Action::Delete(Doomed::File(file.clone())));
                    }
                });
            }
            if editor.project.assets.is_empty() {
                ui.weak("No files yet");
            }
        });
    });
    background.context_menu(|ui| {
        if theme::menu_item(ui, icon::DOWNLOAD_SIMPLE, "Import Files") {
            action = Some(Action::Import(ImportPick::Files));
        }
        if theme::menu_item(ui, icon::FOLDER_OPEN, "Import Folder") {
            action = Some(Action::Import(ImportPick::Folder));
        }
        ui.separator();
        if theme::menu_item(ui, icon::PALETTE, "New Material") {
            action = Some(Action::NewMaterial);
        }
        if theme::menu_item(ui, icon::CODE, "New Shader Material") {
            action = Some(Action::NewShaderMaterial);
        }
        if theme::menu_item(ui, icon::PACKAGE, "New Prefab") {
            action = Some(Action::NewPrefab);
        }
        ui.separator();
        if theme::menu_item(ui, icon::ARROWS_COUNTER_CLOCKWISE, "Rescan Folder") {
            action = Some(Action::Refresh);
        }
        theme::copy_item(ui, "Copy Project Path", &root.display().to_string());
    });

    editor.rename = rename;
    if let Some(keep) = renamed {
        editor.finish_rename(keep);
    }

    match action {
        None => {}
        Some(Action::Rename(target)) => editor.start_rename(target),
        Some(Action::Delete(doomed)) => editor.confirm = Some(doomed),
        Some(Action::DuplicateMaterial(index)) => editor.duplicate_material(index),
        Some(Action::Import(pick)) => editor.import_requested = Some(pick),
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
/// Returns the row and whether the button and the trash button were clicked.
fn entry(
    ui: &mut egui::Ui,
    selected: bool,
    icon: &str,
    text: &str,
    extra: Option<(&str, &str)>,
) -> (egui::Response, bool, bool) {
    let size = egui::vec2(ui.available_width(), theme::CONTROL);
    // rows scrolled out of view only take their space
    if !ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, size)) {
        let (_, row) = ui.allocate_exact_size(size, egui::Sense::hover());
        return (row, false, false);
    }
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let delete = theme::icon_button(ui, theme::icon::TRASH, "Delete").clicked();
        let extra = extra.is_some_and(|(icon, tip)| theme::icon_button(ui, icon, tip).clicked());
        let row = theme::list_row(ui, selected, 0, icon, text);
        (row, extra, delete)
    })
    .inner
}

fn file_icon(file: &str) -> &'static str {
    use theme::icon;
    let extension = file
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "ktx2" | "hdr" | "exr" => icon::FILE_IMAGE,
        "wesl" | "wgsl" => icon::FILE_CODE,
        _ if is_model(file) => icon::CUBE,
        _ => icon::FILE,
    }
}

fn full_path(root: &std::path::Path, relative: &str) -> String {
    root.join(relative).display().to_string()
}
