use bevy_egui::egui::{self, Slider};
use mge_format::{AssetRef, LodAssetDef, LodLevelDef, LodSource, SimplifyDef};

use super::inspector::{drag, fill, grid, pick_required, readout, row};
use crate::{
    state::Editor,
    theme::{self, icon},
};

/// Smallest gap between the switch distances of two levels.
const GAP: f32 = 0.1;

pub fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.lod_doc() else {
        return;
    };
    let name = doc.def.source.as_str().to_owned();
    let shown = shown_level(editor);
    ui.label(theme::with_icon(icon::STACK, &name, theme::TEXT_STRONG));
    let text = format!(
        "{:.1} m away · {}",
        editor.lod_distance(),
        level_name(shown)
    );
    ui.label(egui::RichText::new(text).color(theme::TEXT_WEAK));
}

/// Level the model on the stage is drawn at, `None` when it is hidden.
fn shown_level(editor: &Editor) -> Option<u8> {
    match editor.lod.pinned {
        Some(pinned) => Some(pinned),
        None => editor.lod_doc()?.def.level_at(editor.lod_distance()),
    }
}

fn level_name(level: Option<u8>) -> String {
    match level {
        Some(0) => "original".to_owned(),
        Some(level) => format!("level {level}"),
        None => "hidden".to_owned(),
    }
}

fn triangles(count: usize, of: usize) -> String {
    match of {
        0 => format!("{count} tris"),
        of => format!("{count} tris · {:.0} %", count as f32 / of as f32 * 100.0),
    }
}

enum Act {
    Show(usize),
    Pick(Option<usize>),
    Add,
    Remove(usize),
    Distances,
}

pub fn levels(ui: &mut egui::Ui, editor: &mut Editor) {
    let mut act = None;

    theme::section(ui, "Models");
    if editor.project.lods.is_empty() {
        ui.weak("Add a \"level of detail\" component to a node with a model and choose \"Edit in LOD tab\".");
        return;
    }
    theme::rows(ui, editor.project.lods.len(), |ui, index| {
        let doc = &editor.project.lods[index];
        let detail = match doc.def.levels.len() {
            1 => "1 level".to_owned(),
            count => format!("{count} levels"),
        };
        let selected = editor.lod.open == Some(index);
        let text = doc.def.source.as_str();
        let row = ui
            .push_id(("lod file", index), |ui| {
                theme::list_row_detail(ui, selected, 0, icon::STACK, text, &detail, false)
            })
            .inner;
        if row.clicked() {
            act = Some(Act::Show(index));
        }
    });

    let Some(doc) = editor.lod_doc() else {
        apply(editor, act);
        return;
    };
    theme::section(ui, "Levels");
    let shown = shown_level(editor);
    let total = editor.lod.triangles;
    let original = match editor.lod.loaded() {
        true => triangles(total, 0),
        false => String::new(),
    };
    let row = ui
        .push_id("lod original", |ui| {
            let text = if shown == Some(0) {
                "original  ●"
            } else {
                "original"
            };
            theme::list_row_detail(
                ui,
                editor.lod.picked.is_none(),
                0,
                icon::CUBE,
                text,
                &original,
                false,
            )
        })
        .inner;
    if row.clicked() {
        act = Some(Act::Pick(None));
    }
    for (index, level) in doc.def.levels.iter().enumerate() {
        let made = match &level.source {
            LodSource::Auto(_) => match doc.triangles(index) {
                Some(count) if doc.stale.is_none() => triangles(count, total),
                _ => "…".to_owned(),
            },
            LodSource::Model { source, .. } => {
                source.as_str().rsplit('/').next().unwrap_or("").to_owned()
            }
        };
        let detail = format!("{made} · {:.0} m", level.distance);
        let mark = if shown == Some(index as u8 + 1) {
            "  ●"
        } else {
            ""
        };
        let text = format!("level {}{mark}", index + 1);
        let row = ui
            .push_id(("lod level", index), |ui| {
                theme::list_row_detail(
                    ui,
                    editor.lod.picked == Some(index),
                    0,
                    icon::TRIANGLE,
                    &text,
                    &detail,
                    false,
                )
            })
            .inner;
        if row.clicked() {
            act = Some(Act::Pick(Some(index)));
        }
        row.context_menu(|ui| {
            if theme::menu_item(ui, icon::TRASH, "Remove Level") {
                act = Some(Act::Remove(index));
                ui.close();
            }
        });
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if theme::primary_button(ui, icon::PLUS, "Add Level").clicked() {
            act = Some(Act::Add);
        }
        if ui
            .button("Auto Distances")
            .on_hover_text("Spreads the switch distances by the size of the model")
            .clicked()
        {
            act = Some(Act::Distances);
        }
    });
    apply(editor, act);
}

