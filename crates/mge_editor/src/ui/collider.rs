//! Panels of the collider workspace.

use bevy::math::Vec3;
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    Algorithm, Axis, BakedGeometry, BoneShape, BonesDef, FitKind, ManualShape, PartRule,
    ShapeOrigin, VhacdDef, VoxelFill,
};

use super::inspector::{choice, drag, euler, fill, grid, readout, row, vec3};
use crate::{
    collider::Picked,
    state::Editor,
    theme::{self, icon},
};

/// Smallest size a hand placed shape can get.
const MIN_SIZE: f32 = 0.001;

fn algorithm_name(algorithm: &Algorithm) -> &'static str {
    match algorithm {
        Algorithm::None => "none",
        Algorithm::ConvexHull => "convex hull",
        Algorithm::Decomposition(_) => "convex decomposition",
        Algorithm::Trimesh => "trimesh",
        Algorithm::Simplified { .. } => "simplified trimesh",
        Algorithm::Voxels { .. } => "voxels",
        Algorithm::Fit(_) => "fit primitive",
        Algorithm::Frozen => "frozen",
        Algorithm::Bones(_) => "follow bones",
    }
}

fn geometry_icon(geometry: &BakedGeometry) -> &'static str {
    match geometry {
        BakedGeometry::Box { .. } => icon::CUBE,
        BakedGeometry::Sphere { .. } => icon::SPHERE,
        BakedGeometry::Capsule { .. } => icon::PILL,
        BakedGeometry::Cylinder { .. } => icon::CYLINDER,
        _ => icon::POLYGON,
    }
}

/// Algorithms a part can be generated with, at defaults that fit a model of `size`.
/// One shape per bone is only offered for parts that bones move.
fn algorithms(size: f32, skinned: bool) -> Vec<(&'static str, Algorithm)> {
    let bones = BonesDef {
        min_size: size * 0.07,
        ..BonesDef::default()
    };
    let mut algorithms = vec![
        ("none", Algorithm::None),
        ("convex hull", Algorithm::ConvexHull),
        (
            "convex decomposition",
            Algorithm::Decomposition(VhacdDef::default()),
        ),
        ("trimesh", Algorithm::Trimesh),
        (
            "simplified trimesh",
            Algorithm::Simplified {
                target_triangles: 500,
                max_error: 0.0,
            },
        ),
        (
            "voxels",
            Algorithm::Voxels {
                voxel_size: (size / 24.0).max(MIN_SIZE),
                fill: VoxelFill::default(),
            },
        ),
        ("fit primitive", Algorithm::Fit(FitKind::default())),
    ];
    if skinned {
        algorithms.push(("follow bones", Algorithm::Bones(bones)));
    }
    algorithms
}

/// Chooses the bone a shape moves with, none lets it stand still.
fn bone_pick(ui: &mut egui::Ui, salt: &str, bone: &mut Option<String>, bones: &[String]) {
    let current = bone.clone();
    egui::ComboBox::from_id_salt(salt)
        .selected_text(current.as_deref().unwrap_or("none"))
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "none").clicked() {
                *bone = None;
            }
            for name in bones {
                let selected = current.as_ref() == Some(name);
                if ui.selectable_label(selected, name).clicked() {
                    *bone = Some(name.clone());
                }
            }
            // a bone of another model, it stays until it is changed
            if let Some(current) = &current
                && !bones.contains(current)
            {
                ui.colored_label(theme::WARN, format!("{current} is not in the model"));
            }
        })
        .response
        .on_hover_text("The shape moves with this bone when the model is animated");
}

fn bone_names(editor: &Editor) -> Vec<String> {
    let mut names: Vec<String> = (editor.collider.bones.iter())
        .map(|bone| bone.name.clone())
        .collect();
    names.sort();
    names
}

/// Shapes that can be placed by hand: icon, name, hint.
const SHAPES: [(&str, &str, &str); 5] = [
    (icon::CUBE, "box", "Add a box"),
    (icon::SPHERE, "sphere", "Add a sphere"),
    (icon::PILL, "capsule", "Add a capsule"),
    (icon::CYLINDER, "cylinder", "Add a cylinder"),
    (icon::POLYGON, "hull", "Add a hull with points to drag"),
];

