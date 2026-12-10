//! Color field used for every color of the editor: a swatch, an editable hex text
//! and a picker popup with numeric channels, swatches and an eyedropper.
//!
//! ```ignore
//! ui.add(ColorField::new(&mut light.color).alpha(false));
//! ```

mod convert;
mod eyedropper;
mod popup;
mod swatches;

use bevy::prelude::*;
use bevy_egui::{
    EguiClipboard, EguiContexts,
    egui::{self, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Vec2},
};
use mge_format::Rgba;

use crate::{state::Editor, theme};

pub use eyedropper::{active as picking, capture, overlay};

const SWATCH_WIDTH: f32 = 44.0;

/// Edits a linear color.
#[must_use = "add it with `ui.add`"]
pub struct ColorField<'a> {
    color: &'a mut Rgba,
    alpha: bool,
    hdr: bool,
}

impl<'a> ColorField<'a> {
    pub fn new(color: &'a mut Rgba) -> Self {
        Self {
            color,
            alpha: true,
            hdr: false,
        }
    }

    /// Whether the alpha channel is shown and edited, on by default.
    pub fn alpha(mut self, alpha: bool) -> Self {
        self.alpha = alpha;
        self
    }

    /// Allows channels above one, edited as a color and an intensity.
    pub fn hdr(mut self, hdr: bool) -> Self {
        self.hdr = hdr;
        self
    }
}

/// How a field treats the color it edits.
#[derive(Debug, Clone, Copy)]
struct Kind {
    alpha: bool,
    hdr: bool,
}

impl Kind {
    /// Writes `rgb` (linear) and, when given and edited, the alpha.
    fn assign(self, color: &mut Rgba, rgb: [f32; 3], alpha: Option<f32>) {
        let rgb = if self.hdr {
            rgb.map(|c| c.max(0.0))
        } else {
            rgb.map(|c| c.clamp(0.0, 1.0))
        };
        let alpha = match alpha {
            Some(alpha) if self.alpha => alpha.clamp(0.0, 1.0),
            _ => color.0[3],
        };
        color.0 = [rgb[0], rgb[1], rgb[2], alpha];
    }

    /// Applies a color read from text. Plain colors keep the intensity of an hdr field.
    fn assign_parsed(self, color: &mut Rgba, parsed: convert::Parsed) {
        let mut rgb = parsed.rgb;
        if self.hdr && rgb.iter().all(|c| *c <= 1.0) {
            let (_, intensity) = convert::split_hdr(rgb_of(*color));
            rgb = rgb.map(|c| c * intensity);
        }
        self.assign(color, rgb, parsed.alpha);
    }

    /// Text put on the clipboard: hex, or linear floats when hdr values would get lost.
    fn copy_text(self, color: Rgba) -> String {
        if convert::split_hdr(rgb_of(color)).1 > 1.0 {
            convert::floats(color.0, self.alpha)
        } else {
            convert::hex(color.0, self.alpha)
        }
    }
}

fn rgb_of(color: Rgba) -> [f32; 3] {
    [color.0[0], color.0[1], color.0[2]]
}

/// The color shown on screen, without intensity.
fn display(color: Rgba, alpha: f32) -> Color32 {
    let ([r, g, b], _) = convert::split_hdr(rgb_of(color));
    egui::Rgba::from_rgba_unmultiplied(r, g, b, alpha).into()
}

impl egui::Widget for ColorField<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let ColorField { color, alpha, hdr } = self;
        let kind = Kind { alpha, hdr };
        let before = *color;
        let height = ui.spacing().interact_size.y;
        let width = SWATCH_WIDTH.min(ui.available_width() * 0.4);
        let (rect, mut response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        let id = response.id;

        receive(ui.ctx(), id, color, kind);
        if response.hovered() {
            claim_shortcuts(ui.ctx());
            shortcuts(ui, color, kind);
        }
        let open = popup::is_open(ui.ctx(), id);
        let hover =
            ui.ctx()
                .animate_bool_with_time(id.with("hover"), response.hovered() || open, 0.1);
        paint_swatch(ui.painter(), rect, *color, kind, hover);

        response.context_menu(|ui| menu(ui, id, color, kind));
        let copy_width = theme::CONTROL + ui.spacing().item_spacing.x;
        let size = Vec2::new((ui.available_width() - copy_width).max(40.0), height);
        hex_field(ui, id.with("hex"), size, color, kind);
        if theme::icon_button(ui, theme::icon::COPY, "Copy the color").clicked() {
            ui.ctx().copy_text(kind.copy_text(*color));
        }
        popup::show(ui, id, &response, color, kind);

        if *color != before {
            response.mark_changed();
        }
        response
    }
}

