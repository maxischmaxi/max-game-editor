//! Panels of the animation workspace.

use bevy::gizmos::transform_gizmo::TransformGizmoSettings;
use bevy_egui::egui;
use mge_anim::{clip_time, sample_track};
use mge_format::{AssetRef, EventValue, HumanBone, RootMotionMode};

use super::{
    MODES,
    inspector::{drag, euler, fill, grid, readout, row, vec3},
};
use crate::{
    project,
    state::Editor,
    theme::{self, icon},
};

pub fn toolbar(ui: &mut egui::Ui, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    let current = MODES
        .iter()
        .position(|(_, _, mode)| *mode == gizmo.mode)
        .unwrap_or(0);
    let tools = [
        (icon::ARROWS_OUT_CARDINAL, "Move the bone  (1)"),
        (icon::ARROWS_CLOCKWISE, "Rotate the bone  (2)"),
        (icon::RESIZE, "Scale the bone  (3)"),
    ];
    if let Some(index) = theme::segmented(ui, "bone tool", current, &tools) {
        gizmo.mode = MODES[index].2;
    }
    theme::divider(ui);
    let can_key = editor.clip().is_some() && editor.anim.selected.is_some();
    ui.add_enabled_ui(can_key, |ui| {
        if theme::icon_button(ui, icon::DIAMOND, "Key the selected bone here  (K)").clicked() {
            editor.key_bone();
        }
    });
    theme::divider(ui);
    theme::icon_toggle(
        ui,
        &mut editor.anim.show_model,
        icon::CUBE,
        "Show the model",
    );
    theme::icon_toggle(
        ui,
        &mut editor.anim.show_bones,
        icon::BONE,
        "Show the bones",
    );
    if let Some(model) = &editor.anim.model {
        theme::divider(ui);
        ui.label(theme::with_icon(
            icon::CUBE,
            short(model.as_str()),
            theme::TEXT_WEAK,
        ));
    }
}

/// Name of a file without its folder and endings.
fn short(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.split('.').next().unwrap_or(file)
}

/// The bones of the model on the stage. Those the open clip does not move are dimmed.
pub fn bones(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.anim.model.is_none() {
        ui.weak("Open a clip, or right click a model in the assets and choose Animate.");
        return;
    }
    if editor.anim.load_failed {
        ui.colored_label(theme::DANGER, "The model could not be loaded.");
        return;
    }
    if editor.anim.bones.is_empty() {
        ui.weak("Loading the model…");
        return;
    }
    let moved: Vec<bool> = {
        let clip = editor.clip();
        editor
            .anim
            .bones
            .iter()
            .map(|bone| clip.is_none_or(|clip| clip.track(&bone.name).is_some()))
            .collect()
    };
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("bones")
        .auto_shrink(false)
        .show(ui, |ui| {
            theme::rows(ui, editor.anim.bones.len(), |ui, index| {
                let bone = &editor.anim.bones[index];
                let glyph = if bone.joint { icon::BONE } else { icon::CUBE };
                let selected = editor.anim.selected == Some(index);
                let row = theme::list_row_detail(
                    ui,
                    selected,
                    bone.depth,
                    glyph,
                    &bone.name,
                    "",
                    !moved[index],
                );
                if row.clicked() {
                    picked = Some(index);
                }
            });
        });
    if picked.is_some() {
        editor.anim.selected = picked;
    }
}

/// The clips of the project.
pub fn clips(ui: &mut egui::Ui, editor: &mut Editor) {
    let files: Vec<String> = editor
        .project
        .assets
        .iter()
        .filter(|file| project::is_clip(file))
        .cloned()
        .collect();
    if theme::primary_button(ui, icon::PLUS, "New clip").clicked() {
        editor.new_clip();
        return;
    }
    ui.add_space(4.0);
    if files.is_empty() {
        ui.weak("No clips yet. Models bring their animations along when they are imported.");
        return;
    }
    let open = editor.clip_doc().map(|doc| doc.path.clone());
    let staged = !editor.anim.bones.is_empty();
    let mut wanted = None;
    let mut brought = None;
    egui::ScrollArea::vertical()
        .id_salt("clips")
        .auto_shrink(false)
        .show(ui, |ui| {
            theme::rows(ui, files.len(), |ui, index| {
                let file = &files[index];
                let folder = file
                    .rsplit_once('/')
                    .map_or("", |(folder, _)| short(folder));
                let selected = open.as_ref().is_some_and(|open| open.as_str() == file);
                let row = theme::list_row_detail(
                    ui,
                    selected,
                    0,
                    icon::FILM_STRIP,
                    short(file),
                    folder,
                    false,
                );
                if row.clicked() {
                    wanted = Some(AssetRef::new(file.clone()));
                }
                row.context_menu(|ui| {
                    if theme::menu_item(ui, icon::FILM_STRIP, "Open") {
                        wanted = Some(AssetRef::new(file.clone()));
                    }
                    if theme::menu_item_enabled(
                        ui,
                        staged,
                        icon::PERSON,
                        "Bring to the model on the stage",
                    ) {
                        brought = Some(AssetRef::new(file.clone()));
                    }
                });
            });
        });
    if let Some(path) = wanted {
        editor.open_clip(&path);
    }
    if let Some(path) = brought {
        editor.retarget_clip(&path);
    }
}

