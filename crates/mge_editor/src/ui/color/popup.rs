//! The picker that opens from a swatch.

use bevy_egui::egui::{
    self, Color32, CornerRadius, DragValue, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
    containers::{Popup, PopupCloseBehavior},
    pos2,
};
use mge_format::Rgba;

use super::{Kind, checkers, convert, display, eyedropper, rgb_of, swatches};
use crate::theme;

const WIDTH: f32 = 236.0;
const HUE_WIDTH: f32 = 16.0;
const AREA_HEIGHT: f32 = 156.0;
const STRIP_HEIGHT: f32 = 14.0;
const GAP: f32 = 6.0;
const CELL: f32 = 16.0;
/// Vertices per edge of the gradients, a multiple of six to hit every primary hue.
const STEPS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Rgb,
    Hsv,
    Linear,
}

/// Per field state of an open picker.
#[derive(Debug, Clone)]
struct State {
    open: bool,
    /// Color when the picker opened, to compare and revert.
    before: Rgba,
    /// Hsv of the srgb color without intensity. Kept apart so hue and saturation
    /// survive while the color is black or gray.
    hsv: [f32; 3],
    /// The color `hsv` was taken from.
    synced: Option<Rgba>,
}

fn key(id: Id) -> Id {
    id.with("picker")
}

fn mode_key() -> Id {
    Id::new("color picker mode")
}

pub fn is_open(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|data| data.get_temp::<State>(key(id)))
        .is_some_and(|state| state.open)
}

/// Rgb split into what the controls show: srgb without intensity and the intensity.
#[derive(Debug, Clone, Copy)]
struct Parts {
    srgb: [f32; 3],
    intensity: f32,
}

impl Parts {
    fn of(color: Rgba) -> Self {
        let (base, intensity) = convert::split_hdr(rgb_of(color));
        Self {
            srgb: convert::to_srgb(base),
            intensity,
        }
    }

    fn linear(self) -> [f32; 3] {
        convert::to_linear(self.srgb).map(|c| c * self.intensity)
    }
}

impl State {
    /// Takes hsv from `color` unless it is the color the hsv already stands for.
    fn sync(&mut self, color: Rgba) {
        if self.synced == Some(color) {
            return;
        }
        let [hue, saturation, value] = convert::to_hsv(Parts::of(color).srgb);
        if value > 0.0 {
            if saturation > 0.0 {
                self.hsv[0] = hue;
            }
            self.hsv[1] = saturation;
        }
        self.hsv[2] = value;
        self.synced = Some(color);
    }

    fn apply_hsv(&mut self, color: &mut Rgba, kind: Kind) {
        let mut parts = Parts::of(*color);
        parts.srgb = convert::from_hsv(self.hsv);
        kind.assign(color, parts.linear(), None);
        self.synced = Some(*color);
    }
}

pub fn show(ui: &mut egui::Ui, id: Id, anchor: &egui::Response, color: &mut Rgba, kind: Kind) {
    let ctx = ui.ctx().clone();
    let mut state = ctx
        .data(|data| data.get_temp::<State>(key(id)))
        .unwrap_or(State {
            open: false,
            before: *color,
            hsv: [0.0; 3],
            synced: None,
        });
    if anchor.clicked() {
        state.open = !state.open;
        state.before = *color;
    }
    if !state.open {
        ctx.data_mut(|data| data.remove::<State>(key(id)));
        return;
    }
    state.sync(*color);

    // clicks of the eyedropper land outside but must not close the picker
    let close = if eyedropper::active(&ctx) {
        PopupCloseBehavior::IgnoreClicks
    } else {
        PopupCloseBehavior::CloseOnClickOutside
    };
    let mut open = true;
    Popup::new(id.with("popup"), ctx.clone(), anchor, ui.layer_id())
        .open_bool(&mut open)
        .close_behavior(close)
        .gap(4.0)
        .width(WIDTH)
        .show(|ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = Vec2::splat(GAP);
            body(ui, id, &mut state, color, kind);
        });
    state.open = open;
    if !open && *color != state.before {
        swatches::remember(&ctx, *color);
    }
    ctx.data_mut(|data| data.insert_temp(key(id), state));
}