/// Places shape `kind` of [`SHAPES`] at a size that fits the model.
fn add_shape(editor: &mut Editor, kind: usize) {
    let size = editor
        .collider
        .frame()
        .map_or(1.0, |(_, size)| (size * 0.3).max(MIN_SIZE));
    let geometry = match kind {
        0 => BakedGeometry::Box {
            size: Vec3::splat(size),
        },
        1 => BakedGeometry::Sphere { radius: size * 0.5 },
        2 => BakedGeometry::Capsule {
            radius: size * 0.25,
            height: size,
        },
        3 => BakedGeometry::Cylinder {
            radius: size * 0.25,
            height: size,
        },
        _ => {
            let half = size * 0.5;
            let corners: Vec<Vec3> = (0..8)
                .map(|corner| {
                    let side = |bit: u32| if corner & bit == 0 { -half } else { half };
                    Vec3::new(side(1), side(2), side(4))
                })
                .collect();
            let Ok((points, indices)) = mge_collider::hull(&corners) else {
                return;
            };
            BakedGeometry::Hull { points, indices }
        }
    };
    editor.add_manual_shape(SHAPES[kind].1, geometry);
}

/// What a click or a context menu of the sidebar asked for.
enum Act {
    Show(usize),
    Bake(usize),
    Frame(usize),
    PickPart(usize),
    Enable(usize, bool),
    Solo(usize),
    EnableAll(bool),
    Algorithm(usize, Algorithm),
    SpreadSettings(usize),
    ResetAll,
    ToManual(usize),
    Forget(usize),
    ForgetMissing,
    PickManual(usize),
    AddShape(usize),
    Duplicate(usize),
    Center(usize),
    Upright(usize),
    Delete(usize),
    DeleteAll,
}