/// The open clip and the pose of the selected bone, both can be changed.
pub fn inspector(ui: &mut egui::Ui, editor: &mut Editor) {
    theme::section(ui, "Clip");
    match editor.clip_doc() {
        None => {
            ui.weak("No clip is open.");
        }
        Some(doc) => {
            let clip = &doc.def;
            let (mut duration, mut rate, mut looping) =
                (clip.duration, clip.frame_rate, clip.looping);
            let before = (duration, rate, looping);
            grid(ui, "clip", |ui| {
                row(ui, "file", |ui| readout(ui, doc.path.as_str()));
                row(ui, "length", |ui| drag(ui, &mut duration, 0.01, 0.0));
                row(ui, "frame rate", |ui| drag(ui, &mut rate, 1.0, 1.0));
                row(ui, "loops", |ui| {
                    ui.checkbox(&mut looping, "");
                });
                row(ui, "tracks", |ui| {
                    readout(ui, clip.tracks.len().to_string())
                });
                if let Some(model) = &clip.model {
                    row(ui, "made for", |ui| readout(ui, model.as_str()));
                }
            });
            let known = |name: &str| editor.anim.bones.iter().any(|bone| bone.name == name);
            let lost = clip
                .tracks
                .iter()
                .filter(|track| !known(&track.bone))
                .count();
            if lost > 0 && !editor.anim.bones.is_empty() {
                ui.add_space(4.0);
                let text = format!("{lost} track(s) name bones this model does not have.");
                ui.label(theme::with_icon(icon::WARNING, &text, theme::WARN));
            }
            if (duration, rate, looping) != before {
                editor.edit_clip(true, |clip| {
                    clip.duration = duration.max(0.0);
                    clip.frame_rate = rate.clamp(1.0, 240.0);
                    clip.looping = looping;
                });
                editor.seek_clip(editor.anim.time);
            }
        }
    }

    root_motion(ui, editor);
    shapes(ui, editor);
    event(ui, editor);
    ik(ui, editor);
    body(ui, editor);
    rig_history(ui, editor);

    theme::section(ui, "Bone");
    let Some(bone) = editor
        .anim
        .selected
        .and_then(|index| editor.anim.bones.get(index))
    else {
        ui.weak("Click a bone in the viewport or in the list.");
        return;
    };
    let clip = editor.clip();
    let now = clip
        .and_then(|clip| {
            let track = clip.track(&bone.name)?;
            Some(sample_track(
                track,
                clip_time(clip, editor.anim.time),
                bone.rest,
            ))
        })
        .unwrap_or(bone.rest);
    let mut pose = now;
    let editable = clip.is_some();
    grid(ui, "bone", |ui| {
        row(ui, "name", |ui| readout(ui, bone.name.as_str()));
        ui.add_enabled_ui(editable, |ui| {
            row(ui, "position", |ui| vec3(ui, &mut pose.translation, 0.01));
        });
        ui.add_enabled_ui(editable, |ui| {
            row(ui, "rotation", |ui| euler(ui, &mut pose.rotation));
        });
        ui.add_enabled_ui(editable, |ui| {
            row(ui, "scale", |ui| vec3(ui, &mut pose.scale, 0.01));
        });
    });
    if editable {
        ui.add_space(4.0);
        ui.weak("A change keys the bone at the playhead.");
    }
    let changed = pose.translation != now.translation
        || pose.rotation != now.rotation
        || pose.scale != now.scale;
    if editable && changed {
        editor.pose_bone(true, pose);
    }
}

