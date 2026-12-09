//! Edits the selected emitter of the open effect, and the tools of the stage.

use bevy::math::Vec3;
use bevy_egui::egui::{self, DragValue};
use mge_format::{
    BurstDef, EffectBlend, EffectCurve, EffectSpace, EmitShape, EmitterDef, FloatRange, FrameMode,
    MAX_GPU_PARTICLES, MAX_PARTICLES, MAX_TRAIL_POINTS, Simulation, SubEmitterDef, SubEvent,
    TrailDef,
};

use super::inspector::{color, drag, fill, grid, pick, row, row_hint, vec3};
use super::ui_inspector::combo;
use super::vfx_curves::{curve_edit, gradient_edit};
use crate::state::Editor;
use crate::theme::{self, icon};
use crate::vfx_edit::Backdrop;

pub fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(name) = editor.effect_doc().map(|doc| doc.name.clone()) else {
        ui.weak("no effect open");
        return;
    };
    ui.label(egui::RichText::new(name).color(theme::TEXT_STRONG));
    theme::divider(ui);
    let edit = &mut editor.vfx;
    let key = !ui.ctx().egui_wants_keyboard_input()
        && ui.input(|input| input.modifiers.is_none() && input.key_pressed(egui::Key::R));
    let again = theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Start again (R)");
    if again.clicked() || key {
        edit.restart = true;
    }
    theme::icon_toggle(
        ui,
        &mut edit.repeat,
        icon::REPEAT,
        "Start again when the effect is over",
    );
    for (slow, label, tip) in [
        (true, "0.25×", "a quarter of the speed"),
        (false, "1×", "the speed of the game"),
    ] {
        let button = ui.selectable_label(edit.slow == slow, label);
        if button.on_hover_text(tip).clicked() {
            edit.slow = slow;
        }
    }
    theme::icon_toggle(
        ui,
        &mut edit.moving,
        icon::ARROWS_CLOCKWISE,
        "Move the emitter in circles, shows what world and local space do",
    );
    theme::divider(ui);
    let backdrops = [
        (Backdrop::Dark, icon::MOON, "dark behind the effect"),
        (Backdrop::Light, icon::SUN, "light behind the effect"),
    ];
    let shown: Vec<(&str, &str)> = (backdrops.iter())
        .map(|(_, icon, tip)| (*icon, *tip))
        .collect();
    let now = (backdrops.iter()).position(|(backdrop, ..)| *backdrop == edit.backdrop);
    if let Some(picked) = theme::segmented(ui, "vfx backdrop", now.unwrap_or(0), &shown) {
        edit.backdrop = backdrops[picked].0;
    }
    theme::divider(ui);
    let count = match edit.particles {
        1 => "1 particle".to_owned(),
        count => format!("{count} particles"),
    };
    ui.weak(count);
}

/// A lowest and a highest value. The link keeps both the same.
fn range(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    value: &mut FloatRange,
    speed: f64,
    lowest: f32,
) {
    row_hint(ui, label, hint, |ui| {
        let id = ui.id().with(("link", label));
        let stored = ui.data(|data| data.get_temp::<bool>(id));
        let mut linked = stored.unwrap_or(value.min == value.max);
        let gap = ui.spacing().item_spacing.x;
        let width = ((ui.available_width() - theme::CONTROL - gap * 2.0) / 2.0).max(24.0);
        let size = egui::vec2(width, ui.spacing().interact_size.y);
        let before = *value;
        let field = |value| DragValue::new(value).speed(speed).range(lowest..=f32::MAX);
        ui.add_sized(size, field(&mut value.min));
        ui.add_sized(size, field(&mut value.max));
        theme::icon_toggle(ui, &mut linked, icon::LINK, "Keep both the same");
        // the one that was edited wins
        if value.max != before.max {
            if linked || value.max < value.min {
                value.min = value.max;
            }
        } else if linked || value.max < value.min {
            value.max = value.min;
        }
        ui.data_mut(|data| data.insert_temp(id, linked));
    });
}