/// Files, model parts and hand placed shapes.
pub fn parts(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut act = None;

    theme::section(ui, "Collider files");
    if editor.project.colliders.is_empty() {
        ui.weak("Select a node with a model in the scene and choose \"Edit in Collider tab\".");
        return;
    }
    theme::rows(ui, editor.project.colliders.len(), |ui, index| {
        let doc = &editor.project.colliders[index];
        let selected = editor.collider.open == Some(index);
        let stats = doc.def.stats();
        let detail = if doc.dirty {
            "unsaved".to_string()
        } else {
            format!("{} shapes", stats.shapes)
        };
        let row = theme::list_row_detail(
            ui,
            selected,
            0,
            icon::BOUNDING_BOX,
            doc.path.as_str(),
            &detail,
            false,
        );
        if row.clicked() {
            act = Some(Act::Show(index));
        }
        row.context_menu(|ui| {
            if theme::menu_item_enabled(ui, !selected, icon::BOUNDING_BOX, "Open") {
                act = Some(Act::Show(index));
            }
            if theme::menu_item(ui, icon::PLAY, "Bake Now") {
                act = Some(Act::Bake(index));
            }
            if theme::menu_item(ui, icon::CROSSHAIR, "Frame Model") {
                act = Some(Act::Frame(index));
            }
            ui.separator();
            theme::copy_item(ui, "Copy Path", doc.path.as_str());
            theme::copy_item(ui, "Copy Model Path", doc.def.source.as_str());
        });
    });

    if let Some(doc) = editor.collider_doc() {
        let loaded = editor.collider.loaded();
        let size = editor.collider.frame().map_or(1.0, |(_, size)| size);
        let live = |rule: &PartRule| {
            editor
                .collider
                .parts
                .iter()
                .find(|part| part.key.same_part(&rule.part))
                .map(|part| part.triangles)
        };
        let any_missing = loaded && doc.def.parts.iter().any(|rule| live(rule).is_none());

        let header = theme::section(ui, "Model parts");
        header.context_menu(|ui| {
            if theme::menu_item(ui, icon::CHECKS, "Enable All") {
                act = Some(Act::EnableAll(true));
            }
            if theme::menu_item(ui, icon::PROHIBIT, "Disable All") {
                act = Some(Act::EnableAll(false));
            }
            if theme::menu_item(
                ui,
                icon::ARROW_COUNTER_CLOCKWISE,
                "Reset All to Convex Hull",
            ) {
                act = Some(Act::ResetAll);
            }
            ui.separator();
            if theme::menu_item_enabled(ui, any_missing, icon::TRASH, "Forget Missing Parts") {
                act = Some(Act::ForgetMissing);
            }
        });
        if editor.collider.load_failed {
            ui.colored_label(theme::DANGER, "The model could not be loaded.");
        } else if !loaded {
            ui.weak("Loading the model…");
        }
        theme::rows(ui, doc.def.parts.len(), |ui, index| {
            let rule = &doc.def.parts[index];
            let triangles = live(rule);
            let missing = loaded && triangles.is_none();
            let label = mge_collider::part_label(&rule.part);
            let detail = match triangles {
                _ if missing => "missing".to_string(),
                Some(triangles) => {
                    format!("{triangles} tris · {}", algorithm_name(&rule.algorithm))
                }
                None => algorithm_name(&rule.algorithm).to_string(),
            };
            let origin = ShapeOrigin::Part(index as u32);
            let baked = doc.def.baked.iter().any(|shape| shape.origin == origin);
            let selected = editor.collider.picked == Picked::Part(index);
            let state = if rule.enabled {
                icon::CHECK_SQUARE
            } else {
                icon::SQUARE
            };
            let row = ui
                .push_id(("part", index), |ui| {
                    theme::list_row_detail(ui, selected, 0, state, &label, &detail, !rule.enabled)
                })
                .inner;
            if row.clicked() {
                act = Some(Act::PickPart(index));
            }
            if row.double_clicked() {
                act = Some(Act::Enable(index, !rule.enabled));
            }
            row.context_menu(|ui| {
                let (state, text) = if rule.enabled {
                    (icon::SQUARE, "Disable")
                } else {
                    (icon::CHECK_SQUARE, "Enable")
                };
                if theme::menu_item(ui, state, text) {
                    act = Some(Act::Enable(index, !rule.enabled));
                }
                if theme::menu_item(ui, icon::TARGET, "Solo") {
                    act = Some(Act::Solo(index));
                }
                ui.separator();
                ui.menu_button("Algorithm", |ui| {
                    let skinned = (editor.collider.parts.iter())
                        .find(|part| part.key.same_part(&rule.part))
                        .is_some_and(|part| part.skinned);
                    for (name, algorithm) in algorithms(size, skinned) {
                        let current = algorithm_name(&rule.algorithm) == name;
                        if ui.selectable_label(current, theme::title(name)).clicked() {
                            act = Some(Act::Algorithm(index, algorithm));
                            ui.close();
                        }
                    }
                });
                if theme::menu_item(ui, icon::COPY, "Apply Settings to All Parts") {
                    act = Some(Act::SpreadSettings(index));
                }
                if theme::menu_item(ui, icon::ARROW_COUNTER_CLOCKWISE, "Reset to Convex Hull") {
                    act = Some(Act::Algorithm(index, Algorithm::default()));
                }
                if theme::menu_item_enabled(ui, baked, icon::POLYGON, "Convert to Manual") {
                    act = Some(Act::ToManual(index));
                }
                ui.separator();
                theme::copy_item(ui, "Copy Name", &label);
                if theme::menu_item_enabled(ui, missing, icon::TRASH, "Forget Part") {
                    act = Some(Act::Forget(index));
                }
            });
        });

        let header = theme::section(ui, "Manual shapes");
        let any = !doc.def.manual.is_empty();
        header.context_menu(|ui| {
            for (kind, (icon, _, tip)) in SHAPES.iter().enumerate() {
                if theme::menu_item(ui, icon, tip) {
                    act = Some(Act::AddShape(kind));
                }
            }
            ui.separator();
            if theme::menu_item_enabled(ui, any, icon::TRASH, "Delete All Manual Shapes") {
                act = Some(Act::DeleteAll);
            }
        });
        theme::rows(ui, doc.def.manual.len(), |ui, index| {
            let shape = &doc.def.manual[index];
            let selected = editor.collider.picked == Picked::Manual(index);
            let detail = match &shape.geometry {
                BakedGeometry::Hull { points, .. } => format!("{} points", points.len()),
                BakedGeometry::Trimesh { indices, .. } => format!("{} tris", indices.len()),
                BakedGeometry::Voxels { cells, .. } => format!("{} voxels", cells.len()),
                _ => String::new(),
            };
            let row = ui
                .push_id(("manual", index), |ui| {
                    theme::list_row_detail(
                        ui,
                        selected,
                        0,
                        geometry_icon(&shape.geometry),
                        &shape.name,
                        &detail,
                        false,
                    )
                })
                .inner;
            if row.clicked() {
                act = Some(Act::PickManual(index));
            }
            row.context_menu(|ui| {
                if theme::menu_item(ui, icon::COPY, "Duplicate") {
                    act = Some(Act::Duplicate(index));
                }
                if theme::menu_item(ui, icon::CROSSHAIR, "Center on Model") {
                    act = Some(Act::Center(index));
                }
                if theme::menu_item(ui, icon::ARROW_COUNTER_CLOCKWISE, "Reset Rotation") {
                    act = Some(Act::Upright(index));
                }
                ui.separator();
                theme::copy_item(ui, "Copy Name", &shape.name);
                if theme::menu_item(ui, icon::TRASH, "Delete") {
                    act = Some(Act::Delete(index));
                }
            });
        });
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            for (kind, (icon, _, tip)) in SHAPES.iter().enumerate() {
                if theme::icon_button(ui, icon, tip).clicked() {
                    act = Some(Act::AddShape(kind));
                }
            }
        });
    }

    if let Some(act) = act {
        apply(editor, act);
    }
}