/// Swatch with the opaque color on the left and the alpha over checkers on the right.
fn paint_swatch(painter: &egui::Painter, rect: Rect, color: Rgba, kind: Kind, hover: f32) {
    let radius = CornerRadius::same(theme::RADIUS - 2);
    let inner = rect.shrink(1.0);
    let transparent = kind.alpha && color.0[3] < 1.0;
    if transparent {
        let right = Rect::from_min_max(egui::pos2(inner.center().x, inner.top()), inner.max);
        painter.rect_filled(inner, radius, display(color, 1.0));
        checkers(&painter.with_clip_rect(right), right, 5.0);
        painter.rect_filled(right, CornerRadius::ZERO, display(color, color.0[3]));
    } else {
        painter.rect_filled(inner, radius, display(color, 1.0));
    }
    let (_, intensity) = convert::split_hdr(rgb_of(color));
    if intensity > 1.0 {
        let text = format!("×{}", short(intensity));
        let galley = painter.layout_no_wrap(text, egui::FontId::monospace(9.5), Color32::WHITE);
        let pos = inner.right_bottom() - galley.size() - Vec2::new(3.0, 2.0);
        let back = Rect::from_min_size(pos, galley.size()).expand2(Vec2::new(2.0, 0.0));
        painter.rect_filled(back, CornerRadius::same(2), Color32::from_black_alpha(170));
        painter.galley(pos, galley, Color32::WHITE);
    }
    let border = theme::BORDER.lerp_to_gamma(theme::ACCENT, hover);
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::RADIUS - 1),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
}

/// Number with up to two decimals, without trailing zeros.
fn short(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Checker pattern behind transparent colors.
fn checkers(painter: &egui::Painter, rect: Rect, size: f32) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_gray(150));
    let mut mesh = egui::Mesh::default();
    let columns = (rect.width() / size).ceil() as i32;
    let rows = (rect.height() / size).ceil() as i32;
    for row in 0..rows {
        for column in (row % 2..columns).step_by(2) {
            let min = rect.min + Vec2::new(column as f32, row as f32) * size;
            let cell = Rect::from_min_size(min, Vec2::splat(size)).intersect(rect);
            mesh.add_colored_rect(cell, Color32::from_gray(90));
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Applies colors that arrived for the field `id`: picked from the screen or pasted.
fn receive(ctx: &egui::Context, id: Id, color: &mut Rgba, kind: Kind) {
    let (picked, pasted) = ctx.data_mut(|data| {
        (
            data.remove_temp::<[f32; 3]>(id.with("picked")),
            data.remove_temp::<String>(id.with("pasted")),
        )
    });
    if let Some(rgb) = picked {
        kind.assign(color, rgb, None);
        swatches::remember(ctx, *color);
    }
    if let Some(parsed) = pasted.as_deref().and_then(convert::parse) {
        kind.assign_parsed(color, parsed);
        swatches::remember(ctx, *color);
    }
}

fn claim_key() -> Id {
    Id::new("color field hovered")
}

/// Keeps ctrl+c and ctrl+v from the editor while a swatch is hovered.
fn claim_shortcuts(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(claim_key(), true));
}

/// Whether a swatch was hovered last pass, and forgets it.
pub fn take_shortcuts(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(claim_key()))
        .unwrap_or(false)
}

/// Ctrl+c and ctrl+v over a swatch.
fn shortcuts(ui: &egui::Ui, color: &mut Rgba, kind: Kind) {
    let (copy, pasted) = ui.input(|input| {
        let command = input.modifiers.command;
        let pasted = (command && input.key_pressed(Key::V))
            .then(|| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Text(text) | egui::Event::Paste(text) => Some(text.clone()),
                    _ => None,
                })
            })
            .flatten();
        (command && input.key_pressed(Key::C), pasted)
    });
    if copy {
        ui.ctx().copy_text(kind.copy_text(*color));
    }
    if let Some(parsed) = pasted.as_deref().and_then(convert::parse) {
        kind.assign_parsed(color, parsed);
        swatches::remember(ui.ctx(), *color);
    }
}

fn paste_key() -> Id {
    Id::new("color paste request")
}