fn apply(editor: &mut Editor, act: Option<Act>) {
    let radius = editor.lod.radius;
    match act {
        Some(Act::Show(index)) => editor.show_lod_doc(index),
        Some(Act::Pick(picked)) => editor.lod.picked = picked,
        Some(Act::Add) => {
            editor.edit_lod(false, |def| {
                // each new level halves the one before and sits twice as far away
                let (ratio, distance) = match def.levels.last() {
                    Some(last) => {
                        let ratio = match &last.source {
                            LodSource::Auto(rule) => rule.ratio * 0.5,
                            LodSource::Model { .. } => 0.25,
                        };
                        (ratio, last.distance * 2.0)
                    }
                    None => (0.5, mge_lod::auto_distances(radius, 1)[0]),
                };
                def.levels.push(LodLevelDef {
                    distance,
                    source: LodSource::Auto(SimplifyDef {
                        ratio: ratio.max(0.01),
                        ..Default::default()
                    }),
                });
            });
            let count = editor.lod_doc().map_or(0, |doc| doc.def.levels.len());
            editor.lod.picked = count.checked_sub(1);
        }
        Some(Act::Remove(index)) => {
            editor.edit_lod(false, |def| {
                if index < def.levels.len() {
                    def.levels.remove(index);
                }
            });
            editor.lod.picked = None;
        }
        Some(Act::Distances) => editor.edit_lod(false, |def| {
            let distances = mge_lod::auto_distances(radius, def.levels.len());
            for (level, distance) in def.levels.iter_mut().zip(distances) {
                level.distance = distance;
            }
        }),
        None => {}
    }
}

/// Keeps every level further away than the one before.
fn order(def: &mut LodAssetDef) {
    let mut least = GAP;
    for level in &mut def.levels {
        level.distance = level.distance.max(least);
        least = level.distance + GAP;
    }
    if def.cull_distance > 0.0 {
        def.cull_distance = def.cull_distance.max(least);
    }
}