fn apply(editor: &mut Editor, act: Act) {
    let center = editor.collider.frame().map_or(Vec3::ZERO, |frame| frame.0);
    let live: Vec<_> = editor
        .collider
        .parts
        .iter()
        .map(|part| part.key.clone())
        .collect();
    // part numbers of baked shapes are off once a rule is gone, the next bake brings them back
    let forget = |editor: &mut Editor, keep: &dyn Fn(usize, &PartRule) -> bool| {
        editor.edit_collider(false, |def| {
            let mut index = 0;
            def.parts.retain(|rule| {
                index += 1;
                keep(index - 1, rule)
            });
            def.baked
                .retain(|shape| !matches!(shape.origin, ShapeOrigin::Part(_)));
        });
        if let Some(doc) = editor.collider_doc_mut() {
            doc.rewire();
        }
        editor.collider.picked = Picked::None;
    };
    match act {
        Act::Show(index) => editor.show_collider(index),
        Act::Bake(index) => {
            editor.show_collider(index);
            editor.bake_collider();
        }
        Act::Frame(index) => {
            editor.show_collider(index);
            editor.focus_requested = true;
        }
        Act::PickPart(index) => {
            editor.collider.picked = Picked::Part(index);
            editor.collider.vertex = None;
        }
        Act::Enable(index, enabled) => {
            editor.edit_collider(false, |def| def.parts[index].enabled = enabled);
        }
        Act::Solo(index) => editor.edit_collider(false, |def| {
            for (other, rule) in def.parts.iter_mut().enumerate() {
                rule.enabled = other == index;
            }
        }),
        Act::EnableAll(enabled) => editor.edit_collider(false, |def| {
            for rule in &mut def.parts {
                rule.enabled = enabled;
            }
        }),
        Act::Algorithm(index, algorithm) => {
            editor.edit_collider(false, |def| def.parts[index].algorithm = algorithm);
        }
        Act::SpreadSettings(index) => editor.edit_collider(false, |def| {
            let algorithm = def.parts[index].algorithm.clone();
            let bone = def.parts[index].bone.clone();
            for rule in &mut def.parts {
                rule.algorithm = algorithm.clone();
                rule.bone = bone.clone();
            }
        }),
        Act::ResetAll => editor.edit_collider(false, |def| {
            for rule in &mut def.parts {
                rule.enabled = true;
                rule.algorithm = Algorithm::default();
                rule.bone = None;
            }
        }),
        Act::ToManual(index) => editor.convert_to_manual(index),
        Act::Forget(index) => forget(editor, &|other, _| other != index),
        Act::ForgetMissing => forget(editor, &|_, rule| {
            live.iter().any(|key| key.same_part(&rule.part))
        }),
        Act::PickManual(index) => {
            editor.collider.picked = Picked::Manual(index);
            editor.collider.vertex = None;
        }
        Act::AddShape(kind) => add_shape(editor, kind),
        Act::Duplicate(index) => editor.duplicate_manual_shape(index),
        Act::Center(index) => {
            editor.edit_collider(false, |def| def.manual[index].pose.translation = center);
        }
        Act::Upright(index) => editor.edit_collider(false, |def| {
            def.manual[index].pose.rotation = bevy::math::Quat::IDENTITY;
        }),
        Act::Delete(index) => editor.remove_manual_shape(index),
        Act::DeleteAll => {
            editor.edit_collider(false, |def| def.manual.clear());
            editor.collider.picked = Picked::None;
            editor.collider.vertex = None;
        }
    }
}

