//! The profiler window: how long the frames take, of the editor itself or of
//! the game it started, and which part of the runtime takes how much of them.

use bevy::prelude::*;
use bevy_egui::{EguiContext, egui};
use mge_runtime::profile::{self, Profile, ProfileSnapshot};

use super::windows::{self, Canvas, Kind, Pass};
use crate::{game_config::game_profile, state::Editor, theme};

/// Seconds between two looks at the file of the game.
const READ_EVERY: f32 = 0.25;
/// A frame of 60 and one of 30 frames a second.
const GUIDES: [f32; 2] = [1000.0 / 60.0, 1000.0 / 30.0];

#[derive(Resource, Default)]
struct View {
    /// Shows the game instead of the editor.
    game: bool,
    /// What the game wrote last, and when it was read.
    from_game: Option<ProfileSnapshot>,
    wait: f32,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<View>()
        .add_systems(Update, (measure_while_shown, read_game))
        .add_systems(Pass(Kind::Profiler), show);
}

/// The editor measures itself only while somebody looks.
fn measure_while_shown(editor: Res<Editor>, profile: Option<ResMut<Profile>>) {
    if let Some(mut profile) = profile
        && profile.on != editor.show_profiler
    {
        profile.on = editor.show_profiler;
    }
}

fn read_game(time: Res<Time<Real>>, editor: Res<Editor>, mut view: ResMut<View>) {
    if !editor.show_profiler || !view.game {
        return;
    }
    view.wait -= time.delta_secs();
    if view.wait > 0.0 {
        return;
    }
    view.wait = READ_EVERY;
    view.from_game = profile::read(&game_profile());
}

fn show(
    mut canvases: Query<(&mut Canvas, &mut EguiContext)>,
    mut editor: ResMut<Editor>,
    mut view: ResMut<View>,
    profile: Option<Res<Profile>>,
) {
    windows::show(Kind::Profiler, &mut canvases, 12, |ui| {
        let current = usize::from(view.game);
        let picked =
            ui.horizontal(|ui| theme::tabs(ui, "profiler source", current, &["Editor", "Game"]));
        if let Some(index) = picked.inner {
            view.game = index == 1;
            view.wait = 0.0;
        }
        ui.add_space(8.0);
        let snapshot = if view.game {
            view.from_game.as_ref()
        } else {
            profile.as_deref().map(Profile::snapshot)
        };
        match snapshot {
            Some(snapshot) if !snapshot.frames.is_empty() => body(ui, snapshot),
            _ => {
                let text = if view.game {
                    "Nothing measured: play the game from the editor to see its frames here."
                } else {
                    "Measuring the editor…"
                };
                ui.label(egui::RichText::new(text).weak());
            }
        }
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            editor.show_profiler = false;
        }
    });
}

fn body(ui: &mut egui::Ui, snapshot: &ProfileSnapshot) {
    let (mean, peak) = snapshot.frame_times();
    ui.horizontal(|ui| {
        stat(
            ui,
            "frames a second",
            format!("{:.0}", 1000.0 / mean.max(0.001)),
        );
        stat(ui, "mean", format!("{mean:.2} ms"));
        stat(
            ui,
            "1% slowest",
            format!("{:.2} ms", snapshot.slow_frame(0.01)),
        );
        stat(ui, "slowest", format!("{peak:.2} ms"));
        stat(ui, "entities", snapshot.entities.to_string());
    });
    ui.add_space(6.0);
    graph(ui, &snapshot.frames);
    ui.add_space(10.0);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        theme::section(ui, "Sections of the runtime");
        ui.label(
            egui::RichText::new(
                "From where a section starts to where it ends; what runs on other threads meanwhile counts too.",
            )
            .weak()
            .small(),
        );
        table(
            ui,
            "sections",
            ["section", "mean", "slowest", "of the frame"],
            snapshot.sections.iter().map(|section| {
                [
                    section.name.clone(),
                    format!("{:.3} ms", section.mean),
                    format!("{:.3} ms", section.peak),
                    format!("{:.1}%", 100.0 * section.mean / mean.max(0.001)),
                ]
            }),
        );
        if !snapshot.passes.is_empty() {
            ui.add_space(10.0);
            theme::section(ui, "Passes of the renderer");
            table(
                ui,
                "passes",
                ["pass", "cpu", "gpu", ""],
                snapshot.passes.iter().map(|pass| {
                    [
                        pass.name.clone(),
                        format!("{:.3} ms", pass.cpu),
                        pass.gpu.map_or_else(|| "–".to_owned(), |gpu| format!("{gpu:.3} ms")),
                        String::new(),
                    ]
                }),
            );
        }
    });
}

fn stat(ui: &mut egui::Ui, label: &str, value: String) {
    ui.vertical(|ui| {
        ui.label(theme::strong(value));
        ui.label(egui::RichText::new(label).weak().small());
    });
    ui.add_space(14.0);
}

/// A bar for each frame, with lines at 60 and 30 frames a second.
fn graph(ui: &mut egui::Ui, frames: &[f32]) {
    let size = egui::vec2(ui.available_width(), 110.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::BG);
    let top = frames.iter().copied().fold(GUIDES[0] * 1.25, f32::max);
    let height = |ms: f32| rect.bottom() - rect.height() * (ms / top).min(1.0);
    for (guide, label) in GUIDES.into_iter().zip(["60", "30"]) {
        if guide > top {
            continue;
        }
        let y = height(guide);
        painter.hline(rect.x_range(), y, egui::Stroke::new(1.0, theme::BORDER));
        painter.text(
            egui::pos2(rect.right() - 4.0, y - 2.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("{label} fps"),
            egui::FontId::proportional(10.0),
            theme::TEXT_WEAK,
        );
    }
    let width = rect.width() / profile::FRAMES as f32;
    // the newest frame stands at the right
    let start = rect.right() - width * frames.len() as f32;
    for (index, ms) in frames.iter().enumerate() {
        let color = if *ms > GUIDES[1] {
            theme::DANGER
        } else if *ms > GUIDES[0] * 1.05 {
            theme::WARN
        } else {
            theme::ACCENT
        };
        let x = start + width * index as f32;
        let bar = egui::Rect::from_min_max(
            egui::pos2(x, height(*ms)),
            egui::pos2(x + (width - 1.0).max(1.0), rect.bottom()),
        );
        painter.rect_filled(bar, 0.0, color);
    }
    if let Some(pointer) = response.hover_pos() {
        let index = ((pointer.x - start) / width).floor();
        if index >= 0.0
            && let Some(ms) = frames.get(index as usize)
        {
            response.on_hover_text(format!("{ms:.2} ms"));
        }
    }
}

fn table(ui: &mut egui::Ui, salt: &str, head: [&str; 4], rows: impl Iterator<Item = [String; 4]>) {
    egui::Grid::new(salt)
        .num_columns(4)
        .striped(true)
        .spacing([18.0, 4.0])
        .min_col_width(60.0)
        .show(ui, |ui| {
            for cell in head {
                ui.label(egui::RichText::new(cell).weak().small());
            }
            ui.end_row();
            for row in rows {
                let [name, rest @ ..] = row;
                ui.label(name);
                for cell in rest {
                    // monospace and padded, so the numbers stand right under each other
                    ui.label(egui::RichText::new(format!("{cell:>10}")).monospace());
                }
                ui.end_row();
            }
        });
}