fn whole(ui: &mut egui::Ui, value: &mut u32, most: u32) {
    fill(ui, DragValue::new(value).range(1..=most));
}

fn render(ui: &mut egui::Ui, emitter: &mut EmitterDef, images: &[&str]) {
    theme::section(ui, "Render");
    grid(ui, "render", |ui| {
        row(ui, "texture", |ui| {
            pick(ui, "texture", &mut emitter.texture, images);
        });
        if emitter.texture.is_some() {
            row_hint(
                ui,
                "frames",
                "pictures side by side and below each other",
                |ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let width = (ui.available_width() - gap) / 2.0;
                    let size = egui::vec2(width, ui.spacing().interact_size.y);
                    ui.add_sized(size, DragValue::new(&mut emitter.frames.x).range(1..=64));
                    ui.add_sized(size, DragValue::new(&mut emitter.frames.y).range(1..=64));
                },
            );
            if emitter.frame_count() > 1 {
                row(ui, "picture", |ui| {
                    let last = emitter.frame_count() - 1;
                    let mut kind = match emitter.frame_mode {
                        FrameMode::OverLife => 0,
                        FrameMode::Random => 1,
                        FrameMode::Fixed(_) => 2,
                    };
                    let fixed = matches!(emitter.frame_mode, FrameMode::Fixed(_));
                    let width = ui.available_width() - if fixed { 56.0 } else { 0.0 };
                    let before = kind;
                    let kinds = [("over the life", 0), ("random", 1), ("always one", 2)];
                    combo(ui, "frame mode", width - 8.0, &mut kind, &kinds);
                    if kind != before {
                        emitter.frame_mode = match kind {
                            0 => FrameMode::OverLife,
                            1 => FrameMode::Random,
                            _ => FrameMode::Fixed(0),
                        };
                    }
                    if let FrameMode::Fixed(frame) = &mut emitter.frame_mode {
                        *frame = (*frame).min(last);
                        fill(ui, DragValue::new(frame).range(0..=last));
                    }
                });
            }
        }
        row_hint(
            ui,
            "blend",
            "additive adds light, good for fire and sparks",
            |ui| {
                let blends = [
                    ("alpha", EffectBlend::Alpha),
                    ("additive", EffectBlend::Additive),
                ];
                let width = ui.available_width() - 8.0;
                combo(ui, "blend", width, &mut emitter.blend, &blends);
            },
        );
        row_hint(
            ui,
            "space",
            "world: particles stay where they were emitted. local: they move with the emitter",
            |ui| {
                let spaces = [("world", EffectSpace::World), ("local", EffectSpace::Local)];
                let width = ui.available_width() - 8.0;
                combo(ui, "space", width, &mut emitter.space, &spaces);
            },
        );
        row_hint(
            ui,
            "runs on",
            "graphics card: hundreds of thousands of particles, but no trails, sub emitters or sorting. In the browser it runs on the processor",
            |ui| {
                let runs = [
                    ("processor", Simulation::Cpu),
                    ("graphics card", Simulation::Gpu),
                ];
                let width = ui.available_width() - 8.0;
                combo(ui, "simulation", width, &mut emitter.simulation, &runs);
            },
        );
        let most = match emitter.simulation {
            Simulation::Cpu => MAX_PARTICLES,
            Simulation::Gpu => MAX_GPU_PARTICLES,
        };
        row_hint(ui, "most", "particles alive at once", |ui| {
            whole(ui, &mut emitter.max_particles, most);
        });
    });
}