/// Baking, the selected part or shape and what came out.
pub fn settings(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.collider_doc().is_none() {
        ui.weak("No collider file is open.");
        return;
    }

    theme::fold(
        ui,
        "collider bake",
        "Bake",
        |_| {},
        |ui| {
            if editor.collider.model_changed {
                ui.colored_label(
                    theme::WARN,
                    "The model changed since the last bake, bake again.",
                );
            }
            ui.horizontal_wrapped(|ui| {
                if theme::primary_button(ui, icon::PLAY, "Bake").clicked() {
                    editor.bake_collider();
                }
                theme::labeled_switch(ui, &mut editor.collider.auto_bake, "auto bake");
                if editor.collider.baking() {
                    ui.spinner();
                    ui.weak("computing…");
                }
            });
            ui.horizontal_wrapped(|ui| {
                theme::labeled_switch(ui, &mut editor.collider.show_model, "show model");
                theme::labeled_switch(ui, &mut editor.collider.on_top, "shapes on top");
            });
        },
    );

    match editor.collider.picked {
        Picked::Part(index) => {
            let label = editor
                .collider_doc()
                .and_then(|doc| doc.def.parts.get(index))
                .map(|rule| mge_collider::part_label(&rule.part))
                .unwrap_or_default();
            theme::fold(
                ui,
                "collider part",
                &label,
                |_| {},
                |ui| {
                    part_settings(ui, editor, index);
                },
            );
        }
        Picked::Manual(index) => {
            theme::fold(
                ui,
                "collider manual",
                "Manual shape",
                |_| {},
                |ui| {
                    manual_settings(ui, editor, index);
                },
            );
        }
        Picked::None => {
            theme::fold(
                ui,
                "collider selection",
                "Selection",
                |_| {},
                |ui| {
                    ui.weak("Click a part of the model or a shape.");
                },
            );
        }
    }

    let Some(doc) = editor.collider_doc() else {
        return;
    };
    let stats = doc.def.stats();
    let source: usize = editor
        .collider
        .parts
        .iter()
        .map(|part| part.triangles)
        .sum();
    let lines = [
        ("model triangles", source),
        ("shapes", stats.shapes),
        ("primitives", stats.primitives),
        ("hulls", stats.hulls),
        ("vertices", stats.vertices),
        ("triangles", stats.triangles),
        ("voxels", stats.voxels),
    ];
    let header = theme::fold(
        ui,
        "collider result",
        "Result",
        |_| {},
        |ui| {
            grid(ui, "collider stats", |ui| {
                for (label, value) in lines {
                    row(ui, label, |ui| readout(ui, value.to_string()));
                }
            });
            for warning in &doc.warnings {
                ui.colored_label(theme::WARN, warning)
                    .context_menu(|ui| theme::copy_item(ui, "Copy Warning", warning));
            }
        },
    );
    header.context_menu(|ui| {
        let text: Vec<String> = lines
            .iter()
            .map(|(label, value)| format!("{label}: {value}"))
            .collect();
        theme::copy_item(ui, "Copy Stats", &text.join("\n"));
    });
}