fn body(ui: &mut egui::Ui, id: Id, state: &mut State, color: &mut Rgba, kind: Kind) {
    ui.horizontal(|ui| {
        let area = Vec2::new(WIDTH - HUE_WIDTH - GAP, AREA_HEIGHT);
        if saturation_value(ui, area, &mut state.hsv) {
            state.apply_hsv(color, kind);
        }
        if hue_strip(ui, Vec2::new(HUE_WIDTH, AREA_HEIGHT), &mut state.hsv) {
            state.apply_hsv(color, kind);
        }
    });
    if kind.alpha {
        let mut alpha = color.0[3];
        if alpha_strip(ui, Vec2::new(WIDTH, STRIP_HEIGHT), *color, &mut alpha) {
            color.0[3] = alpha;
        }
    }

    ui.horizontal(|ui| {
        compare(ui, state, color);
        let pick = ui
            .add_sized(
                Vec2::new(28.0, 24.0),
                egui::Button::new(egui::RichText::new(theme::icon::EYEDROPPER).size(15.0)),
            )
            .on_hover_text("Pick a color from the screen");
        if pick.clicked() {
            eyedropper::start(ui.ctx(), id);
        }
        let size = Vec2::new(ui.available_width(), 24.0);
        super::hex_field(ui, id.with("popup hex"), size, color, kind);
    });

    if kind.hdr {
        let mut parts = Parts::of(*color);
        let changed = channel(ui, "Intensity", |ui| {
            ui.add(
                DragValue::new(&mut parts.intensity)
                    .range(0.0..=10_000.0)
                    .speed(0.02)
                    .max_decimals(3),
            )
        });
        if changed {
            kind.assign(color, parts.linear(), None);
        }
    }

    modes(ui, state, color, kind);
    swatch_lists(ui, color, kind);
}

/// The color when the picker opened next to the current one. Clicking the old one restores it.
fn compare(ui: &mut egui::Ui, state: &mut State, color: &mut Rgba) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(56.0, 24.0), Sense::click());
    let painter = ui.painter();
    let old = Rect::from_min_max(rect.min, pos2(rect.center().x, rect.max.y));
    let new = Rect::from_min_max(pos2(rect.center().x, rect.min.y), rect.max);
    for (half, shown) in [(old, state.before), (new, *color)] {
        checkers(painter, half, 4.0);
        painter.rect_filled(half, CornerRadius::ZERO, display(shown, shown.0[3]));
    }
    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Outside,
    );
    let response = response.on_hover_text("Before and now, click to restore the color from before");
    if response.clicked() {
        *color = state.before;
    }
}

fn marker(painter: &egui::Painter, center: Pos2, radius: f32, fill: Color32) {
    painter.circle(center, radius, fill, Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(
        center,
        radius + 1.5,
        Stroke::new(1.0, Color32::from_black_alpha(160)),
    );
}

fn srgb32([r, g, b]: [f32; 3]) -> Color32 {
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(byte(r), byte(g), byte(b))
}

/// Saturation to the right, value upwards.
fn saturation_value(ui: &mut egui::Ui, size: Vec2, hsv: &mut [f32; 3]) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut changed = false;
    if let Some(pointer) = response.interact_pointer_pos() {
        hsv[1] = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        hsv[2] = ((rect.bottom() - pointer.y) / rect.height()).clamp(0.0, 1.0);
        changed = true;
    }
    let mut mesh = egui::Mesh::default();
    for row in 0..=STEPS {
        for column in 0..=STEPS {
            let s = column as f32 / STEPS as f32;
            let v = 1.0 - row as f32 / STEPS as f32;
            let pos = pos2(
                rect.left() + s * rect.width(),
                rect.top() + (1.0 - v) * rect.height(),
            );
            mesh.colored_vertex(pos, srgb32(convert::from_hsv([hsv[0], s, v])));
            if row < STEPS && column < STEPS {
                let corner = (row * (STEPS + 1) + column) as u32;
                let below = corner + STEPS as u32 + 1;
                mesh.add_triangle(corner, corner + 1, below);
                mesh.add_triangle(corner + 1, below, below + 1);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Outside,
    );
    let center = pos2(
        rect.left() + hsv[1] * rect.width(),
        rect.bottom() - hsv[2] * rect.height(),
    );
    marker(ui.painter(), center, 6.0, srgb32(convert::from_hsv(*hsv)));
    changed
}

/// Hue from top to bottom.
fn hue_strip(ui: &mut egui::Ui, size: Vec2, hsv: &mut [f32; 3]) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut changed = false;
    if let Some(pointer) = response.interact_pointer_pos() {
        hsv[0] = ((pointer.y - rect.top()) / rect.height()).clamp(0.0, 0.9999);
        changed = true;
    }
    let mut mesh = egui::Mesh::default();
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        let y = rect.top() + t * rect.height();
        let color = srgb32(convert::from_hsv([t, 1.0, 1.0]));
        mesh.colored_vertex(pos2(rect.left(), y), color);
        mesh.colored_vertex(pos2(rect.right(), y), color);
        if step < STEPS {
            let i = (step * 2) as u32;
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i + 1, i + 2, i + 3);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Outside,
    );
    let y = rect.top() + hsv[0] * rect.height();
    let handle = Rect::from_center_size(pos2(rect.center().x, y), Vec2::new(size.x + 4.0, 5.0));
    ui.painter().rect(
        handle,
        CornerRadius::same(2),
        srgb32(convert::from_hsv([hsv[0], 1.0, 1.0])),
        Stroke::new(1.5, Color32::WHITE),
        StrokeKind::Middle,
    );
    changed
}

