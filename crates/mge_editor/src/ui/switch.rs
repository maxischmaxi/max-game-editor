//! Opening another project: a second editor loads it in the background while
//! this one stays on screen with its progress, and hands over once the new
//! window is drawn.

use std::path::PathBuf;

use bevy::{prelude::*, window::RequestRedraw};
use bevy_egui::egui;

use crate::{
    handoff::{Event, Loader, Report},
    recent::{self, display_name},
    state::Editor,
    theme,
};

/// The editor that loads the next project, while it does.
#[derive(Resource, Default)]
pub struct Switch(Option<Loading>);

pub struct Loading {
    path: PathBuf,
    loader: Loader,
    progress: f32,
    label: String,
}

impl Switch {
    pub fn active(&self) -> bool {
        self.0.is_some()
    }

    /// Starts loading `path` in another editor.
    pub fn start(&mut self, path: PathBuf) -> std::io::Result<()> {
        let loader = Loader::start(&path, None)?;
        self.0 = Some(Loading {
            path,
            loader,
            progress: 0.0,
            label: "Starting editor".into(),
        });
        Ok(())
    }

    /// Stops the editor that was loading, this one stays.
    fn cancel(&mut self) {
        // dropping the loader ends its editor
        self.0 = None;
    }
}

/// Follows the loading editor: ends this one once it is shown.
pub fn track(
    mut switch: ResMut<Switch>,
    mut editor: ResMut<Editor>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(loading) = &mut switch.0 else {
        return;
    };
    // the reports arrive without an event of the window
    redraw.write(RequestRedraw);
    let mut failure = None;
    let mut shown = false;
    for event in loading.loader.poll() {
        match event {
            Event::Report(Report::Stage { progress, label }) => {
                loading.progress = loading.progress.max(progress);
                loading.label = label;
            }
            Event::Report(Report::Ready) => {
                loading.progress = 1.0;
                loading.label = "Opening editor".into();
            }
            Event::Report(Report::Shown) => shown = true,
            Event::Report(Report::Error(text)) => failure = Some(text),
            Event::Exited(code) => {
                failure.get_or_insert_with(|| match code {
                    Some(code) => format!("the editor stopped with exit code {code}"),
                    None => "the editor stopped unexpectedly".into(),
                });
            }
        }
    }
    if shown {
        // the new window is on screen, this process only waits for it from now on
        if let Some(loading) = switch.0.take()
            && let Some(child) = loading.loader.into_child()
        {
            recent::adopt(child);
        }
        exit.write(AppExit::Success);
    } else if let Some(message) = failure
        && let Some(loading) = switch.0.take()
    {
        editor.status = format!("could not open {}: {message}", loading.path.display());
    }
}

/// Covers the editor while the next project loads.
pub fn overlay(ctx: &egui::Context, switch: &mut Switch) {
    let Some(loading) = &switch.0 else {
        return;
    };
    let screen = ctx.viewport_rect();
    egui::Area::new("switch shade".into())
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter()
                .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(140));
            // takes the clicks meant for what lies below
            ui.allocate_rect(screen, egui::Sense::click_and_drag());
        });
    let mut cancel = false;
    egui::Area::new("switch progress".into())
        .order(egui::Order::Tooltip)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            let card = egui::Frame::new()
                .fill(theme::PANEL)
                .stroke(egui::Stroke::new(1.0, theme::BORDER))
                .corner_radius(theme::RADIUS)
                .inner_margin(16);
            card.show(ui, |ui| {
                ui.set_width(360.0);
                ui.label(
                    egui::RichText::new(format!("Opening {}", display_name(&loading.path)))
                        .strong(),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::ProgressBar::new(loading.progress)
                        .desired_width(ui.available_width())
                        .desired_height(6.0),
                );
                ui.add_space(4.0);
                ui.label(egui::RichText::new(&loading.label).color(theme::TEXT_WEAK));
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    cancel = ui.button("Cancel").clicked();
                });
            });
        });
    if cancel {
        switch.cancel();
    }
}
