//! Editor of the selected sound cue.

use bevy_egui::egui::{self, DragValue};
use mge_format::{AssetRef, AudioBus};

use super::assets::Dragged;
use super::inspector::{choice, drag, fill, grid, pick_required, row, row_hint};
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
            choice(ui, bus_name(after.bus), &mut after.bus, || {
                [
                    AudioBus::Effects,
                    AudioBus::Ui,
                    AudioBus::Music,
                    AudioBus::Master,
                ]
                .map(|bus| (bus_name(bus), bus))
                .to_vec()
            });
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

    if after != before {
        let doc = &mut editor.project.cues[index];
        doc.checkpoint(true);
        doc.def = after.clone();
        doc.dirty = true;
    }
    if listen {
        editor.sound.toggle_cue(&path, &after);
    }
}

fn bus_name(bus: AudioBus) -> &'static str {
    match bus {
        AudioBus::Master => "master",
        AudioBus::Music => "music",
        AudioBus::Effects => "effects",
        AudioBus::Ui => "ui",
    }
}