fn alpha_strip(ui: &mut egui::Ui, size: Vec2, color: Rgba, alpha: &mut f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut changed = false;
    if let Some(pointer) = response.interact_pointer_pos() {
        *alpha = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        changed = true;
    }
    checkers(ui.painter(), rect, rect.height() / 2.0);
    let mut mesh = egui::Mesh::default();
    for (index, x) in [rect.left(), rect.right()].into_iter().enumerate() {
        let shown = display(color, index as f32);
        mesh.colored_vertex(pos2(x, rect.top()), shown);
        mesh.colored_vertex(pos2(x, rect.bottom()), shown);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Outside,
    );
    let x = rect.left() + *alpha * rect.width();
    let handle = Rect::from_center_size(pos2(x, rect.center().y), Vec2::new(5.0, size.y + 4.0));
    ui.painter().rect(
        handle,
        CornerRadius::same(2),
        display(color, 1.0),
        Stroke::new(1.5, Color32::WHITE),
        StrokeKind::Middle,
    );
    changed
}

/// A label and a control filling the rest of the row.
fn channel(
    ui: &mut egui::Ui,
    label: &str,
    control: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> bool {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(58.0, 22.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.0),
            theme::TEXT_WEAK,
        );
        ui.spacing_mut().interact_size.x = ui.available_width();
        let mut changed = false;
        ui.allocate_ui(Vec2::new(ui.available_width(), 22.0), |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().interact_size.x = ui.available_width();
            changed = control(ui).changed();
        });
        changed
    })
    .inner
}

fn modes(ui: &mut egui::Ui, state: &mut State, color: &mut Rgba, kind: Kind) {
    let mut mode = ui
        .data(|data| data.get_temp::<Mode>(mode_key()))
        .unwrap_or_default();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let width = (ui.available_width() - 4.0) / 3.0;
        for (choice, label) in [
            (Mode::Rgb, "RGB"),
            (Mode::Hsv, "HSV"),
            (Mode::Linear, "Linear"),
        ] {
            let button = egui::Button::selectable(mode == choice, label);
            if ui.add_sized(Vec2::new(width, 22.0), button).clicked() {
                mode = choice;
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(mode_key(), mode));

    let mut parts = Parts::of(*color);
    match mode {
        Mode::Rgb => {
            let mut bytes = parts.srgb.map(|c| (c * 255.0).round());
            let mut changed = false;
            for (index, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
                changed |= channel(ui, label, |ui| {
                    ui.add(drag(&mut bytes[index], 255.0, 0.5, 0, ""))
                });
            }
            if changed {
                parts.srgb = bytes.map(|c| c.round() / 255.0);
                kind.assign(color, parts.linear(), None);
            }
            if kind.alpha {
                let mut alpha = (color.0[3] * 255.0).round();
                if channel(ui, "Alpha", |ui| {
                    ui.add(drag(&mut alpha, 255.0, 0.5, 0, ""))
                }) {
                    color.0[3] = alpha.round() / 255.0;
                }
            }
        }
        Mode::Hsv => {
            let mut shown = [
                state.hsv[0] * 360.0,
                state.hsv[1] * 100.0,
                state.hsv[2] * 100.0,
            ];
            let mut changed = false;
            let rows = [
                ("Hue", 360.0, "°"),
                ("Saturation", 100.0, "%"),
                ("Value", 100.0, "%"),
            ];
            for (index, (label, max, suffix)) in rows.into_iter().enumerate() {
                changed |= channel(ui, label, |ui| {
                    ui.add(drag(&mut shown[index], max, 0.5, 1, suffix))
                });
            }
            if changed {
                state.hsv = [
                    (shown[0] / 360.0).clamp(0.0, 0.9999),
                    shown[1] / 100.0,
                    shown[2] / 100.0,
                ];
                state.apply_hsv(color, kind);
            }
            if kind.alpha {
                let mut alpha = color.0[3] * 100.0;
                if channel(ui, "Alpha", |ui| {
                    ui.add(drag(&mut alpha, 100.0, 0.5, 1, "%"))
                }) {
                    color.0[3] = alpha / 100.0;
                }
            }
        }
        Mode::Linear => {
            let max = if kind.hdr { 100_000.0 } else { 1.0 };
            let mut linear = rgb_of(*color);
            let mut changed = false;
            for (index, label) in ["Red", "Green", "Blue"].into_iter().enumerate() {
                changed |= channel(ui, label, |ui| {
                    ui.add(drag(&mut linear[index], max, 0.002, 4, ""))
                });
            }
            if changed {
                kind.assign(color, linear, None);
            }
            if kind.alpha {
                let mut alpha = color.0[3];
                if channel(ui, "Alpha", |ui| {
                    ui.add(drag(&mut alpha, 1.0, 0.002, 4, ""))
                }) {
                    color.0[3] = alpha;
                }
            }
        }
    }
}

fn drag<'a>(
    value: &'a mut f32,
    max: f64,
    speed: f64,
    decimals: usize,
    suffix: &str,
) -> DragValue<'a> {
    DragValue::new(value)
        .range(0.0..=max)
        .speed(speed)
        .max_decimals(decimals)
        .suffix(suffix.to_owned())
}