fn part_settings(ui: &mut egui::Ui, editor: &mut Editor, index: usize) {
    let Some(before) = editor
        .collider_doc()
        .and_then(|doc| doc.def.parts.get(index))
        .cloned()
    else {
        return;
    };
    let size = editor.collider.frame().map_or(1.0, |(_, size)| size);
    let origin = ShapeOrigin::Part(index as u32);
    let shapes = editor.collider_doc().map_or(0, |doc| {
        doc.def
            .baked
            .iter()
            .filter(|shape| shape.origin == origin)
            .count()
    });
    let mut rule = before.clone();
    let skinned = (editor.collider.parts.iter())
        .find(|part| part.key.same_part(&before.part))
        .is_some_and(|part| part.skinned);
    let bones = bone_names(editor);

    grid(ui, "part", |ui| {
        row(ui, "enabled", |ui| {
            theme::switch(ui, &mut rule.enabled);
        });
        row(ui, "algorithm", |ui| {
            choice(
                ui,
                algorithm_name(&rule.algorithm),
                &mut rule.algorithm,
                || algorithms(size, skinned),
            );
        });
        let generated = !matches!(
            rule.algorithm,
            Algorithm::None | Algorithm::Frozen | Algorithm::Bones(_)
        );
        if generated && (!bones.is_empty() || rule.bone.is_some()) {
            row(ui, "bone", |ui| {
                bone_pick(ui, "part bone", &mut rule.bone, &bones)
            });
        }
        match &mut rule.algorithm {
            Algorithm::Decomposition(vhacd) => {
                row(ui, "max hulls", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.max_hulls, 1..=64));
                });
                row(ui, "resolution", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.resolution, 8..=256));
                });
                row(ui, "concavity", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.concavity, 0.0..=0.2).logarithmic(true));
                });
                row(ui, "symmetry bias", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.alpha, 0.0..=1.0));
                });
                row(ui, "axis bias", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.beta, 0.0..=1.0));
                });
                row(ui, "plane downsampling", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.plane_downsampling, 1..=16));
                });
                row(ui, "hull downsampling", |ui| {
                    ui.add(theme::Slider::new(&mut vhacd.hull_downsampling, 1..=16));
                });
                row(ui, "fill", |ui| fill_ui(ui, &mut vhacd.fill));
            }
            Algorithm::Simplified {
                target_triangles,
                max_error,
            } => {
                row(ui, "target triangles", |ui| {
                    fill(ui, DragValue::new(target_triangles).speed(5.0))
                        .on_hover_text("0 keeps every triangle the error allows");
                });
                row(ui, "max error", |ui| {
                    drag(ui, max_error, f64::from(size) * 0.001, 0.0);
                });
            }
            Algorithm::Voxels { voxel_size, fill } => {
                row(ui, "voxel size", |ui| {
                    drag(ui, voxel_size, f64::from(size) * 0.001, MIN_SIZE);
                });
                row(ui, "fill", |ui| fill_ui(ui, fill));
            }
            Algorithm::Fit(kind) => {
                let current = match kind {
                    FitKind::Aabb => "box (axis aligned)",
                    FitKind::Obb => "box (oriented)",
                    FitKind::Sphere => "sphere",
                    FitKind::Capsule { .. } => "capsule",
                    FitKind::Cylinder { .. } => "cylinder",
                };
                row(ui, "primitive", |ui| {
                    choice(ui, current, kind, || {
                        vec![
                            ("box (axis aligned)", FitKind::Aabb),
                            ("box (oriented)", FitKind::Obb),
                            ("sphere", FitKind::Sphere),
                            ("capsule", FitKind::Capsule { axis: None }),
                            ("cylinder", FitKind::Cylinder { axis: None }),
                        ]
                    });
                });
                if let FitKind::Capsule { axis } | FitKind::Cylinder { axis } = kind {
                    let current = match axis {
                        None => "longest",
                        Some(Axis::X) => "x",
                        Some(Axis::Y) => "y",
                        Some(Axis::Z) => "z",
                    };
                    row(ui, "axis", |ui| {
                        choice(ui, current, axis, || {
                            vec![
                                ("longest", None),
                                ("x", Some(Axis::X)),
                                ("y", Some(Axis::Y)),
                                ("z", Some(Axis::Z)),
                            ]
                        });
                    });
                }
            }
            Algorithm::Bones(bones) => {
                let current = match bones.shape {
                    BoneShape::Capsule => "capsule",
                    BoneShape::Box => "box (oriented)",
                    BoneShape::Hull => "convex hull",
                };
                row(ui, "shape", |ui| {
                    choice(ui, current, &mut bones.shape, || {
                        vec![
                            ("capsule", BoneShape::Capsule),
                            ("box (oriented)", BoneShape::Box),
                            ("convex hull", BoneShape::Hull),
                        ]
                    });
                });
                row(ui, "smallest piece", |ui| {
                    drag(ui, &mut bones.min_size, f64::from(size) * 0.002, 0.0);
                    ui.response().on_hover_text(
                        "What a bone moves joins the bone above when it is smaller, like fingers",
                    );
                });
            }
            Algorithm::None | Algorithm::ConvexHull | Algorithm::Trimesh | Algorithm::Frozen => {}
        }
    });
    if rule != before {
        editor.edit_collider(true, |def| def.parts[index] = rule);
    }

    ui.add_space(4.0);
    ui.add_enabled_ui(shapes > 0, |ui| {
        let button = ui
            .button("Convert to manual")
            .on_hover_text("Keeps the shapes as they are so they can be moved and their points dragged. The part is not generated anymore.");
        if button.clicked() {
            editor.convert_to_manual(index);
        }
    });
}