pub fn settings(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.lod_doc() else {
        ui.weak("No model is open.");
        return;
    };
    let before = doc.def.clone();
    let stale = doc.stale.is_some();
    let mut def = before.clone();
    let models: Vec<String> = editor.project.kinds.models.clone();
    let models: Vec<&str> = models.iter().map(String::as_str).collect();

    if editor.lod.load_failed {
        ui.colored_label(theme::DANGER, "The model could not be loaded.");
    } else if !editor.lod.loaded() {
        ui.weak("Loading the model…");
    }

    theme::fold(
        ui,
        "lod preview",
        "Preview",
        |_| {},
        |ui| {
            grid(ui, "lod preview", |ui| {
                row(ui, "show", |ui| {
                    let current = match editor.lod.pinned {
                        None => "by distance".to_owned(),
                        pinned => level_name(pinned),
                    };
                    egui::ComboBox::from_id_salt("lod pinned")
                        .selected_text(current)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut editor.lod.pinned, None, "by distance");
                            for level in 0..=def.levels.len() as u8 {
                                let name = level_name(Some(level));
                                ui.selectable_value(&mut editor.lod.pinned, Some(level), name);
                            }
                        });
                });
                row(ui, "distance", |ui| {
                    readout(ui, format!("{:.1} m", editor.lod_distance()));
                });
                row(ui, "drawn", |ui| {
                    readout(ui, level_name(shown_level(editor)))
                });
            });
            ui.weak("Zoom out to watch the levels change.");
        },
    );

    theme::fold(
        ui,
        "lod generate",
        "Generate",
        |_| {},
        |ui| {
            ui.horizontal_wrapped(|ui| {
                if theme::primary_button(ui, icon::PLAY, "Generate").clicked() {
                    editor.lod.generate_requested = true;
                }
                ui.checkbox(&mut editor.lod.auto_generate, "automatically");
                if editor.lod.generating() {
                    ui.spinner();
                    ui.weak("generating…");
                } else if stale {
                    ui.colored_label(theme::WARN, "out of date");
                }
            });
        },
    );

    theme::fold(
        ui,
        "lod transition",
        "Transition",
        |_| {},
        |ui| {
            grid(ui, "lod transition", |ui| {
                row(ui, "crossfade", |ui| {
                    ui.checkbox(&mut def.crossfade.enabled, "")
                        .on_hover_text("Fades between two levels instead of switching at once");
                });
                if def.crossfade.enabled {
                    row(ui, "width", |ui| {
                        let mut percent = def.crossfade.width * 100.0;
                        fill(ui, Slider::new(&mut percent, 1.0..=50.0).suffix(" %"))
                            .on_hover_text("Length of the fade, as a share of the switch distance");
                        def.crossfade.width = percent / 100.0;
                    });
                }
                row(ui, "hide far away", |ui| {
                    let mut on = def.cull_distance > 0.0;
                    if ui
                        .checkbox(&mut on, "")
                        .on_hover_text("Stops drawing the model beyond a distance")
                        .changed()
                    {
                        let last = def.levels.last().map_or(50.0, |level| level.distance);
                        def.cull_distance = if on { last * 2.0 } else { 0.0 };
                    }
                });
                if def.cull_distance > 0.0 {
                    row(ui, "hidden from", |ui| {
                        drag(ui, &mut def.cull_distance, 0.5, GAP)
                    });
                }
            });
        },
    );

    let picked = editor
        .lod
        .picked
        .filter(|picked| *picked < def.levels.len());
    match picked {
        Some(index) => {
            let title = format!("Level {}", index + 1);
            theme::fold(
                ui,
                "lod level",
                &title,
                |_| {},
                |ui| level_ui(ui, &mut def.levels[index], &before.source, &models),
            );
        }
        None => {
            ui.add_space(6.0);
            ui.weak("The original is drawn up close. Pick a level in the list to change it.");
        }
    }

    if def != before {
        order(&mut def);
        // a change of the list is its own step, a dragged value joins the ones before
        let coalesce = def.levels.len() == before.levels.len();
        editor.edit_lod(coalesce, |target| *target = def);
    }
}

fn level_ui(ui: &mut egui::Ui, level: &mut LodLevelDef, model: &AssetRef, models: &[&str]) {
    grid(ui, "lod level", |ui| {
        row(ui, "from", |ui| drag(ui, &mut level.distance, 0.5, GAP));
        row(ui, "mesh", |ui| {
            let generated = matches!(level.source, LodSource::Auto(_));
            let current = if generated { "generated" } else { "own model" };
            egui::ComboBox::from_id_salt("lod source")
                .selected_text(current)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    if ui.selectable_label(generated, "generated").clicked() && !generated {
                        level.source = LodSource::Auto(SimplifyDef::default());
                    }
                    if ui.selectable_label(!generated, "own model").clicked() && generated {
                        level.source = LodSource::Model {
                            source: model.clone(),
                            scene: 0,
                        };
                    }
                });
        });
        match &mut level.source {
            LodSource::Auto(rule) => {
                row(ui, "triangles", |ui| {
                    let mut percent = rule.ratio * 100.0;
                    fill(ui, Slider::new(&mut percent, 1.0..=100.0).suffix(" %"))
                        .on_hover_text("Share of the triangles of the original this level keeps");
                    rule.ratio = percent / 100.0;
                });
                row(ui, "max error", |ui| {
                    let mut percent = rule.max_error * 100.0;
                    fill(ui, Slider::new(&mut percent, 0.0..=100.0).suffix(" %")).on_hover_text(
                        "How far the surface may move, as a share of the size of the mesh. \
                             Fewer triangles are removed when this is reached first",
                    );
                    rule.max_error = percent / 100.0;
                });
                row(ui, "keep borders", |ui| {
                    ui.checkbox(&mut rule.lock_border, "").on_hover_text(
                        "Leaves open edges untouched, for meshes that have to line up",
                    );
                });
            }
            LodSource::Model { source, scene } => {
                row(ui, "model", |ui| {
                    pick_required(ui, "lod model", source, models)
                });
                row(ui, "scene", |ui| {
                    fill(ui, egui::DragValue::new(scene).range(0..=64));
                });
            }
        }
    });
}