fn emission(ui: &mut egui::Ui, emitter: &mut EmitterDef) {
    theme::section(ui, "Emission");
    grid(ui, "emission", |ui| {
        row_hint(ui, "rate", "particles per second", |ui| {
            drag(ui, &mut emitter.rate, 0.5, 0.0);
        });
        row(ui, "looping", |ui| {
            theme::switch(ui, &mut emitter.looping);
        });
        let hint = if emitter.looping {
            "seconds after which the bursts come again"
        } else {
            "seconds the rate runs"
        };
        row_hint(ui, "duration", hint, |ui| {
            drag(ui, &mut emitter.duration, 0.02, 0.0);
        });
        row_hint(ui, "delay", "seconds before anything comes", |ui| {
            drag(ui, &mut emitter.delay, 0.02, 0.0);
        });
    });

    let mut removed = None;
    grid(ui, "bursts", |ui| {
        for (index, burst) in emitter.bursts.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                row_hint(
                    ui,
                    "burst",
                    "seconds after the start, then the fewest and the most particles",
                    |ui| {
                        let gap = ui.spacing().item_spacing.x;
                        let rest = ui.available_width() - theme::CONTROL - gap * 3.0;
                        let size = egui::vec2((rest / 3.0).max(20.0), ui.spacing().interact_size.y);
                        let before = burst.count;
                        let time = DragValue::new(&mut burst.time)
                            .speed(0.02)
                            .range(0.0..=f32::MAX)
                            .suffix(" s");
                        ui.add_sized(size, time);
                        let count = |value| DragValue::new(value).speed(0.5).range(0.0..=4096.0);
                        ui.add_sized(size, count(&mut burst.count.min));
                        ui.add_sized(size, count(&mut burst.count.max));
                        if burst.count.max != before.max {
                            burst.count.min = burst.count.min.min(burst.count.max);
                        } else {
                            burst.count.max = burst.count.max.max(burst.count.min);
                        }
                        if theme::icon_button(ui, icon::TRASH, "Remove the burst").clicked() {
                            removed = Some(index);
                        }
                    },
                );
            });
        }
        row(ui, "", |ui| {
            let label = theme::with_icon(icon::PLUS, "Burst", theme::TEXT);
            if fill(ui, egui::Button::new(label))
                .on_hover_text("Many particles at once")
                .clicked()
            {
                emitter.bursts.push(BurstDef::default());
            }
        });
    });
    if let Some(index) = removed {
        emitter.bursts.remove(index);
    }
}

fn shape(ui: &mut egui::Ui, emitter: &mut EmitterDef) {
    theme::section(ui, "Shape");
    grid(ui, "shape", |ui| {
        row(ui, "shape", |ui| {
            let mut kind = match emitter.shape {
                EmitShape::Point => 0,
                EmitShape::Cone { .. } => 1,
                EmitShape::Sphere { .. } => 2,
                EmitShape::Box { .. } => 3,
                EmitShape::Circle { .. } => 4,
            };
            let before = kind;
            let kinds = [
                ("point", 0),
                ("cone", 1),
                ("sphere", 2),
                ("box", 3),
                ("circle", 4),
            ];
            let width = ui.available_width() - 8.0;
            combo(ui, "shape", width, &mut kind, &kinds);
            if kind != before {
                emitter.shape = match kind {
                    0 => EmitShape::Point,
                    1 => EmitShape::Cone {
                        angle: 25.0,
                        radius: 0.0,
                    },
                    2 => EmitShape::Sphere {
                        radius: 0.5,
                        surface: false,
                    },
                    3 => EmitShape::Box { size: Vec3::ONE },
                    _ => EmitShape::Circle { radius: 0.5 },
                };
            }
        });
        match &mut emitter.shape {
            EmitShape::Point => {}
            EmitShape::Cone { angle, radius } => {
                row_hint(ui, "angle", "how far the cone opens, upwards", |ui| {
                    let field = DragValue::new(angle).speed(0.5).range(0.0..=180.0);
                    fill(ui, field.suffix("°"));
                });
                row_hint(ui, "radius", "of the disc the particles start on", |ui| {
                    drag(ui, radius, 0.01, 0.0);
                });
            }
            EmitShape::Sphere { radius, surface } => {
                row(ui, "radius", |ui| drag(ui, radius, 0.01, 0.0));
                row_hint(ui, "surface", "only on the outside, not inside", |ui| {
                    theme::switch(ui, surface);
                });
            }
            EmitShape::Box { size } => {
                row_hint(ui, "size", "particles go upwards", |ui| {
                    vec3(ui, size, 0.01);
                    *size = size.max(Vec3::ZERO);
                });
            }
            EmitShape::Circle { radius } => {
                row_hint(ui, "radius", "particles go outwards, on the ground", |ui| {
                    drag(ui, radius, 0.01, 0.0);
                });
            }
        }
    });
}