/// Recent colors and the palette. Clicking one applies it.
fn swatch_lists(ui: &mut egui::Ui, color: &mut Rgba, kind: Kind) {
    let lists = swatches::get(ui.ctx());
    theme::section(ui, "recent");
    if lists.recent.is_empty() {
        hint(ui, "Colors you set show up here.");
    } else {
        grid(ui, &lists.recent, color, kind, |_, _| {});
    }

    ui.horizontal(|ui| {
        let header = ui.available_width() - 26.0;
        ui.allocate_ui(Vec2::new(header, 24.0), |ui| {
            theme::section(ui, "palette");
        });
        let add = ui
            .add_sized(
                Vec2::new(20.0, 20.0),
                egui::Button::new(egui::RichText::new(theme::icon::PLUS).size(13.0)).frame(false),
            )
            .on_hover_text("Save the current color in the palette");
        if add.clicked() {
            swatches::save(ui.ctx(), *color);
        }
    });
    if lists.palette.is_empty() {
        hint(ui, "Save colors with +, right click one to remove it.");
    } else {
        grid(ui, &lists.palette, color, kind, |ui, index| {
            swatches::forget(ui.ctx(), index);
        });
    }
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(11.5).color(theme::TEXT_WEAK));
}

/// Small swatches in rows. `remove` runs on a right click.
fn grid(
    ui: &mut egui::Ui,
    colors: &[Rgba],
    color: &mut Rgba,
    kind: Kind,
    remove: impl Fn(&mut egui::Ui, usize),
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        for (index, swatch) in colors.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(CELL), Sense::click());
            let painter = ui.painter();
            if kind.alpha && swatch.0[3] < 1.0 {
                checkers(painter, rect, CELL / 2.0);
            }
            let shown = if kind.alpha { swatch.0[3] } else { 1.0 };
            painter.rect_filled(rect, CornerRadius::same(3), display(*swatch, shown));
            let current = swatch == color;
            let stroke = if current || response.hovered() {
                Stroke::new(1.5, Color32::WHITE)
            } else {
                Stroke::new(1.0, Color32::from_black_alpha(120))
            };
            painter.rect_stroke(rect, CornerRadius::same(3), stroke, StrokeKind::Outside);
            let response = response.on_hover_text(
                egui::RichText::new(
                    super::Kind {
                        alpha: true,
                        hdr: true,
                    }
                    .copy_text(*swatch),
                )
                .monospace(),
            );
            if response.clicked() {
                kind.assign(color, rgb_of(*swatch), Some(swatch.0[3]));
            }
            if response.secondary_clicked() {
                remove(ui, index);
            }
        }
    });
}
