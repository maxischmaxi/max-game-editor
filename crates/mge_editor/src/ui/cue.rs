//! Editor of the selected sound cue.

use bevy_egui::egui::{self, DragValue};
use mge_format::{AssetRef, AudioBus, AudioDef};

use super::assets::Dragged;
use super::inspector::{drag, fill, grid, pick_required, row, row_hint};
use crate::{
    project,
    state::{Doomed, Editor},
    theme,
};

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(index) = (editor.selected_cue.as_deref()).and_then(|name| editor.project.cue(name))
    else {
        editor.selected_cue = None;
        return;
    };
    let doc = &editor.project.cues[index];
    let before = doc.def.clone();
    let mut after = before.clone();
    let path = doc.path.as_str().to_owned();
    let files: Vec<&str> = (editor.project.kinds.sounds.iter())
        .map(String::as_str)
        .collect();
    let playing = editor.sound.is_playing(&path);
    let audio = editor.project.world.audio.clone();
    let buses = bus_list(&audio, None);

    let mut delete = false;
    let mut listen = false;
    ui.horizontal(|ui| {
        ui.heading(&doc.name);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            delete |= theme::icon_button(ui, theme::icon::TRASH, "Delete sound cue").clicked();
        });
    });
    ui.weak(&path);
    ui.separator();
    if delete {
        editor.confirm = Some(Doomed::Cue(index));
        return;
    }

    let mut add = false;
    let mut remove = None;
    let list = theme::fold(
        ui,
        "cue files",
        "Files",
        |ui| add = theme::icon_button(ui, theme::icon::PLUS, "Add a file").clicked(),
        |ui| {
            if after.files.is_empty() {
                ui.weak("One of these is played each time, never the same twice in a row.");
            }
            for (at, file) in after.files.iter_mut().enumerate() {
                ui.push_id(at, |ui| {
                    ui.horizontal(|ui| {
                        if theme::icon_button(ui, theme::icon::X, "Remove").clicked() {
                            remove = Some(at);
                        }
                        pick_required(ui, "file", file, &files);
                    });
                });
            }
        },
    );
    // sound files dragged out of the browser join the list
    if let Some(dropped) = list.dnd_release_payload::<Dragged>()
        && project::is_sound(&dropped.0)
    {
        after.files.push(AssetRef::new(dropped.0.clone()));
    }
    if let Some(at) = remove {
        after.files.remove(at);
    }
    if add {
        let used = |file: &&&str| !after.files.iter().any(|own| own.as_str() == **file);
        let next = files.iter().find(used).or(files.first());
        after
            .files
            .push(AssetRef::new(next.copied().unwrap_or_default()));
    }

    theme::section(ui, "Sound");
    grid(ui, "cue", |ui| {
        row_hint(ui, "bus", "The volume slider this sound follows.", |ui| {
            bus_choice(ui, "bus", &mut after.bus, &buses);
        });
        row(ui, "volume", |ui| {
            fill(
                ui,
                theme::Slider::new(&mut after.volume, 0.0..=2.0).fixed_decimals(2),
            );
        });
        row_hint(
            ui,
            "volume jitter",
            "Each play is up to this much quieter or louder.",
            |ui| {
                fill(
                    ui,
                    DragValue::new(&mut after.volume_jitter)
                        .speed(0.005)
                        .range(0.0..=1.0),
                );
            },
        );
        row(ui, "pitch", |ui| {
            fill(
                ui,
                theme::Slider::new(&mut after.pitch, 0.25..=4.0).fixed_decimals(2),
            );
        });
        row_hint(
            ui,
            "pitch jitter",
            "Each play is up to this much lower or higher.",
            |ui| {
                fill(
                    ui,
                    DragValue::new(&mut after.pitch_jitter)
                        .speed(0.005)
                        .range(0.0..=1.0),
                );
            },
        );
    });

    theme::section(ui, "Limits");
    grid(ui, "limits", |ui| {
        row_hint(
            ui,
            "at once",
            "How many of this cue sound at the same time.",
            |ui| {
                fill(ui, DragValue::new(&mut after.max_instances).range(1..=32));
            },
        );
        row_hint(
            ui,
            "steal oldest",
            "One too many ends the oldest. Off: the new one is not played.",
            |ui| {
                theme::switch(ui, &mut after.steal_oldest);
            },
        );
        row_hint(ui, "cooldown", "Seconds before it plays again.", |ui| {
            drag(ui, &mut after.cooldown, 0.01, 0.0);
        });
    });

    ui.add_space(8.0);
    let (icon, text) = match playing {
        true => (theme::icon::STOP, "Stop"),
        false => (theme::icon::PLAY, "Play"),
    };
    ui.add_enabled_ui(!after.files.is_empty(), |ui| {
        listen = theme::primary_button(ui, icon, text).clicked();
    });

    let act = world_buses(ui, &audio);

    if after != before {
        let doc = &mut editor.project.cues[index];
        doc.checkpoint(true);
        doc.def = after.clone();
        doc.dirty = true;
    }
    let mark = crate::history::next_stamp();
    let world = act.is_some().then(|| editor.project.world.clone());
    let project = &mut editor.project;
    match act {
        Some(Act::Add) => {
            project.add_bus();
        }
        Some(Act::Remove(at)) => project.remove_bus(at),
        Some(Act::Rename(at, name)) => {
            if let Err(error) = project.rename_bus(at, &name) {
                editor.status = format!("the bus keeps its name: {error}");
            }
        }
        Some(Act::Parent(at, parent)) => {
            project.world.audio.buses[at].parent = parent;
            project.world_dirty = true;
        }
        Some(Act::Volume(at, volume)) => {
            project.world.audio.buses[at].volume = volume;
            project.world_dirty = true;
        }
        None => {}
    }
    if let Some(world) = world {
        editor.record_world_since(world, mark);
    }
    if listen {
        editor.sound.toggle_cue(&path, &after);
    }
}