fn start(ui: &mut egui::Ui, emitter: &mut EmitterDef) {
    theme::section(ui, "Start");
    grid(ui, "start", |ui| {
        range(ui, "lifetime", "seconds", &mut emitter.lifetime, 0.02, 0.01);
        range(
            ui,
            "speed",
            "metres per second",
            &mut emitter.speed,
            0.02,
            0.0,
        );
        range(ui, "size", "metres", &mut emitter.size, 0.005, 0.0);
        let any = f32::MIN;
        range(ui, "rotation", "degrees", &mut emitter.rotation, 1.0, any);
        range(
            ui,
            "spin",
            "degrees per second",
            &mut emitter.spin,
            1.0,
            any,
        );
        row(ui, "colour", |ui| color(ui, &mut emitter.color));
    });
}

/// A curve with its name above. The highest value grows with the keys.
fn curve(ui: &mut egui::Ui, label: &str, hint: &str, curve: &mut EffectCurve, most: f32) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(label)
            .size(11.5)
            .color(theme::TEXT_WEAK),
    )
    .on_hover_text(hint);
    let highest = curve.keys.iter().map(|key| key.1).fold(most, f32::max);
    curve_edit(ui, label, curve, 0.0..=highest.ceil());
}

fn over_life(ui: &mut egui::Ui, emitter: &mut EmitterDef) {
    theme::section(ui, "Over lifetime");
    grid(ui, "over life", |ui| {
        row_hint(ui, "gravity", "metres per second, every second", |ui| {
            vec3(ui, &mut emitter.gravity, 0.05);
        });
        row_hint(ui, "drag", "how fast particles lose their speed", |ui| {
            drag(ui, &mut emitter.drag, 0.01, 0.0);
        });
        row_hint(
            ui,
            "stretch",
            "longer along the way they fly, by their speed",
            |ui| drag(ui, &mut emitter.stretch, 0.002, 0.0),
        );
    });
    ui.push_id("curves", |ui| {
        curve(
            ui,
            "size",
            "times the size a particle starts with",
            &mut emitter.size_over_life,
            2.0,
        );
        curve(
            ui,
            "alpha",
            "how much of a particle is seen",
            &mut emitter.alpha_over_life,
            1.0,
        );
        curve(
            ui,
            "speed",
            "times the speed a particle has",
            &mut emitter.speed_over_life,
            2.0,
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("colour")
                .size(11.5)
                .color(theme::TEXT_WEAK),
        )
        .on_hover_text("multiplied with the colour a particle starts with");
        gradient_edit(ui, "colour", &mut emitter.color_over_life);
    });
}

fn trail(ui: &mut egui::Ui, emitter: &mut EmitterDef) {
    theme::section(ui, "Trail");
    if emitter.simulation == Simulation::Gpu {
        ui.weak("only on the processor");
        return;
    }
    grid(ui, "trail", |ui| {
        row_hint(ui, "trail", "a ribbon behind every particle", |ui| {
            let mut on = emitter.trail.is_some();
            theme::switch(ui, &mut on);
            match (on, emitter.trail.is_some()) {
                (true, false) => emitter.trail = Some(TrailDef::default()),
                (false, true) => emitter.trail = None,
                _ => {}
            }
        });
        let Some(trail) = emitter.trail.as_mut() else {
            return;
        };
        row_hint(ui, "time", "seconds the ribbon reaches back", |ui| {
            drag(ui, &mut trail.time, 0.01, 0.01);
        });
        row_hint(ui, "points", "more is smoother and costs more", |ui| {
            fill(
                ui,
                DragValue::new(&mut trail.points).range(2..=MAX_TRAIL_POINTS),
            );
        });
        row_hint(
            ui,
            "width",
            "times the size of the particle, it gets thinner towards the end",
            |ui| drag(ui, &mut trail.width, 0.01, 0.0),
        );
    });
}

