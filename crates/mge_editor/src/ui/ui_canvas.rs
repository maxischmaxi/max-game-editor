//! Shows the open interface as the game draws it and lets nodes be picked,
//! moved and resized on it.

use bevy::math::{Rect, UVec2, Vec2};
use bevy_egui::egui::{self, Color32, Sense, Stroke, StrokeKind};
use mge_format::UiSize;

use crate::state::Editor;
use crate::theme::{self, icon};
use crate::ui_edit::{self, Forced, Zoom};
use mge_runtime::input::Device;

/// Sizes the interface can be looked at in.
const RESOLUTIONS: [(&str, UVec2); 5] = [
    ("1920 x 1080", UVec2::new(1920, 1080)),
    ("1280 x 720", UVec2::new(1280, 720)),
    ("2560 x 1440", UVec2::new(2560, 1440)),
    ("3440 x 1440", UVec2::new(3440, 1440)),
    ("1080 x 1920", UVec2::new(1080, 1920)),
];

/// Side of a resize handle on the screen.
const HANDLE: f32 = 6.0;

/// What a drag on the canvas holds on to.
#[derive(Clone, Copy)]
enum Grab {
    /// The anchor offset the drag started with.
    Move(Vec2),
    /// The handle as signs and the size the drag started with.
    Resize(Vec2, Vec2),
}

pub fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.ui_doc() else {
        ui.weak("no interface open");
        return;
    };
    ui.label(egui::RichText::new(&doc.name).color(theme::TEXT_STRONG));
    theme::divider(ui);
    let edit = &mut editor.ui_edit;
    let current = match edit.resolution {
        None => "Window".to_owned(),
        Some(size) => format!("{} x {}", size.x, size.y),
    };
    egui::ComboBox::from_id_salt("ui resolution")
        .width(104.0)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (label, size) in RESOLUTIONS {
                ui.selectable_value(&mut edit.resolution, Some(size), label);
            }
            ui.selectable_value(&mut edit.resolution, None, "Window");
        });
    if ui
        .selectable_label(edit.zoom == Zoom::Fit, "Fit")
        .on_hover_text("as large as the panel allows")
        .clicked()
    {
        edit.zoom = Zoom::Fit;
    }
    if ui
        .selectable_label(edit.zoom == Zoom::Factor(1.0), "100 %")
        .on_hover_text("a pixel of the interface is a pixel of the screen")
        .clicked()
    {
        edit.zoom = Zoom::Factor(1.0);
    }
    theme::icon_toggle(
        ui,
        &mut edit.show_bounds,
        icon::BOUNDING_BOX,
        "Show the bounds of every node",
    );
    theme::divider(ui);
    let states = [
        (Forced::Normal, icon::CURSOR, "the selected node as it is"),
        (
            Forced::Hovered,
            icon::HAND_POINTING,
            "the selected node hovered",
        ),
        (Forced::Pressed, icon::HAND_TAP, "the selected node pressed"),
        (
            Forced::Disabled,
            icon::PROHIBIT,
            "the selected node disabled",
        ),
        (
            Forced::Focused,
            icon::CROSSHAIR,
            "the selected node as a gamepad points at it",
        ),
    ];
    let shown: Vec<(&str, &str)> = states.iter().map(|(_, icon, tip)| (*icon, *tip)).collect();
    let now = states.iter().position(|(state, ..)| *state == edit.forced);
    if let Some(picked) = theme::segmented(ui, "ui forced", now.unwrap_or(0), &shown) {
        edit.forced = states[picked].0;
    }
    theme::divider(ui);
    let devices = [
        (icon::KEYBOARD, "bindings as on keyboard and mouse"),
        (icon::GAME_CONTROLLER, "bindings as on a gamepad"),
    ];
    let now = (edit.device == Device::Gamepad) as usize;
    if let Some(picked) = theme::segmented(ui, "ui device", now, &devices) {
        edit.device = [Device::KeyboardMouse, Device::Gamepad][picked];
    }
}