const ROOT_MODES: [(&str, RootMotionMode); 4] = [
    ("Off", RootMotionMode::Off),
    ("Ground travel", RootMotionMode::Planar),
    ("Ground travel and turning", RootMotionMode::PlanarYaw),
    ("All travel and turning", RootMotionMode::Full),
];

/// Which bone carries the model along, and how much of its travel does.
/// The ik chains of the model, and the one that ends at the selected bone.
/// Which bone of the staged model is which body part, clips of other models come over by it.
fn body(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.anim.bones.is_empty() {
        return;
    }
    editor.load_rig();
    theme::section(ui, "Body");
    let parts = editor.humanoid();
    let guessed = editor.rig().is_none_or(|rig| rig.humanoid.is_empty());
    ui.horizontal(|ui| {
        theme::switch(ui, &mut editor.anim.show_body);
        let note = if guessed { ", by their names" } else { "" };
        ui.label(format!(
            "{} of {} parts found{note}",
            parts.len(),
            HumanBone::ALL.len()
        ))
        .on_hover_text(
            "A clip of another model is brought over by the parts both have: right click it \
                 in the clip list. Models that do not rest in a T pose need theirs noted first.",
        );
        if theme::icon_button(
            ui,
            icon::PERSON_ARMS_SPREAD,
            "Note the T pose of this model: arms to the sides, legs down",
        )
        .clicked()
        {
            editor.make_t_pose();
        }
        ui.toggle_value(&mut editor.anim.t_pose_edit, "Edit")
            .on_hover_text("Show the T pose and turn its bones with the rotate tool");
        if theme::icon_button(
            ui,
            icon::MAGIC_WAND,
            "Find the parts by the bone names again",
        )
        .clicked()
        {
            editor.guess_body();
        }
    });
    if !editor.anim.show_body {
        return;
    }
    let mut change = None;
    grid(ui, "body", |ui| {
        for (index, part) in HumanBone::ALL.into_iter().enumerate() {
            let bone = parts
                .iter()
                .find(|(each, _)| *each == part)
                .map_or("", |(_, bone)| bone.as_str());
            row(ui, part.label(), |ui| {
                let text = if bone.is_empty() { "none" } else { bone };
                egui::ComboBox::from_id_salt(("part", index))
                    .selected_text(text)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(bone.is_empty(), "None").clicked() {
                            change = Some((part, String::new()));
                        }
                        for other in &editor.anim.bones {
                            if ui
                                .selectable_label(bone == other.name, &other.name)
                                .clicked()
                            {
                                change = Some((part, other.name.clone()));
                            }
                        }
                    });
            });
        }
    });
    if let Some((part, bone)) = change {
        editor.set_human(part, &bone);
    }
}

/// The steps the rig went through. A change made after going back starts a branch,
/// what was taken back stays in the list.
fn rig_history(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.rig_doc() else { return };
    if doc.history.len() < 2 {
        return;
    }
    theme::section(ui, "Rig history");
    let current = doc.history.current();
    let rows: Vec<(usize, usize, String)> = doc
        .history
        .rows()
        .into_iter()
        .map(|(index, depth)| (index, depth, doc.history.step(index).label.clone()))
        .collect();
    let mut wanted = None;
    for (index, depth, label) in &rows {
        let glyph = match (*index == current, *depth > 0) {
            (true, _) => icon::CARET_RIGHT,
            (false, true) => icon::GIT_BRANCH,
            (false, false) => icon::DOT_OUTLINE,
        };
        ui.push_id(("rig step", *index), |ui| {
            let row = theme::list_row(ui, *index == current, *depth, glyph, label);
            if row.on_hover_text("Go to this state of the rig").clicked() {
                wanted = Some(*index);
            }
        });
    }
    if let Some(step) = wanted {
        if let Some(doc) = editor.rig_doc_mut() {
            doc.jump(step);
        }
        editor.anim.machine.focus = false;
        editor.anim.rig_focus = true;
    }
}