/// `others` are the names of the other emitters of the effect.
fn sub_emitters(ui: &mut egui::Ui, emitter: &mut EmitterDef, others: &[String]) {
    theme::section(ui, "Sub emitters");
    if emitter.simulation == Simulation::Gpu {
        ui.weak("only on the processor");
        return;
    }
    let mut removed = None;
    grid(ui, "sub emitters", |ui| {
        for (index, sub) in emitter.sub_emitters.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                row_hint(
                    ui,
                    "emitter",
                    "emits where this one's particles are born or die, give it no rate of its own",
                    |ui| {
                        let gap = ui.spacing().item_spacing.x;
                        let width = ui.available_width() - theme::CONTROL - gap;
                        let names: Vec<(&str, String)> = others
                            .iter()
                            .map(|name| (name.as_str(), name.clone()))
                            .collect();
                        combo(ui, "sub emitter", width, &mut sub.emitter, &names);
                        if theme::icon_button(ui, icon::TRASH, "Remove the sub emitter").clicked() {
                            removed = Some(index);
                        }
                    },
                );
                row(ui, "when", |ui| {
                    let events = [
                        ("a particle is born", SubEvent::Birth),
                        ("a particle dies", SubEvent::Death),
                    ];
                    let width = ui.available_width() - 8.0;
                    combo(ui, "sub event", width, &mut sub.on, &events);
                });
                range(ui, "count", "particles each time", &mut sub.count, 0.1, 0.0);
                row_hint(
                    ui,
                    "inherit",
                    "share of the speed the new particles keep",
                    |ui| {
                        fill(
                            ui,
                            DragValue::new(&mut sub.inherit)
                                .speed(0.01)
                                .range(0.0..=1.0),
                        );
                    },
                );
            });
        }
        row(ui, "", |ui| {
            let label = theme::with_icon(icon::PLUS, "Sub emitter", theme::TEXT);
            let button = ui.add_enabled(!others.is_empty(), egui::Button::new(label));
            let button = button
                .on_hover_text(
                    "Another emitter of the effect starts where particles are born or die",
                )
                .on_disabled_hover_text("Add a second emitter to the effect first");
            if button.clicked() {
                emitter.sub_emitters.push(SubEmitterDef {
                    emitter: others[0].clone(),
                    ..Default::default()
                });
            }
        });
    });
    if let Some(index) = removed {
        emitter.sub_emitters.remove(index);
    }
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.effect_doc() else {
        return;
    };
    let index = editor.vfx.emitter;
    let Some(mut emitter) = doc.def.emitters.get(index).cloned() else {
        return;
    };
    let images = editor.project.kinds.images.to_vec();
    let images: Vec<&str> = images.iter().map(String::as_str).collect();
    let others: Vec<String> = (doc.def.emitters.iter().enumerate())
        .filter(|(other, _)| *other != index)
        .map(|(_, emitter)| emitter.name.clone())
        .collect();

    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            render(ui, &mut emitter, &images);
            emission(ui, &mut emitter);
            shape(ui, &mut emitter);
            start(ui, &mut emitter);
            over_life(ui, &mut emitter);
            trail(ui, &mut emitter);
            sub_emitters(ui, &mut emitter, &others);
            ui.add_space(8.0);
        });

    if let Some(doc) = editor.effect_doc_mut()
        && doc.def.emitters.get(index) != Some(&emitter)
    {
        doc.checkpoint(true);
        doc.def.emitters[index] = emitter;
        doc.touch();
    }
}