fn fill_ui(ui: &mut egui::Ui, fill: &mut VoxelFill) {
    let current = match fill {
        VoxelFill::Surface => "surface",
        VoxelFill::Solid => "solid",
    };
    choice(ui, current, fill, || {
        vec![("surface", VoxelFill::Surface), ("solid", VoxelFill::Solid)]
    });
}

fn manual_settings(ui: &mut egui::Ui, editor: &mut Editor, index: usize) {
    let Some(before) = editor
        .collider_doc()
        .and_then(|doc| doc.def.manual.get(index))
        .cloned()
    else {
        return;
    };
    let mut shape: ManualShape = before.clone();
    let mut vertex = editor.collider.vertex;
    let bones = bone_names(editor);
    let speed = f64::from(editor.collider.frame().map_or(1.0, |(_, size)| size)) * 0.002;

    grid(ui, "manual shape", |ui| {
        row(ui, "name", |ui| {
            ui.text_edit_singleline(&mut shape.name);
        });
        row(ui, "position", |ui| {
            vec3(ui, &mut shape.pose.translation, speed);
        });
        row(ui, "rotation", |ui| euler(ui, &mut shape.pose.rotation));
        if !bones.is_empty() || shape.bone.is_some() {
            row(ui, "bone", |ui| {
                bone_pick(ui, "manual bone", &mut shape.bone, &bones)
            });
        }
        match &mut shape.geometry {
            BakedGeometry::Box { size } => {
                row(ui, "size", |ui| vec3(ui, size, speed));
                *size = size.max(Vec3::splat(MIN_SIZE));
            }
            BakedGeometry::Sphere { radius } => {
                row(ui, "radius", |ui| drag(ui, radius, speed, MIN_SIZE));
            }
            BakedGeometry::Capsule { radius, height }
            | BakedGeometry::Cylinder { radius, height } => {
                row(ui, "radius", |ui| drag(ui, radius, speed, MIN_SIZE));
                row(ui, "height", |ui| drag(ui, height, speed, MIN_SIZE));
            }
            BakedGeometry::Hull { points, indices } => {
                row(ui, "points", |ui| {
                    ui.label(points.len().to_string());
                });
                if let Some(selected) = vertex
                    && let Some(point) = points.get(selected).copied()
                {
                    let mut moved = point;
                    row(ui, "point", |ui| vec3(ui, &mut moved, speed));
                    if moved != point {
                        let mut next = points.clone();
                        next[selected] = moved;
                        // the hull is built again, the point may get another number
                        if let Some((hull, faces)) = mge_collider::rehull(&next) {
                            vertex = hull.iter().position(|point| point.distance(moved) < 1e-5);
                            *points = hull;
                            *indices = faces;
                        }
                    }
                }
            }
            BakedGeometry::Trimesh { vertices, indices } => {
                row(ui, "triangles", |ui| {
                    ui.label(format!("{} ({} vertices)", indices.len(), vertices.len()));
                });
            }
            BakedGeometry::Voxels { cells, .. } => {
                row(ui, "voxels", |ui| {
                    ui.label(cells.len().to_string());
                });
            }
        }
    });
    if shape != before {
        editor.edit_collider(true, |def| def.manual[index] = shape);
        editor.collider.vertex = vertex;
    }

    if matches!(before.geometry, BakedGeometry::Hull { .. }) {
        match editor.collider.vertex {
            Some(point) => {
                if ui.button("Delete point").clicked() {
                    editor.remove_hull_point(index, point);
                }
            }
            None => {
                ui.weak("Click a point of the hull to drag it.");
            }
        }
    }
    ui.add_space(4.0);
    if theme::danger_button(ui, icon::TRASH, "Delete shape").clicked() {
        editor.remove_manual_shape(index);
    }
}