/// The handles of a rect: their signs and where they are.
fn handles(rect: egui::Rect, wide: bool, high: bool) -> Vec<(Vec2, egui::Rect)> {
    let mut found = Vec::new();
    for y in [-1.0, 0.0, 1.0] {
        for x in [-1.0, 0.0, 1.0] {
            if (x == 0.0 && y == 0.0) || (x != 0.0 && !wide) || (y != 0.0 && !high) {
                continue;
            }
            let center = rect.center() + egui::vec2(x, y) * rect.size() / 2.0;
            found.push((
                Vec2::new(x, y),
                egui::Rect::from_center_size(center, egui::Vec2::splat(HANDLE)),
            ));
        }
    }
    found
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let panel = ui.available_size();
    editor.ui_stage.panel = Vec2::new(panel.x, panel.y);
    let Some(doc) = editor.ui_doc() else {
        ui.centered_and_justified(|ui| ui.weak("open an interface from the asset browser"));
        return;
    };
    let shown = &editor.ui_stage;
    let (Some(texture), true) = (shown.texture, shown.size.min_element() > 0) else {
        return;
    };
    let size = egui::vec2(shown.size.x as f32, shown.size.y as f32);
    let factor = match editor.ui_edit.zoom {
        Zoom::Fit => (panel.x / size.x).min(panel.y / size.y).max(0.01),
        Zoom::Factor(factor) => factor,
    };
    let display = size * factor;
    let def = &doc.def;
    let selected = editor.ui_edit.node;
    let bounds = editor.ui_edit.show_bounds;
    let scale = shown.scale.max(0.001) * factor;
    let rects = &shown.rects;
    let mut select: Option<Option<u32>> = None;
    let mut moved: Option<Vec2> = None;
    let mut sized: Option<Vec2> = None;

    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        let (area, response) = ui.allocate_exact_size(display.max(panel), Sense::click_and_drag());
        let image = egui::Rect::from_center_size(area.center(), display);
        let painter = ui.painter_at(area);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(texture, image, uv, Color32::WHITE);
        painter.rect_stroke(
            image,
            0.0,
            Stroke::new(1.0, theme::BORDER),
            StrokeKind::Outside,
        );
        if def.nodes.is_empty() {
            painter.text(
                image.center(),
                egui::Align2::CENTER_CENTER,
                "add a node to start",
                egui::FontId::proportional(13.0),
                theme::TEXT_WEAK,
            );
        }
        let on_screen = |rect: &Rect| {
            egui::Rect::from_min_max(
                image.min + egui::vec2(rect.min.x, rect.min.y) * factor,
                image.min + egui::vec2(rect.max.x, rect.max.y) * factor,
            )
        };
        let in_image = |pos: egui::Pos2| {
            let at = (pos - image.min) / factor;
            Vec2::new(at.x, at.y)
        };
        let rect_of = |id: u32| {
            rects
                .iter()
                .find(|(other, _)| *other == id)
                .map(|(_, rect)| rect)
        };
        let outline = |rect: egui::Rect, width: f32, color: Color32| {
            painter.rect_stroke(rect, 0.0, Stroke::new(width, color), StrokeKind::Inside);
        };

        if bounds {
            for (_, rect) in rects {
                outline(on_screen(rect), 1.0, theme::BORDER);
            }
        }
        let pointer = response.hover_pos().filter(|pos| image.contains(*pos));
        let dragging = response.dragged();
        if let Some(pos) = pointer
            && !dragging
            && let Some(id) = ui_edit::pick(def, rects, in_image(pos), None)
            && Some(id) != selected
            && let Some(rect) = rect_of(id)
        {
            outline(on_screen(rect), 1.0, theme::TEXT_WEAK);
        }

        let node = selected.and_then(|id| def.node(id));
        let mut grips = Vec::new();
        if let Some(node) = node {
            if let Some(rect) = node.parent.and_then(rect_of) {
                outline(on_screen(rect), 1.0, theme::ACCENT_SOFT);
            }
            if let Some(rect) = rect_of(node.id) {
                let rect = on_screen(rect);
                // the padding as a band along the inside
                let pad = node.layout.padding;
                let band = theme::ACCENT.gamma_multiply(0.18);
                let (left, right) = (pad.left * scale, pad.right * scale);
                let (top, bottom) = (pad.top * scale, pad.bottom * scale);
                let inner = egui::Rect::from_min_max(
                    rect.min + egui::vec2(left, top),
                    rect.max - egui::vec2(right, bottom),
                );
                if inner.is_positive() {
                    for part in [
                        egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, inner.min.y)),
                        egui::Rect::from_min_max(egui::pos2(rect.min.x, inner.max.y), rect.max),
                        egui::Rect::from_min_max(
                            egui::pos2(rect.min.x, inner.min.y),
                            egui::pos2(inner.min.x, inner.max.y),
                        ),
                        egui::Rect::from_min_max(
                            egui::pos2(inner.max.x, inner.min.y),
                            egui::pos2(rect.max.x, inner.max.y),
                        ),
                    ] {
                        painter.rect_filled(part, 0.0, band);
                    }
                }
                outline(rect, 2.0, theme::ACCENT);
                let wide = matches!(node.layout.width, UiSize::Px(_));
                let high = matches!(node.layout.height, UiSize::Px(_));
                grips = handles(rect, wide, high);
                for (_, grip) in &grips {
                    painter.rect_filled(*grip, 1.0, theme::TEXT_STRONG);
                    painter.rect_stroke(
                        *grip,
                        1.0,
                        Stroke::new(1.0, theme::ACCENT),
                        StrokeKind::Inside,
                    );
                }
            }
        }

        let id = ui.id().with("grab");
        let origin = ui.input(|input| input.pointer.press_origin());
        if response.drag_started()
            && let (Some(node), Some(origin)) = (node, origin)
        {
            let grip = (grips.iter()).find(|(_, grip)| grip.expand(3.0).contains(origin));
            let inside = rect_of(node.id).is_some_and(|rect| rect.contains(in_image(origin)));
            let grab = if let Some((signs, _)) = grip {
                let seen =
                    rect_of(node.id).map_or(Vec2::ONE, |rect| rect.size() / shown.scale.max(0.001));
                let width = match node.layout.width {
                    UiSize::Px(width) => width,
                    _ => seen.x,
                };
                let height = match node.layout.height {
                    UiSize::Px(height) => height,
                    _ => seen.y,
                };
                Some(Grab::Resize(*signs, Vec2::new(width, height)))
            } else {
                (node.layout.anchor)
                    .filter(|_| inside)
                    .map(|anchor| Grab::Move(anchor.offset))
            };
            ui.data_mut(|data| match grab {
                Some(grab) => {
                    data.insert_temp(id, grab);
                }
                None => data.remove::<Grab>(id),
            });
        }
        let grab: Option<Grab> = ui.data(|data| data.get_temp(id));
        if dragging
            && let (Some(grab), Some(node), Some(origin), Some(now)) =
                (grab, node, origin, response.interact_pointer_pos())
        {
            let delta = (now - origin) / scale;
            let delta = Vec2::new(delta.x, delta.y);
            let one_axis = ui.input(|input| input.modifiers.shift);
            match grab {
                Grab::Move(start) => {
                    if let Some(anchor) = node.layout.anchor {
                        moved = Some(ui_edit::dragged(anchor.to, start, delta, one_axis, true));
                    }
                }
                Grab::Resize(signs, start) => {
                    sized = Some(ui_edit::resized(start, signs, delta, true));
                }
            }
        }
        if response.drag_stopped() {
            ui.data_mut(|data| data.remove::<Grab>(id));
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            select = Some(if image.contains(pos) {
                ui_edit::pick(def, rects, in_image(pos), selected)
            } else {
                None
            });
        }
    });

    if let Some(node) = select {
        editor.ui_edit.select_node(node);
    }
    if moved.is_none() && sized.is_none() {
        return;
    }
    let Some(id) = selected else {
        return;
    };
    let Some(doc) = editor.ui_doc_mut() else {
        return;
    };
    let Some(index) = doc.def.nodes.iter().position(|node| node.id == id) else {
        return;
    };
    let mut layout = doc.def.nodes[index].layout.clone();
    if let (Some(offset), Some(anchor)) = (moved, layout.anchor.as_mut()) {
        anchor.offset = offset;
    }
    if let Some(size) = sized {
        if let UiSize::Px(width) = &mut layout.width {
            *width = size.x;
        }
        if let UiSize::Px(height) = &mut layout.height {
            *height = size.y;
        }
    }
    if layout != doc.def.nodes[index].layout {
        doc.checkpoint(true);
        doc.def.nodes[index].layout = layout;
        doc.touch();
    }
}