fn menu(ui: &mut egui::Ui, id: Id, color: &mut Rgba, kind: Kind) {
    let item = |ui: &mut egui::Ui, icon: &str, text: &str, value: String| {
        let response = ui.add(
            egui::Button::new(theme::with_icon(icon, text, theme::TEXT)).right_text(
                egui::RichText::new(&value)
                    .monospace()
                    .color(theme::TEXT_WEAK),
            ),
        );
        if response.clicked() {
            ui.ctx().copy_text(value);
        }
    };
    item(
        ui,
        theme::icon::COPY,
        "Copy hex",
        convert::hex(color.0, kind.alpha),
    );
    item(
        ui,
        theme::icon::COPY,
        "Copy rgb",
        convert::css(color.0, kind.alpha),
    );
    item(
        ui,
        theme::icon::COPY,
        "Copy linear",
        convert::floats(color.0, kind.alpha),
    );
    let paste = egui::Button::new(theme::with_icon(
        theme::icon::CLIPBOARD_TEXT,
        "Paste",
        theme::TEXT,
    ))
    .shortcut_text("Ctrl+V");
    if ui.add(paste).clicked() {
        // the clipboard is read by `service` before the next pass
        ui.ctx().data_mut(|data| data.insert_temp(paste_key(), id));
    }
    ui.separator();
    let pick = egui::Button::new(theme::with_icon(
        theme::icon::EYEDROPPER,
        "Pick from screen",
        theme::TEXT,
    ));
    if ui.add(pick).clicked() {
        eyedropper::start(ui.ctx(), id);
    }
    let save = egui::Button::new(theme::with_icon(
        theme::icon::SWATCHES,
        "Add to palette",
        theme::TEXT,
    ));
    if ui.add(save).clicked() {
        swatches::save(ui.ctx(), *color);
    }
}

/// Hex text of the color, applied on enter or when focus leaves.
/// Accepts every format `convert::parse` reads, so pasted css or floats work too.
fn hex_field(ui: &mut egui::Ui, id: Id, size: Vec2, color: &mut Rgba, kind: Kind) {
    let shown = {
        let (base, _) = convert::split_hdr(rgb_of(*color));
        convert::hex([base[0], base[1], base[2], color.0[3]], kind.alpha)
    };
    let mut text = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_else(|| shown.clone());
    let response = ui.add_sized(
        size,
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .horizontal_align(egui::Align::Center)
            .vertical_align(egui::Align::Center)
            .char_limit(64),
    );
    let parsed = convert::parse(&text);
    if response.has_focus() {
        if parsed.is_none() {
            ui.painter().rect_stroke(
                response.rect,
                CornerRadius::same(theme::RADIUS),
                Stroke::new(1.0, theme::DANGER),
                StrokeKind::Inside,
            );
        }
        ui.data_mut(|data| data.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|data| data.remove::<String>(id));
    }
    let cancelled = ui.input(|input| input.key_pressed(Key::Escape));
    // text left as it was shown keeps the color, which may be finer than hex
    if response.lost_focus()
        && !cancelled
        && text != shown
        && let Some(parsed) = parsed
    {
        let old = *color;
        kind.assign_parsed(color, parsed);
        if *color != old {
            swatches::remember(ui.ctx(), *color);
        }
    }
}

/// Moves swatches between the settings and the fields, and reads the clipboard for paste requests.
pub fn service(
    mut contexts: EguiContexts,
    mut editor: ResMut<Editor>,
    mut clipboard: ResMut<EguiClipboard>,
    mut synced: Local<Option<swatches::Swatches>>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let settings = &mut editor.settings;
    let stored = swatches::Swatches {
        recent: settings.recent_colors.clone(),
        palette: settings.color_palette.clone(),
    };
    let live = swatches::get(ctx);
    match synced.as_ref() {
        // the fields changed something since the last pass
        Some(last) if *last != live => {
            settings.recent_colors = live.recent.clone();
            settings.color_palette = live.palette.clone();
            *synced = Some(live);
        }
        Some(last) if *last == stored => {}
        _ => {
            swatches::set(ctx, stored.clone());
            *synced = Some(stored);
        }
    }

    let target = ctx.data_mut(|data| {
        let target = data.get_temp::<Id>(paste_key());
        data.remove::<Id>(paste_key());
        target
    });
    if let Some(target) = target
        && let Some(text) = clipboard.get_text()
    {
        ctx.data_mut(|data| data.insert_temp(target.with("pasted"), text));
    }
    Ok(())
}
