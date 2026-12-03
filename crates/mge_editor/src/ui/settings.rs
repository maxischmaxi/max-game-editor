//! Window with the preferences of the editor.

use bevy::gizmos::transform_gizmo::TransformGizmoSettings;
use bevy_egui::egui;

use crate::{settings::Settings, state::Editor, theme};

pub fn window(ctx: &egui::Context, editor: &mut Editor, gizmo: &mut TransformGizmoSettings) {
    if !editor.show_settings {
        return;
    }
    let before = editor.settings.clone();
    let mut open = true;
    egui::Window::new("Settings")
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .default_width(380.0)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            let s = &mut editor.settings;
            theme::section(ui, "Mouse");
            grid(ui, "mouse", |ui| {
                slider(ui, "Look sensitivity", &mut s.look_sensitivity, 0.05..=3.0);
                slider(ui, "Pan sensitivity", &mut s.pan_sensitivity, 0.05..=3.0);
                slider(
                    ui,
                    "Wheel sensitivity",
                    &mut s.wheel_sensitivity,
                    0.05..=3.0,
                );
                check(ui, "Invert Y", &mut s.invert_y);
            });

            theme::section(ui, "Camera");
            grid(ui, "camera", |ui| {
                ui.label("Fly speed");
                ui.add(
                    theme::Slider::new(&mut s.fly_speed, 0.5..=500.0)
                        .logarithmic(true)
                        .suffix(" /s"),
                )
                .on_hover_text("Speed a camera starts with, the wheel changes it while flying");
                ui.end_row();
                slider(ui, "Shift factor", &mut s.fast_factor, 1.0..=20.0);
                ui.label("Field of view");
                ui.add(theme::Slider::new(&mut s.field_of_view, 20.0..=120.0).suffix("°"));
                ui.end_row();
            });

            theme::section(ui, "Viewport");
            grid(ui, "viewport", |ui| {
                check(ui, "Show coordinates", &mut s.show_coordinates);
                check(ui, "Show grid", &mut s.show_grid);
                check(ui, "VSync", &mut s.vsync);
                ui.label("Texture filtering")
                    .on_hover_text("Lower is faster on weak graphics cards, used after a restart");
                egui::ComboBox::from_id_salt("anisotropy")
                    .selected_text(format!("{}x", s.anisotropy))
                    .show_ui(ui, |ui| {
                        for level in [1, 2, 4, 8, 16] {
                            ui.selectable_value(&mut s.anisotropy, level, format!("{level}x"));
                        }
                    });
                ui.end_row();
                ui.label("Terrain textures")
                    .on_hover_text("Smaller needs less graphics memory, used after a restart");
                egui::ComboBox::from_id_salt("terrain textures")
                    .selected_text(format!("{} px", s.terrain_texture_size))
                    .show_ui(ui, |ui| {
                        for size in [128, 256, 512, 1024] {
                            ui.selectable_value(
                                &mut s.terrain_texture_size,
                                size,
                                format!("{size} px"),
                            );
                        }
                    });
                ui.end_row();
                ui.label("Fast materials").on_hover_text(
                    "Blended materials dither and terrain drops weak layers, used after a restart",
                );
                ui.checkbox(&mut s.fast_materials, "");
                ui.end_row();
            });

            theme::section(ui, "Snapping");
            grid(ui, "snapping", |ui| {
                drag(ui, "Move", &mut s.snap_translate, 0.05, "");
                drag(ui, "Rotate", &mut s.snap_rotate, 1.0, "°");
                drag(ui, "Scale", &mut s.snap_scale, 0.01, "");
            });

            theme::section(ui, "Saving");
            grid(ui, "saving", |ui| {
                ui.label("Autosave");
                let mut on = s.autosave_minutes > 0;
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, "").changed() {
                        s.autosave_minutes = if on { 5 } else { 0 };
                    }
                    if on {
                        ui.add(
                            egui::DragValue::new(&mut s.autosave_minutes)
                                .range(1..=120)
                                .suffix(" min"),
                        );
                    }
                });
                ui.end_row();
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Reset to Defaults").clicked() {
                    *s = Settings::default();
                }
                if let Some(file) = Settings::file() {
                    ui.weak(file.display().to_string());
                }
            });
        });
    editor.show_settings = open;

    if editor.settings != before {
        editor.settings = editor.settings.clone().clamped();
        // snapping that is on follows the new steps
        if gizmo.snap_translate.is_some() {
            super::set_snap(gizmo, &editor.settings, true);
        }
    }
}

fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(("settings", id))
        .num_columns(2)
        .min_col_width(130.0)
        .spacing([12.0, 6.0])
        .show(ui, add);
}

fn slider(ui: &mut egui::Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>) {
    ui.label(label);
    ui.add(theme::Slider::new(value, range).fixed_decimals(2));
    ui.end_row();
}

fn check(ui: &mut egui::Ui, label: &str, value: &mut bool) {
    ui.label(label);
    ui.checkbox(value, "");
    ui.end_row();
}

fn drag(ui: &mut egui::Ui, label: &str, value: &mut f32, speed: f64, suffix: &str) {
    ui.label(label);
    ui.add(egui::DragValue::new(value).speed(speed).suffix(suffix));
    ui.end_row();
}