/// A change of the buses of the world.
enum Act {
    Add,
    Remove(usize),
    Rename(usize, String),
    Parent(usize, AudioBus),
    Volume(usize, f32),
}

/// The buses a world adds to the four every game has: what they are called, where they play
/// into and how loud they are before the player touches a slider.
fn world_buses(ui: &mut egui::Ui, audio: &AudioDef) -> Option<Act> {
    let mut act = None;
    let mut add = false;
    theme::fold(
        ui,
        "world buses",
        "Buses of the world",
        |ui| add = theme::icon_button(ui, theme::icon::PLUS, "Add a bus").clicked(),
        |ui| {
            if audio.buses.is_empty() {
                ui.weak("A bus of its own lets a game turn voices, steps or the weather up and down apart from the rest.");
            }
            for (at, bus) in audio.buses.iter().enumerate() {
                ui.push_id(("world bus", at), |ui| {
                    ui.horizontal(|ui| {
                        let hint = "Remove. What plays on it plays on the bus above it.";
                        if theme::icon_button(ui, theme::icon::X, hint).clicked() {
                            act = Some(Act::Remove(at));
                        }
                        // the name is taken when the field is left, half a name is not one
                        let id = ui.id().with("name");
                        let typed = ui.data(|data| data.get_temp::<String>(id));
                        let mut name = typed.unwrap_or_else(|| bus.name.clone());
                        let field = theme::text_field(ui, &mut name, "name", 110.0);
                        if field.lost_focus() {
                            ui.data_mut(|data| data.remove::<String>(id));
                            if name != bus.name {
                                act = Some(Act::Rename(at, name));
                            }
                        } else if field.has_focus() {
                            ui.data_mut(|data| data.insert_temp(id, name));
                        }
                        ui.weak("into");
                        let mut parent = bus.parent.clone();
                        bus_choice(ui, "parent", &mut parent, &bus_list(audio, Some(&bus.name)));
                        if parent != bus.parent {
                            act = Some(Act::Parent(at, parent));
                        }
                        let mut volume = bus.volume;
                        fill(
                            ui,
                            theme::Slider::new(&mut volume, 0.0..=2.0).fixed_decimals(2),
                        );
                        if volume != bus.volume {
                            act = Some(Act::Volume(at, volume));
                        }
                    });
                });
            }
            if let Some(problem) = audio.problem() {
                ui.colored_label(theme::WARN, problem);
            }
        },
    );
    if add {
        act = Some(Act::Add);
    }
    act
}

/// The buses a sound can go to. Leaves out `under` and what plays into it, a bus cannot
/// play into itself.
fn bus_list(audio: &AudioDef, under: Option<&str>) -> Vec<AudioBus> {
    let mut list = vec![
        AudioBus::Effects,
        AudioBus::Ui,
        AudioBus::Music,
        AudioBus::Master,
    ];
    for bus in &audio.buses {
        let mut above = Some(AudioBus::Named(bus.name.clone()));
        let mut inside = false;
        // a ring ends at the master, so this ends
        while let Some(AudioBus::Named(name)) = &above {
            if Some(name.as_str()) == under {
                inside = true;
                break;
            }
            above = audio.parent(&AudioBus::Named(name.clone()));
        }
        if !inside {
            list.push(AudioBus::Named(bus.name.clone()));
        }
    }
    list
}

fn bus_choice(ui: &mut egui::Ui, id: &str, bus: &mut AudioBus, buses: &[AudioBus]) {
    let shown = match buses.contains(bus) {
        true => bus_name(bus),
        false => format!("{} (not there)", bus_name(bus)),
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for option in buses {
                if ui
                    .selectable_label(option == bus, bus_name(option))
                    .clicked()
                {
                    *bus = option.clone();
                }
            }
        });
}

fn bus_name(bus: &AudioBus) -> String {
    match bus {
        AudioBus::Named(name) => name.clone(),
        built_in => built_in.label().to_lowercase(),
    }
}
