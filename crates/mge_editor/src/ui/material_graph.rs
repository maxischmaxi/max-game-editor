//! The nodes of the selected graph material, linked output to input.

use bevy::math::{Vec2, Vec4};
use bevy_egui::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use mge_format::{GraphMaterialDef, MaterialDef, MaterialNode, MaterialNodeKind};

use super::inspector::{Catalog, color, fill, grid, pick, row};
use crate::state::Editor;
use crate::theme::{self, icon};

const WIDTH: f32 = 150.0;
const HEADER: f32 = 24.0;
const PIN_ROW: f32 = 20.0;
const PIN: f32 = 5.0;

/// Values go in yellow, inputs of the mesh green, math blue, the output red.
fn tint(kind: &MaterialNodeKind) -> Color32 {
    use MaterialNodeKind::*;
    match kind {
        Output => Color32::from_rgb(210, 100, 110),
        Uv | WorldPosition | Normal | ViewDirection | Time => Color32::from_rgb(110, 180, 120),
        Number(_) | Color(_) | Vector(_) | Parameter { .. } | Texture { .. } => {
            Color32::from_rgb(200, 165, 80)
        }
        _ => Color32::from_rgb(96, 148, 220),
    }
}

fn size(kind: &MaterialNodeKind) -> egui::Vec2 {
    let info = kind.info();
    let rows = info.inputs.len().max(info.outputs.len()).max(1);
    egui::vec2(WIDTH, HEADER + rows as f32 * PIN_ROW + 6.0)
}

fn input_pin(area: Rect, input: usize) -> Pos2 {
    Pos2::new(
        area.left(),
        area.top() + HEADER + (input as f32 + 0.5) * PIN_ROW,
    )
}

fn output_pin(area: Rect, output: usize) -> Pos2 {
    Pos2::new(
        area.right(),
        area.top() + HEADER + (output as f32 + 0.5) * PIN_ROW,
    )
}

fn wire(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    let bend = ((to.x - from.x).abs() * 0.5).max(30.0);
    let curve = egui::epaint::CubicBezierShape::from_points_stroke(
        [
            from,
            from + egui::vec2(bend, 0.0),
            to - egui::vec2(bend, 0.0),
            to,
        ],
        false,
        Color32::TRANSPARENT,
        Stroke::new(2.0, color),
    );
    painter.add(curve);
}

/// The graph of the selected material, if it is one.
fn selected(editor: &Editor) -> Option<(usize, GraphMaterialDef)> {
    let index = editor.selected_material?;
    match &editor.project.materials.get(index)?.def {
        MaterialDef::Graph(graph) => Some((index, graph.clone())),
        _ => None,
    }
}

fn kind_menu(ui: &mut egui::Ui) -> Option<MaterialNodeKind> {
    let mut chosen = None;
    let all = MaterialNodeKind::all();
    let mut groups: Vec<&str> = all.iter().map(|(group, _)| *group).collect();
    groups.dedup();
    for group in groups {
        ui.menu_button(group, |ui| {
            for (_, kind) in all.iter().filter(|(g, _)| *g == group) {
                if ui.button(kind.info().label).clicked() {
                    chosen = Some(kind.clone());
                    ui.close();
                }
            }
        });
    }
    chosen
}

pub fn graph(ui: &mut egui::Ui, editor: &mut Editor) {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let Some((index, def)) = selected(editor) else {
        ui.painter_at(rect).text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Select a material of the kind graph to edit its nodes",
            egui::FontId::proportional(13.0),
            theme::TEXT_WEAK,
        );
        return;
    };
    let mut after = def.clone();
    canvas(ui, editor, rect, &mut after);
    if after != def {
        editor.set_material(index, MaterialDef::Graph(after));
    }
}