fn ik(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.anim.bones.is_empty() {
        return;
    }
    editor.load_rig();
    theme::section(ui, "IK");
    ui.horizontal(|ui| {
        theme::switch(ui, &mut editor.anim.ik);
        ui.label("Move chain ends by IK")
            .on_hover_text("Moving the end of a chain turns the bones above it to follow.");
    });
    ui.horizontal(|ui| {
        theme::switch(ui, &mut editor.anim.ik_preview);
        ui.label("Only show the pose")
            .on_hover_text("Moving a chain end shows the pose without a key. Key it once it fits.");
        if editor.ik_preview().is_some() && ui.button("Key").clicked() {
            editor.key_ik_preview();
        }
    });
    let chains = editor
        .rig()
        .map(|rig| rig.ik_chains.clone())
        .unwrap_or_default();
    let selected = editor
        .anim
        .selected
        .and_then(|bone| editor.anim.bones.get(bone))
        .map(|bone| (bone.name.clone(), bone.depth));
    let tip = selected.as_ref().map(|(name, _)| name.as_str());
    for (index, chain) in chains.iter().enumerate() {
        let picked = tip == Some(chain.tip.as_str());
        if theme::list_row(ui, picked, 0, icon::LINK, &chain.name).clicked() {
            let bones = &editor.anim.bones;
            editor.anim.selected = bones.iter().position(|bone| bone.name == chain.tip);
        }
        if !picked {
            continue;
        }
        let mut edited = chain.clone();
        let mut gone = false;
        let reach = selected.as_ref().map_or(1, |(_, depth)| (*depth).max(1)) as u32;
        grid(ui, "ik chain", |ui| {
            row(ui, "name", |ui| {
                fill(ui, egui::TextEdit::singleline(&mut edited.name));
            });
            row(ui, "bones", |ui| {
                ui.add(egui::DragValue::new(&mut edited.length).range(1..=reach))
                    .on_hover_text("How many bones above the end turn, 2 for an arm or a leg");
            });
            row(ui, "bends to", |ui| {
                let mut pole = edited.pole.clone().unwrap_or_default();
                let text = if pole.is_empty() {
                    "as it does"
                } else {
                    pole.as_str()
                }
                .to_owned();
                egui::ComboBox::from_id_salt("ik pole")
                    .selected_text(text)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(pole.is_empty(), "As it does").clicked() {
                            pole.clear();
                        }
                        for bone in &editor.anim.bones {
                            if ui.selectable_label(pole == bone.name, &bone.name).clicked() {
                                pole = bone.name.clone();
                            }
                        }
                    });
                edited.pole = (!pole.is_empty()).then_some(pole);
            });
            row(ui, "weight", |ui| {
                ui.add(egui::Slider::new(&mut edited.weight, 0.0..=1.0))
                    .on_hover_text("How much of a target the chain takes on in the game at most");
            });
            row(ui, "turn end", |ui| {
                ui.checkbox(&mut edited.rotate_tip, "")
                    .on_hover_text("The end faces the way a target does, when the target says so");
            });
            row(ui, "", |ui| gone = ui.button("Delete chain").clicked());
        });
        if gone {
            editor.edit_rig("Delete IK chain", false, |rig| {
                rig.ik_chains.remove(index);
            });
            return;
        }
        if edited != *chain && !edited.name.is_empty() {
            editor.edit_rig("Change IK chain", true, |rig| rig.ik_chains[index] = edited);
        }
    }
    let free =
        selected.as_ref().is_some_and(|(_, depth)| *depth > 0) && editor.ik_chain().is_none();
    let add = ui
        .add_enabled(free, egui::Button::new("Chain to the selected bone"))
        .on_hover_text("Makes the selected bone the end of a chain, a hand or a foot")
        .on_disabled_hover_text("Select a bone that has a parent and no chain yet");
    if add.clicked() {
        editor.add_ik_chain();
    }
}

/// One slider per shape the staged model blends into, a change keys it at the playhead.
fn shapes(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.anim.shapes.is_empty() || editor.clip().is_none() {
        return;
    }
    theme::section(ui, "Shapes");
    let shapes = editor.anim.shapes.clone();
    let several = shapes.iter().any(|shape| shape.mesh != shapes[0].mesh);
    grid(ui, "shapes", |ui| {
        for (index, shape) in shapes.iter().enumerate() {
            let name = match several {
                true => format!("{} · {}", shape.mesh, shape.target),
                false => shape.target.clone(),
            };
            row(ui, &name, |ui| {
                ui.push_id(("shape", index), |ui| {
                    let keyed = editor.morph_keyed(&shape.mesh, &shape.target);
                    let before = editor.shape_now(shape);
                    let mut weight = before;
                    ui.add(egui::Slider::new(&mut weight, 0.0..=1.0));
                    if weight != before {
                        editor.key_morph(&shape.mesh, &shape.target, weight);
                    }
                    let hint = match keyed {
                        true => "Take the key of this shape here away",
                        false => "Key this shape here",
                    };
                    let key = ui
                        .selectable_label(keyed, icon::DIAMOND)
                        .on_hover_text(hint);
                    if key.clicked() {
                        match keyed {
                            true => editor.unkey_morph(&shape.mesh, &shape.target),
                            false => editor.key_morph(&shape.mesh, &shape.target, before),
                        }
                    }
                });
            });
        }
    });
}

fn root_motion(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(clip) = editor.clip() else { return };
    theme::section(ui, "Root motion");
    let before = clip.root_motion.clone();
    let (mut mode, mut bone) = (before.mode, before.bone.clone());
    grid(ui, "root motion", |ui| {
        row(ui, "takes", |ui| {
            let now = ROOT_MODES.iter().find(|(_, other)| *other == mode);
            egui::ComboBox::from_id_salt("root mode")
                .selected_text(now.map_or("", |(name, _)| name))
                .show_ui(ui, |ui| {
                    for (name, other) in ROOT_MODES {
                        ui.selectable_value(&mut mode, other, name);
                    }
                });
        });
        if mode != RootMotionMode::Off {
            row(ui, "from bone", |ui| {
                egui::ComboBox::from_id_salt("root bone")
                    .selected_text(bone.as_str())
                    .show_ui(ui, |ui| {
                        for track in &clip.tracks {
                            let on = track.bone == bone;
                            if ui.selectable_label(on, track.bone.as_str()).clicked() {
                                bone = track.bone.clone();
                            }
                        }
                    });
            });
        }
    });
    if mode != RootMotionMode::Off {
        ui.weak("In the game the bone stays in place and the character moves instead.");
    }
    if mode != before.mode || bone != before.bone {
        editor.set_root_motion(mode, Some(bone).filter(|bone| !bone.is_empty()));
    }
}

const EVENT_VALUES: [&str; 4] = ["None", "Number", "Whole number", "Text"];

/// The event picked in the timeline.
fn event(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(index) = editor.anim.event else {
        return;
    };
    let Some(before) = editor
        .clip()
        .and_then(|clip| clip.events.get(index))
        .cloned()
    else {
        return;
    };
    theme::section(ui, "Event");
    let duration = editor.clip().map_or(0.0, |clip| clip.duration);
    let mut event = before.clone();
    let mut delete = false;
    grid(ui, "event", |ui| {
        row(ui, "name", |ui| {
            fill(ui, egui::TextEdit::singleline(&mut event.name));
        });
        row(ui, "time", |ui| drag(ui, &mut event.time, 0.01, 0.0));
        row(ui, "carries", |ui| {
            let kind = match event.value {
                EventValue::None => 0,
                EventValue::Float(_) => 1,
                EventValue::Int(_) => 2,
                EventValue::Text(_) => 3,
            };
            egui::ComboBox::from_id_salt("event value")
                .selected_text(EVENT_VALUES[kind])
                .show_ui(ui, |ui| {
                    for (other, name) in EVENT_VALUES.into_iter().enumerate() {
                        if ui.selectable_label(other == kind, name).clicked() && other != kind {
                            event.value = match other {
                                0 => EventValue::None,
                                1 => EventValue::Float(0.0),
                                2 => EventValue::Int(0),
                                _ => EventValue::Text(String::new()),
                            };
                        }
                    }
                });
        });
        match &mut event.value {
            EventValue::None => {}
            EventValue::Float(value) => row(ui, "value", |ui| {
                fill(ui, egui::DragValue::new(value).speed(0.01));
            }),
            EventValue::Int(value) => row(ui, "value", |ui| {
                fill(ui, egui::DragValue::new(value));
            }),
            EventValue::Text(value) => row(ui, "value", |ui| {
                fill(ui, egui::TextEdit::singleline(value));
            }),
        }
        row(ui, "", |ui| {
            delete = theme::icon_button(ui, icon::TRASH, "Delete the event").clicked();
        });
    });
    if delete {
        editor.delete_event();
    } else if event != before {
        event.time = event.time.clamp(0.0, duration);
        editor.edit_clip(true, |clip| {
            if let Some(slot) = clip.events.get_mut(index) {
                *slot = event;
            }
        });
    }
}