fn canvas(ui: &mut egui::Ui, editor: &mut Editor, rect: Rect, def: &mut GraphMaterialDef) {
    let id = ui.id().with("material graph");
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), theme::BG);
    let view = &mut editor.material_graph;
    if view
        .picked
        .is_some_and(|picked| picked as usize >= def.nodes.len())
    {
        view.picked = None;
    }

    let origin = rect.min + egui::vec2(view.pan.x, view.pan.y);
    let moving = view.moving;
    let place = |node: u32, at: Vec2| {
        let shift = match moving {
            Some((moved, by)) if moved == node => by,
            _ => Vec2::ZERO,
        };
        origin + egui::vec2(at.x + shift.x, at.y + shift.y)
    };
    let areas: Vec<Rect> = (def.nodes.iter().enumerate())
        .map(|(index, node)| {
            Rect::from_min_size(place(index as u32, node.position), size(&node.kind))
        })
        .collect();

    let typing = ui.memory(|memory| memory.focused().is_some());
    let hovering = ui
        .input(|input| input.pointer.hover_pos())
        .is_some_and(|at| rect.contains(at));
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        view.linking = None;
    }
    if !typing
        && hovering
        && ui.input(|input| input.key_pressed(egui::Key::Delete))
        && let Some(picked) = view.picked
        && def.nodes[picked as usize].kind != MaterialNodeKind::Output
    {
        def.remove(picked);
        view.picked = None;
        return;
    }

    let ground = ui.interact(rect, id.with("ground"), Sense::click_and_drag());
    if ground.dragged() {
        let moved = ground.drag_delta();
        view.pan += Vec2::new(moved.x, moved.y);
    }
    if ground.clicked() {
        view.linking = None;
        view.picked = None;
    }
    if ground.secondary_clicked()
        && let Some(at) = ground.interact_pointer_pos()
    {
        ui.data_mut(|data| data.insert_temp(id, at - origin));
    }
    ground.context_menu(|ui| {
        let at: egui::Vec2 = ui.data(|data| data.get_temp(id)).unwrap_or_default();
        if let Some(kind) = kind_menu(ui) {
            def.nodes.push(MaterialNode {
                kind,
                position: Vec2::new(at.x, at.y),
            });
        }
    });

    for link in &def.links {
        let (Some(from), Some(to)) = (areas.get(link.from as usize), areas.get(link.to as usize))
        else {
            continue;
        };
        wire(
            &painter,
            output_pin(*from, link.output.into()),
            input_pin(*to, link.input.into()),
            theme::TEXT_WEAK,
        );
    }
    let pointer = ui.input(|input| input.pointer.hover_pos());
    if let Some((from, output)) = view.linking
        && let Some(area) = areas.get(from as usize)
        && let Some(to) = pointer
    {
        wire(
            &painter,
            output_pin(*area, output.into()),
            to,
            theme::ACCENT,
        );
    }

    let font = egui::FontId::proportional(12.0);
    let small = egui::FontId::proportional(11.0);
    let round = egui::CornerRadius::same(theme::RADIUS);
    let mut cut = None;
    for (index, node) in def.nodes.iter_mut().enumerate() {
        let index = index as u32;
        let area = areas[index as usize];
        let info = node.kind.info();

        // pins first, they sit on the edge and win over the body
        for input in 0..info.inputs.len() {
            let at = input_pin(area, input);
            let pin = ui.interact(
                Rect::from_center_size(at, egui::vec2(PIN * 3.0, PIN * 3.0)),
                id.with(("in", index, input)),
                Sense::click(),
            );
            if pin.clicked() {
                match view.linking.take() {
                    Some((from, output)) => {
                        // after the loop, the nodes are borrowed here
                        cut = Some((from, output, index, input as u8, false));
                    }
                    None => cut = Some((0, 0, index, input as u8, true)),
                }
            }
            if pin.hovered() {
                painter.circle_filled(at, PIN + 2.0, theme::ACCENT_SOFT);
            }
        }
        for output in 0..info.outputs.len() {
            let at = output_pin(area, output);
            let pin = ui.interact(
                Rect::from_center_size(at, egui::vec2(PIN * 3.0, PIN * 3.0)),
                id.with(("out", index, output)),
                Sense::click(),
            );
            if pin.clicked() {
                view.linking = Some((index, output as u8));
            }
            if pin.hovered() {
                painter.circle_filled(at, PIN + 2.0, theme::ACCENT_SOFT);
            }
        }

        let header = Rect::from_min_size(area.min, egui::vec2(area.width(), HEADER));
        let response = ui.interact(header, id.with(("node", index)), Sense::click_and_drag());
        if response.clicked() || response.drag_started() {
            view.picked = Some(index);
        }
        if response.dragged() {
            let moved = response.drag_delta();
            let by = match view.moving {
                Some((moving, by)) if moving == index => by,
                _ => Vec2::ZERO,
            };
            view.moving = Some((index, by + Vec2::new(moved.x, moved.y)));
        }
        if response.drag_stopped()
            && let Some((moving, by)) = view.moving.take()
            && moving == index
        {
            node.position += by;
        }
        let output = node.kind == MaterialNodeKind::Output;
        response.context_menu(|ui| {
            view.picked = Some(index);
            if theme::menu_item_enabled(ui, !output, icon::TRASH, "Delete") {
                cut = Some((0, 0, index, u8::MAX, true));
            }
        });

        let picked = view.picked == Some(index);
        let fill_color = if picked {
            theme::SURFACE_ACTIVE
        } else {
            theme::SURFACE
        };
        painter.rect_filled(area, round, fill_color);
        painter.rect_filled(
            header.shrink(1.0),
            egui::CornerRadius {
                nw: theme::RADIUS,
                ne: theme::RADIUS,
                sw: 0,
                se: 0,
            },
            tint(&node.kind).gamma_multiply(0.35),
        );
        let edge = if picked { theme::ACCENT } else { theme::BORDER };
        painter.rect_stroke(
            area,
            round,
            Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        painter.text(
            header.left_center() + egui::vec2(8.0, 0.0),
            egui::Align2::LEFT_CENTER,
            title(&node.kind),
            font.clone(),
            theme::TEXT,
        );
        if let MaterialNodeKind::Color(value) = &node.kind {
            let [r, g, b, _] = value.0;
            let swatch = Rect::from_center_size(
                header.right_center() - egui::vec2(14.0, 0.0),
                egui::vec2(12.0, 12.0),
            );
            painter.rect_filled(swatch, 2.0, Color32::from(egui::Rgba::from_rgb(r, g, b)));
        }
        for (input, (name, _)) in info.inputs.iter().enumerate() {
            let at = input_pin(area, input);
            painter.circle_filled(at, PIN, theme::TEXT_WEAK);
            painter.text(
                at + egui::vec2(10.0, 0.0),
                egui::Align2::LEFT_CENTER,
                *name,
                small.clone(),
                theme::TEXT_WEAK,
            );
        }
        for (output, name) in info.outputs.iter().enumerate() {
            let at = output_pin(area, output);
            painter.circle_filled(at, PIN, tint(&node.kind));
            painter.text(
                at - egui::vec2(10.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                *name,
                small.clone(),
                theme::TEXT_WEAK,
            );
        }
    }

    match cut {
        // delete a node
        Some((_, _, node, u8::MAX, true)) => {
            def.remove(node);
            view.picked = None;
        }
        // a click on an input takes its link away
        Some((_, _, node, input, true)) => def
            .links
            .retain(|link| !(link.to == node && link.input == input)),
        Some((from, output, node, input, false)) => {
            def.connect(from, output, node, input);
        }
        None => {}
    }

    let hint = match (view.linking, def.compile()) {
        (Some(_), _) => "Click an input to link it, Escape to cancel".to_string(),
        (None, Err(error)) => format!("The graph can not be drawn: {error}"),
        (None, Ok(_)) => {
            "Right click to add a node · click an output, then an input to link them · click an input to unlink".into()
        }
    };
    painter.text(
        rect.left_bottom() + egui::vec2(10.0, -8.0),
        egui::Align2::LEFT_BOTTOM,
        hint,
        egui::FontId::proportional(12.0),
        theme::TEXT_WEAK,
    );
}

fn title(kind: &MaterialNodeKind) -> String {
    match kind {
        MaterialNodeKind::Number(value) => format!("{value}"),
        MaterialNodeKind::Parameter { name, .. } => name.clone(),
        kind => kind.info().label.to_string(),
    }
}

/// What the picked node holds, under the settings of the material.
pub fn node_ui(
    ui: &mut egui::Ui,
    view_picked: Option<u32>,
    def: &mut GraphMaterialDef,
    catalog: &Catalog,
) {
    let Some(node) = view_picked.and_then(|picked| def.nodes.get_mut(picked as usize)) else {
        ui.weak("Pick a node in the material graph to change its values");
        return;
    };
    let label = node.kind.info().label;
    grid(ui, "graph node", |ui| {
        row(ui, "node", |ui| {
            ui.label(label);
        });
        match &mut node.kind {
            MaterialNodeKind::Number(value) => {
                row(ui, "value", |ui| {
                    fill(ui, egui::DragValue::new(value).speed(0.01));
                });
            }
            MaterialNodeKind::Color(value) => row(ui, "color", |ui| color(ui, value)),
            MaterialNodeKind::Vector(value) => row(ui, "value", |ui| vector(ui, value)),
            MaterialNodeKind::Parameter { name, value } => {
                row(ui, "name", |ui| {
                    fill(ui, egui::TextEdit::singleline(name));
                });
                row(ui, "value", |ui| vector(ui, value));
            }
            MaterialNodeKind::Texture { texture, data } => {
                row(ui, "texture", |ui| {
                    pick(ui, "graph texture", texture, &catalog.images)
                });
                row(ui, "data", |ui| {
                    theme::switch(ui, data).on_hover_text(
                        "Normals, roughness and the like: read linear, not as colour",
                    );
                });
            }
            _ => {}
        }
    });
}

fn vector(ui: &mut egui::Ui, value: &mut Vec4) {
    ui.horizontal(|ui| {
        for part in value.as_mut() {
            ui.add(egui::DragValue::new(part).speed(0.01));
        }
    });
}
