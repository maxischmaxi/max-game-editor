//! The panels of the sprites workspace: frames, animations, canvas, properties and preview.

use bevy::math::{UVec2, Vec2};
use bevy_egui::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind};
use mge_format::{FrameDef, GridDef, SpriteAnimMode, SpriteSheetDef};
use mge_runtime::sprite_anim::{PlayState, advance, frame_of};

use super::inspector::{drag, fill, grid, pick_required, readout, row, row_hint, vec2};
use super::tree;
use crate::sheet_edit::{self, Drag, Renamed, Slice, Tool};
use crate::state::Editor;
use crate::theme::{self, icon};

/// The open sheet as the panels edit it, or a hint that none is open.
fn open(ui: &mut egui::Ui, editor: &Editor) -> Option<SpriteSheetDef> {
    let def = editor.sheet_doc().map(|doc| doc.def.clone());
    if def.is_none() {
        ui.add_space(8.0);
        ui.vertical_centered(|ui| ui.weak("open a sprite sheet from the assets"));
    }
    def
}

/// Stores what a panel changed. Edits while the pointer is held are one step.
fn commit(ui: &egui::Ui, editor: &mut Editor, def: SpriteSheetDef) {
    let held = ui.input(|input| input.pointer.any_down());
    editor.set_sheet(def, held);
}

/// Reads the image of the sheet once it is needed or another one is set.
fn picture(ui: &egui::Ui, editor: &mut Editor, def: &SpriteSheetDef) {
    let path = def.image.as_str();
    if editor
        .sheet
        .picture
        .as_ref()
        .is_some_and(|picture| picture.path == path)
    {
        return;
    }
    editor.sheet.picture = None;
    if path.is_empty() {
        return;
    }
    // a file that cannot be read is not tried every frame
    let failed = egui::Id::new("sheet picture failed");
    if ui.data(|data| data.get_temp::<String>(failed)).as_deref() == Some(path) {
        return;
    }
    match sheet_edit::read_picture(ui.ctx(), &editor.project.root, path) {
        Some(picture) => {
            editor.sheet.fit = true;
            editor.sheet.picture = Some(picture);
        }
        None => {
            ui.data_mut(|data| data.insert_temp(failed, path.to_owned()));
        }
    }
}

/// The part of the image a frame covers, as texture coordinates.
fn uv(frame: &FrameDef, image: UVec2) -> Rect {
    let size = image.max(UVec2::ONE).as_vec2();
    let [x, y, width, height] = frame.rect.map(|side| side as f32);
    Rect::from_min_max(
        Pos2::new(x / size.x, y / size.y),
        Pos2::new((x + width) / size.x, (y + height) / size.y),
    )
}

/// The largest rectangle of the shape of `size` in the middle of `space`.
fn fitted(space: Rect, size: Vec2) -> Rect {
    let size = size.max(Vec2::ONE);
    let scale = (space.width() / size.x).min(space.height() / size.y);
    Rect::from_center_size(space.center(), egui::vec2(size.x * scale, size.y * scale))
}

pub fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    let tools = [
        (icon::CURSOR, "Select and move frames"),
        (icon::RECTANGLE, "Draw a frame"),
        (icon::CROSSHAIR, "Set the pivot"),
        (icon::FRAME_CORNERS, "Pull the nine-slice borders"),
    ];
    let current = match editor.sheet.tool {
        Tool::Select => 0,
        Tool::Draw => 1,
        Tool::Pivot => 2,
        Tool::Border => 3,
    };
    if let Some(picked) = theme::segmented(ui, "sheet tool", current, &tools) {
        editor.sheet.tool = [Tool::Select, Tool::Draw, Tool::Pivot, Tool::Border][picked];
    }
    ui.separator();
    let Some(doc) = editor.sheet_doc() else {
        return;
    };
    let before = doc.def.grid;
    let cell = doc.def.frames.first().map(FrameDef::size);
    if theme::icon_button(ui, icon::GRID_FOUR, "Slice the image by a grid").clicked() {
        let grid = before.unwrap_or(GridDef {
            cell: cell.unwrap_or(UVec2::splat(16)),
            ..Default::default()
        });
        editor.sheet.slice = Some(Slice {
            grid,
            skip_empty: true,
        });
    }
    if theme::icon_button(ui, icon::ARROWS_OUT, "Fit the image").clicked() {
        editor.sheet.fit = true;
    }
    if theme::icon_button(ui, icon::ARROW_CLOCKWISE, "Read the image again").clicked() {
        editor.sheet.picture = None;
        ui.data_mut(|data| data.remove_temp::<String>(egui::Id::new("sheet picture failed")));
    }
    ui.weak(format!("{:.0} %", editor.sheet.zoom * 100.0));
}

pub fn frames(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(mut def) = open(ui, editor) else {
        return;
    };
    let before = def.clone();
    let mut renaming = editor.sheet.renaming.take();
    ui.horizontal(|ui| {
        let text = match def.frames.len() {
            1 => "1 frame".to_owned(),
            count => format!("{count} frames"),
        };
        tree::status(ui, text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let some = !editor.sheet.frames.is_empty();
            let tip = "New animation of the picked frames";
            if ui
                .add_enabled_ui(some, |ui| theme::icon_button(ui, icon::FILM_STRIP, tip))
                .inner
                .clicked()
            {
                let order = sheet_edit::reading_order(&def, &editor.sheet.frames);
                editor.sheet.animation = Some(sheet_edit::add_animation(&mut def, &order));
                editor.sheet.place = None;
            }
        });
    });
    ui.add_space(4.0);
    let mut doomed = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            for index in 0..def.frames.len() {
                if let Some((Renamed::Frame(old), text, fresh)) = &mut renaming
                    && *old == index
                {
                    match theme::rename_row(ui, 0, text, fresh) {
                        Some(true) => {
                            let name = text.trim().to_owned();
                            let taken = def.frame(&name).is_some_and(|other| other != index);
                            if name.is_empty() || taken {
                                editor.status = format!("another frame is called {name:?}");
                            } else {
                                def.frames[index].name = name;
                            }
                        }
                        Some(false) => {}
                        None => continue,
                    }
                    renaming = None;
                    continue;
                }
                let frame = &def.frames[index];
                let detail = format!("{}×{}", frame.rect[2], frame.rect[3]);
                let selected = editor.sheet.frames.contains(&index);
                let response = theme::list_row_detail(
                    ui,
                    selected,
                    0,
                    icon::SELECTION,
                    &frame.name,
                    &detail,
                    false,
                );
                if response.clicked() {
                    let add = ui.input(|input| input.modifiers.shift || input.modifiers.command);
                    editor.sheet.pick(index, add);
                }
                if response.double_clicked() {
                    renaming = Some((Renamed::Frame(index), frame.name.clone(), true));
                }
                response.context_menu(|ui| {
                    if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Rename") {
                        renaming =
                            Some((Renamed::Frame(index), def.frames[index].name.clone(), true));
                    }
                    if theme::menu_item(ui, icon::TRASH, "Delete") {
                        doomed = Some(index);
                    }
                });
            }
        });
    if let Some(index) = doomed {
        def.remove_frame(index);
    }
    editor.sheet.renaming = renaming;
    editor.sheet.settle(&def);
    if def != before {
        commit(ui, editor, def);
    }
}

pub fn anims(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(mut def) = open(ui, editor) else {
        return;
    };
    let before = def.clone();
    let mut renaming = editor.sheet.renaming.take();
    ui.horizontal(|ui| {
        let text = match def.animations.len() {
            1 => "1 animation".to_owned(),
            count => format!("{count} animations"),
        };
        tree::status(ui, text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, icon::PLUS, "Add an animation").clicked() {
                editor.sheet.animation = Some(sheet_edit::add_animation(&mut def, &[]));
                editor.sheet.place = None;
            }
        });
    });
    ui.add_space(4.0);
    let mut doomed = None;
    let height = (ui.available_height() * 0.4).max(60.0);
    ui.push_id("list", |ui| {
        egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for index in 0..def.animations.len() {
                    if let Some((Renamed::Animation(old), text, fresh)) = &mut renaming
                        && *old == index
                    {
                        match theme::rename_row(ui, 0, text, fresh) {
                            Some(true) => {
                                let name = text.trim().to_owned();
                                let taken = (def.animations.iter().enumerate())
                                    .any(|(other, anim)| other != index && anim.name == name);
                                if name.is_empty() || taken {
                                    editor.status = format!("another animation is called {name:?}");
                                } else {
                                    def.animations[index].name = name;
                                }
                            }
                            Some(false) => {}
                            None => continue,
                        }
                        renaming = None;
                        continue;
                    }
                    let anim = &def.animations[index];
                    let detail = format!("{} frames", anim.frames.len());
                    let selected = editor.sheet.animation == Some(index);
                    let response = theme::list_row_detail(
                        ui,
                        selected,
                        0,
                        icon::FILM_STRIP,
                        &anim.name,
                        &detail,
                        false,
                    );
                    if response.clicked() && !selected {
                        editor.sheet.animation = Some(index);
                        editor.sheet.place = None;
                        editor.sheet.play = PlayState::default();
                    }
                    if response.double_clicked() {
                        renaming = Some((Renamed::Animation(index), anim.name.clone(), true));
                    }
                    response.context_menu(|ui| {
                        if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Rename") {
                            let name = def.animations[index].name.clone();
                            renaming = Some((Renamed::Animation(index), name, true));
                        }
                        if theme::menu_item(ui, icon::TRASH, "Delete") {
                            doomed = Some(index);
                        }
                    });
                }
            });
    });
    if let Some(index) = doomed {
        def.animations.remove(index);
    }
    editor.sheet.renaming = renaming;
    editor.sheet.settle(&def);
    if let Some(at) = editor.sheet.animation {
        theme::divider(ui);
        ui.push_id("strip", |ui| strip(ui, editor, &mut def, at));
    }
    editor.sheet.settle(&def);
    if def != before {
        commit(ui, editor, def);
    }
}

/// The frames of one animation in a row, and what it is set to.
fn strip(ui: &mut egui::Ui, editor: &mut Editor, def: &mut SpriteSheetDef, at: usize) {
    picture(ui, editor, def);
    let image = def.image_size;
    let frames = def.frames.clone();
    let picked: Vec<u32> = (sheet_edit::reading_order(def, &editor.sheet.frames).iter())
        .map(|frame| *frame as u32)
        .collect();
    let anim = &mut def.animations[at];
    let mut place = editor.sheet.place;
    ui.horizontal(|ui| {
        let tip = "Append the picked frames";
        let some = !picked.is_empty();
        if ui
            .add_enabled_ui(some, |ui| theme::icon_button(ui, icon::PLUS, tip))
            .inner
            .clicked()
        {
            anim.frames.extend(&picked);
        }
        ui.add_enabled_ui(place.is_some(), |ui| {
            let Some(at) = place else {
                return;
            };
            if theme::icon_button(ui, icon::ARROW_LEFT, "Earlier").clicked() && at > 0 {
                sheet_edit::swap_places(anim, at, at - 1);
                place = Some(at - 1);
            }
            if theme::icon_button(ui, icon::ARROW_RIGHT, "Later").clicked()
                && at + 1 < anim.frames.len()
            {
                sheet_edit::swap_places(anim, at, at + 1);
                place = Some(at + 1);
            }
            if theme::icon_button(ui, icon::TRASH, "Take it out of the animation").clicked() {
                sheet_edit::remove_place(anim, at);
                place = None;
            }
        });
    });
    const CELL: f32 = 52.0;
    egui::ScrollArea::horizontal()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for (index, frame) in anim.frames.iter().enumerate() {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(CELL, CELL), Sense::click());
                    let selected = place == Some(index);
                    let fill = if selected {
                        theme::ACCENT_SOFT
                    } else {
                        theme::SURFACE
                    };
                    ui.painter().rect_filled(rect, 3.0, fill);
                    if let (Some(frame), Some(picture)) =
                        (frames.get(*frame as usize), &editor.sheet.picture)
                    {
                        let size = frame.size().as_vec2();
                        let shown = fitted(rect.shrink(4.0), size);
                        let tint = Color32::WHITE;
                        ui.painter()
                            .image(picture.texture.id(), shown, uv(frame, image), tint);
                    }
                    let hold = sheet_edit::hold(anim, index);
                    if hold != 1.0 {
                        let text = format!("×{hold}");
                        let at = rect.right_bottom() - egui::vec2(3.0, 2.0);
                        let font = egui::FontId::proportional(10.0);
                        ui.painter()
                            .text(at, egui::Align2::RIGHT_BOTTOM, text, font, theme::TEXT);
                    }
                    if !sheet_edit::event(anim, index).is_empty() {
                        ui.painter().circle_filled(
                            rect.left_top() + egui::vec2(6.0, 6.0),
                            3.0,
                            theme::WARN,
                        );
                    }
                    if selected {
                        let stroke = Stroke::new(1.0, theme::ACCENT);
                        ui.painter()
                            .rect_stroke(rect, 3.0, stroke, StrokeKind::Inside);
                    }
                    if response.clicked() {
                        place = Some(index);
                    }
                }
                if anim.frames.is_empty() {
                    ui.weak("pick frames and append them");
                }
            });
        });
    editor.sheet.place = place.filter(|place| *place < anim.frames.len());
    ui.add_space(4.0);
    grid(ui, "animation", |ui| {
        row(ui, "Frames per second", |ui| {
            drag(ui, &mut anim.fps, 0.1, 0.1)
        });
        row(ui, "Mode", |ui| {
            let modes = [
                (icon::REPEAT, "Loop"),
                (icon::ARROW_LINE_RIGHT, "Once"),
                (icon::ARROWS_LEFT_RIGHT, "Back and forth"),
            ];
            let current = match anim.mode {
                SpriteAnimMode::Loop => 0,
                SpriteAnimMode::Once => 1,
                SpriteAnimMode::PingPong => 2,
            };
            if let Some(picked) = theme::segmented(ui, "mode", current, &modes) {
                anim.mode = [
                    SpriteAnimMode::Loop,
                    SpriteAnimMode::Once,
                    SpriteAnimMode::PingPong,
                ][picked];
            }
        });
        if let Some(at) = editor.sheet.place {
            row_hint(ui, "Hold", "How many frames long this one stays.", |ui| {
                let mut hold = sheet_edit::hold(anim, at);
                let was = hold;
                drag(ui, &mut hold, 0.05, 0.1);
                if hold != was {
                    sheet_edit::set_hold(anim, at, hold);
                }
            });
            row_hint(
                ui,
                "Event",
                "A name the game hears when this frame starts.",
                |ui| {
                    let mut name = sheet_edit::event(anim, at).to_owned();
                    if fill(ui, egui::TextEdit::singleline(&mut name)).changed() {
                        sheet_edit::set_event(anim, at, name.trim());
                    }
                },
            );
        }
    });
}

pub fn props(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(mut def) = open(ui, editor) else {
        return;
    };
    let before = def.clone();
    let images = editor.project.kinds.images.clone();
    let images: Vec<&str> = images.iter().map(String::as_str).collect();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            theme::section(ui, "Sheet");
            grid(ui, "sheet", |ui| {
                row(ui, "Image", |ui| {
                    pick_required(ui, "image", &mut def.image, &images)
                });
                row(ui, "Size", |ui| {
                    readout(
                        ui,
                        format!("{} × {} px", def.image_size.x, def.image_size.y),
                    );
                });
                row_hint(
                    ui,
                    "Pixels per unit",
                    "How many pixels of a frame are one unit of the map.",
                    |ui| {
                        drag(ui, &mut def.pixels_per_unit, 1.0, 1.0);
                    },
                );
                row_hint(
                    ui,
                    "Pixel art",
                    "Keeps hard edges instead of smoothing the image.",
                    |ui| {
                        theme::switch(ui, &mut def.pixelated);
                    },
                );
            });
            let picked = editor.sheet.frames.clone();
            match picked.as_slice() {
                [] => {}
                [index] => {
                    let image = def.image_size;
                    let Some(frame) = def.frames.get_mut(*index) else {
                        return;
                    };
                    theme::section(ui, "Frame");
                    grid(ui, "frame", |ui| {
                        row(ui, "Name", |ui| readout(ui, frame.name.clone()));
                        row(ui, "Position", |ui| pixels(ui, &mut frame.rect[..2], 0));
                        row(ui, "Size", |ui| pixels(ui, &mut frame.rect[2..], 1));
                        row_hint(
                            ui,
                            "Pivot",
                            "The origin of the sprite, from the bottom left.",
                            |ui| {
                                vec2(ui, &mut frame.pivot, 0.01);
                            },
                        );
                        row(ui, "", |ui| pivots(ui, &mut frame.pivot));
                        row_hint(
                            ui,
                            "Border left, right",
                            "Pixels that keep their size when the sprite is sliced.",
                            |ui| {
                                pixels(ui, &mut frame.border[..2], 0);
                            },
                        );
                        row(ui, "Border top, bottom", |ui| {
                            pixels(ui, &mut frame.border[2..], 0)
                        });
                    });
                    // a frame stays inside its image
                    if image != UVec2::ZERO {
                        frame.rect[0] = frame.rect[0].min(image.x - 1);
                        frame.rect[1] = frame.rect[1].min(image.y - 1);
                        frame.rect[2] = frame.rect[2].min(image.x - frame.rect[0]);
                        frame.rect[3] = frame.rect[3].min(image.y - frame.rect[1]);
                    }
                    frame.pivot = frame.pivot.clamp(Vec2::ZERO, Vec2::ONE);
                }
                many => {
                    theme::section(ui, "Frames");
                    ui.weak(format!("{} frames picked", many.len()));
                    grid(ui, "frames", |ui| {
                        row_hint(ui, "Pivot", "Sets the origin of all of them.", |ui| {
                            let mut pivot = Vec2::NAN;
                            pivots(ui, &mut pivot);
                            if !pivot.is_nan() {
                                for index in many {
                                    def.frames[*index].pivot = pivot;
                                }
                            }
                        });
                    });
                }
            }
        });
    if def != before {
        commit(ui, editor, def);
    }
}

/// Fields for whole pixels in a row.
fn pixels(ui: &mut egui::Ui, values: &mut [u32], min: u32) {
    ui.columns(values.len(), |columns| {
        for (value, ui) in values.iter_mut().zip(columns) {
            let field = egui::DragValue::new(value)
                .speed(0.25)
                .range(min..=u32::MAX);
            ui.add_sized([ui.available_width(), theme::CONTROL - 4.0], field);
        }
    });
}

/// Nine places a pivot is usually at.
fn pivots(ui: &mut egui::Ui, pivot: &mut Vec2) {
    const SIZE: f32 = 13.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(SIZE * 3.0, SIZE * 3.0), Sense::hover());
    for row in 0..3 {
        for column in 0..3 {
            let place = Vec2::new(column as f32 * 0.5, 1.0 - row as f32 * 0.5);
            let min = rect.min + egui::vec2(column as f32 * SIZE, row as f32 * SIZE);
            let cell = Rect::from_min_size(min, egui::vec2(SIZE, SIZE)).shrink(1.0);
            let id = ui.id().with(("pivot", row, column));
            let response = ui.interact(cell, id, Sense::click());
            let fill = if *pivot == place {
                theme::ACCENT
            } else if response.hovered() {
                theme::SURFACE_ACTIVE
            } else {
                theme::SURFACE
            };
            ui.painter().rect_filled(cell, 2.0, fill);
            if response.clicked() {
                *pivot = place;
            }
        }
    }
}

pub fn canvas(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(mut def) = open(ui, editor) else {
        return;
    };
    let before = def.clone();
    picture(ui, editor, &def);
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let space = response.rect;
    painter.rect_filled(space, 0.0, theme::BG);
    let Some(size) = editor.sheet.picture.as_ref().map(|picture| picture.size) else {
        let text = if def.image.as_str().is_empty() {
            "choose an image in the sheet properties"
        } else {
            "the image of the sheet cannot be read"
        };
        let font = egui::FontId::proportional(13.0);
        painter.text(
            space.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font,
            theme::TEXT_WEAK,
        );
        return;
    };
    // the file is what counts, whatever the sheet remembered
    def.image_size = size;
    let state = &mut editor.sheet;
    if state.fit {
        let scale = (space.width() / size.x as f32).min(space.height() / size.y as f32);
        state.zoom = (scale * 0.9).clamp(0.05, 64.0);
        state.centre = size.as_vec2() * 0.5;
        state.fit = false;
    }
    let pointer = response.hover_pos().or(response.interact_pointer_pos());
    // zooms around the pixel under the pointer
    let scroll = ui.input(|input| input.smooth_scroll_delta.y);
    if let Some(at) = pointer.filter(|_| response.hovered() && scroll != 0.0) {
        let offset = at - space.center();
        let offset = Vec2::new(offset.x, offset.y);
        let pixel = state.centre + offset / state.zoom;
        state.zoom = (state.zoom * (scroll * 0.004).exp()).clamp(0.05, 64.0);
        state.centre = pixel - offset / state.zoom;
    }
    if response.dragged_by(egui::PointerButton::Middle)
        || response.dragged_by(egui::PointerButton::Secondary)
    {
        let delta = response.drag_delta();
        state.centre -= Vec2::new(delta.x, delta.y) / state.zoom;
    }
    let (zoom, centre) = (state.zoom, state.centre);
    let to_screen = |pixel: Vec2| {
        let offset = (pixel - centre) * zoom;
        space.center() + egui::vec2(offset.x, offset.y)
    };
    let to_pixel = |at: Pos2| {
        let offset = at - space.center();
        centre + Vec2::new(offset.x, offset.y) / zoom
    };
    let on_screen = |rect: [u32; 4]| {
        let [x, y, width, height] = rect.map(|side| side as f32);
        Rect::from_min_max(
            to_screen(Vec2::new(x, y)),
            to_screen(Vec2::new(x + width, y + height)),
        )
    };
    let whole = on_screen([0, 0, size.x, size.y]);
    painter.rect_filled(whole, 0.0, theme::PANEL);
    if let Some(picture) = &state.picture {
        let all = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        painter.image(picture.texture.id(), whole, all, Color32::WHITE);
    }
    painter.rect_stroke(
        whole,
        0.0,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Outside,
    );

    let primary = egui::PointerButton::Primary;
    let pixel = pointer.map(to_pixel);
    let single = match state.frames.as_slice() {
        [index] => Some(*index).filter(|index| *index < def.frames.len()),
        _ => None,
    };
    if response.drag_started_by(primary)
        && let Some(from) = response.interact_pointer_pos().map(to_pixel)
    {
        state.drag = match state.tool {
            Tool::Draw => Some(Drag::Draw { from }),
            Tool::Select => {
                let hit = sheet_edit::frame_at(&def, from);
                if let Some(hit) = hit.filter(|hit| !state.frames.contains(hit)) {
                    state.frames = vec![hit];
                }
                hit.map(|_| Drag::Move { from })
            }
            Tool::Pivot => single.map(|_| Drag::Pivot),
            Tool::Border => single.map(|index| {
                let frame = &def.frames[index];
                let [x, y, width, height] = frame.rect.map(|side| side as f32);
                let [left, right, top, bottom] = frame.border.map(|side| side as f32);
                // the line of the slice that is closest
                let far = [
                    (from.x - (x + left)).abs(),
                    (from.x - (x + width - right)).abs(),
                    (from.y - (y + top)).abs(),
                    (from.y - (y + height - bottom)).abs(),
                ];
                let side = (0..4)
                    .min_by(|a, b| far[*a].total_cmp(&far[*b]))
                    .unwrap_or(0);
                Drag::Border { side }
            }),
        };
    }
    if let (Some(drag), Some(at)) = (state.drag, pixel) {
        match drag {
            Drag::Draw { from } => {
                if let Some(rect) = sheet_edit::rect_between(from, at, size) {
                    let stroke = Stroke::new(1.0, theme::ACCENT_HOVER);
                    painter.rect_stroke(on_screen(rect), 0.0, stroke, StrokeKind::Inside);
                    if response.drag_stopped() {
                        let name = def.free_frame_name();
                        def.frames.push(FrameDef {
                            name,
                            rect,
                            ..Default::default()
                        });
                        state.frames = vec![def.frames.len() - 1];
                    }
                }
            }
            Drag::Move { from } => {
                let step = (at - from).round();
                if step != Vec2::ZERO {
                    for index in &state.frames {
                        let Some(frame) = def.frames.get_mut(*index) else {
                            continue;
                        };
                        let limit = size.as_ivec2() - frame.size().as_ivec2();
                        let place =
                            bevy::math::IVec2::new(frame.rect[0] as i32, frame.rect[1] as i32);
                        let place = (place + step.as_ivec2())
                            .clamp(bevy::math::IVec2::ZERO, limit.max(bevy::math::IVec2::ZERO));
                        frame.rect[0] = place.x as u32;
                        frame.rect[1] = place.y as u32;
                    }
                    state.drag = Some(Drag::Move { from: from + step });
                }
            }
            Drag::Pivot => {
                if let Some(frame) = single.and_then(|index| def.frames.get_mut(index)) {
                    let [x, y, width, height] = frame.rect.map(|side| side as f32);
                    let mut pivot = Vec2::new(
                        (at.x - x) / width.max(1.0),
                        1.0 - (at.y - y) / height.max(1.0),
                    );
                    // the usual places catch it, alt lets go
                    if !ui.input(|input| input.modifiers.alt) {
                        let snapped = (pivot * 2.0).round() * 0.5;
                        if pivot.distance(snapped) < 0.08 {
                            pivot = snapped;
                        }
                    }
                    frame.pivot = pivot.clamp(Vec2::ZERO, Vec2::ONE);
                }
            }
            Drag::Border { side } => {
                if let Some(frame) = single.and_then(|index| def.frames.get_mut(index)) {
                    let [x, y, width, height] = frame.rect.map(|side| side as f32);
                    let (value, limit) = match side {
                        0 => (at.x - x, width),
                        1 => (x + width - at.x, width),
                        2 => (at.y - y, height),
                        _ => (y + height - at.y, height),
                    };
                    frame.border[side] = value.round().clamp(0.0, limit) as u32;
                }
            }
        }
    }
    if response.drag_stopped() || !ui.input(|input| input.pointer.any_down()) {
        state.drag = None;
    }
    if response.clicked()
        && let Some(at) = pixel
    {
        match (state.tool, sheet_edit::frame_at(&def, at)) {
            (Tool::Pivot | Tool::Border, None) => {}
            (_, Some(hit)) => {
                let add = ui.input(|input| input.modifiers.shift || input.modifiers.command);
                state.pick(hit, add && state.tool == Tool::Select);
            }
            (_, None) => state.frames.clear(),
        }
    }
    if response.hovered()
        && !ui.ctx().egui_wants_keyboard_input()
        && ui.input(|input| input.key_pressed(egui::Key::Delete))
    {
        let mut doomed = state.frames.clone();
        doomed.sort_unstable_by(|a, b| b.cmp(a));
        for index in doomed {
            def.remove_frame(index);
        }
        state.frames.clear();
    }
    state.settle(&def);

    for (index, frame) in def.frames.iter().enumerate() {
        let rect = on_screen(frame.rect);
        if !rect.intersects(space) {
            continue;
        }
        let selected = state.frames.contains(&index);
        let color = if selected {
            theme::ACCENT
        } else {
            theme::TEXT_WEAK.gamma_multiply(0.6)
        };
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0, color), StrokeKind::Inside);
        if rect.width() > 56.0 && !selected {
            let font = egui::FontId::proportional(10.0);
            let at = rect.left_top() + egui::vec2(3.0, 2.0);
            painter.text(
                at,
                egui::Align2::LEFT_TOP,
                &frame.name,
                font,
                theme::TEXT_WEAK,
            );
        }
        if !selected {
            continue;
        }
        if frame.sliced() || state.tool == Tool::Border {
            let [left, right, top, bottom] = frame.border.map(|side| side as f32 * zoom);
            let stroke = Stroke::new(1.0, theme::WARN);
            for x in [rect.left() + left, rect.right() - right] {
                painter.line_segment(
                    [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                    stroke,
                );
            }
            for y in [rect.top() + top, rect.bottom() - bottom] {
                painter.line_segment(
                    [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                    stroke,
                );
            }
        }
        let at = Pos2::new(
            rect.left() + frame.pivot.x * rect.width(),
            rect.bottom() - frame.pivot.y * rect.height(),
        );
        painter.circle_filled(at, 3.5, theme::BG);
        painter.circle_stroke(at, 3.5, Stroke::new(1.5, theme::ACCENT_HOVER));
    }

    if let Some(mut slice) = state.slice {
        let pixels = state.picture.as_ref().map(|picture| picture.pixels.clone());
        let cells =
            sheet_edit::sliced(size, pixels.as_ref().map(|pixels| pixels.as_slice()), slice);
        for cell in &cells {
            let stroke = Stroke::new(1.0, theme::WARN.gamma_multiply(0.8));
            painter.rect_stroke(on_screen(*cell), 0.0, stroke, StrokeKind::Inside);
        }
        let mut open = true;
        let mut done = false;
        egui::Window::new("Slice grid")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ui.ctx(), |ui| {
                grid(ui, "slice", |ui| {
                    row(ui, "Cell", |ui| pair(ui, &mut slice.grid.cell, 1));
                    row(ui, "Padding", |ui| pair(ui, &mut slice.grid.padding, 0));
                    row(ui, "Offset", |ui| pair(ui, &mut slice.grid.offset, 0));
                    row_hint(
                        ui,
                        "Skip empty",
                        "Cells without a visible pixel make no frame.",
                        |ui| {
                            theme::switch(ui, &mut slice.skip_empty);
                        },
                    );
                });
                ui.add_space(4.0);
                ui.weak(format!(
                    "{} frames, frames whose cell stays keep their settings",
                    cells.len()
                ));
                ui.add_space(4.0);
                if theme::primary_button(ui, icon::GRID_FOUR, "Slice").clicked() {
                    done = true;
                }
            });
        state.slice = (open && !done).then_some(slice);
        if done {
            sheet_edit::reslice(&mut def, &cells, slice.grid);
            state.frames.clear();
            state.settle(&def);
        }
    }
    if def != before {
        commit(ui, editor, def);
    }
}

/// Two fields for whole pixels.
fn pair(ui: &mut egui::Ui, value: &mut UVec2, min: u32) {
    let mut both = [value.x, value.y];
    pixels(ui, &mut both, min);
    *value = UVec2::new(both[0], both[1]);
}

pub fn preview(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(def) = open(ui, editor) else {
        return;
    };
    picture(ui, editor, &def);
    let state = &mut editor.sheet;
    let anim = state
        .animation
        .and_then(|at| def.animations.get(at))
        .filter(|anim| !anim.frames.is_empty());
    ui.horizontal(|ui| {
        let (glyph, tip) = if state.playing {
            (icon::PAUSE, "Pause")
        } else {
            (icon::PLAY, "Play")
        };
        if theme::icon_button(ui, glyph, tip).clicked() {
            state.playing = !state.playing;
            if state.play.done {
                state.play = PlayState::default();
            }
        }
        if theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "From the start").clicked() {
            state.play = PlayState::default();
        }
        ui.add(theme::Slider::new(&mut state.speed, 0.1..=3.0));
    });
    let shown = match anim {
        Some(anim) => {
            if state.playing {
                let dt = ui.input(|input| input.stable_dt).min(0.1);
                advance(anim, &mut state.play, dt * state.speed);
                ui.ctx().request_repaint();
            }
            // the picked place of the strip while nothing plays
            let still = state
                .place
                .filter(|_| !state.playing)
                .and_then(|place| anim.frames.get(place));
            still
                .copied()
                .or(frame_of(anim, &state.play))
                .map(|frame| frame as usize)
        }
        None => state.frames.last().copied(),
    };
    let frame = shown.and_then(|index| def.frames.get(index));
    let (Some(frame), Some(picture)) = (frame, &state.picture) else {
        ui.add_space(8.0);
        ui.vertical_centered(|ui| ui.weak("pick a frame or an animation"));
        return;
    };
    let sliced = frame.sliced() && anim.is_none();
    if sliced {
        ui.horizontal(|ui| {
            ui.weak("stretched to");
            let mut size = state.stretch;
            vec2(ui, &mut size, 1.0);
            state.stretch = size.max(frame.size().as_vec2());
        });
    }
    let (_, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
    let space = painter.clip_rect().shrink(8.0);
    let texture = picture.texture.id();
    let image = def.image_size;
    if !sliced {
        let rect = fitted(space, frame.size().as_vec2());
        painter.image(texture, rect, uv(frame, image), Color32::WHITE);
        // where the origin of the sprite is
        let at = Pos2::new(
            rect.left() + frame.pivot.x * rect.width(),
            rect.bottom() - frame.pivot.y * rect.height(),
        );
        painter.circle_stroke(at, 3.0, Stroke::new(1.0, theme::ACCENT_HOVER));
        return;
    }
    let rect = fitted(space, state.stretch);
    let scale = rect.width() / state.stretch.x.max(1.0);
    let [x, y, width, height] = frame.rect.map(|side| side as f32);
    let [left, right, top, bottom] = frame.border.map(|side| side as f32);
    // the corners keep their size, the rest stretches
    let source_x = [x, x + left, x + width - right, x + width];
    let source_y = [y, y + top, y + height - bottom, y + height];
    let target_x = [
        rect.left(),
        rect.left() + left * scale,
        rect.right() - right * scale,
        rect.right(),
    ];
    let target_y = [
        rect.top(),
        rect.top() + top * scale,
        rect.bottom() - bottom * scale,
        rect.bottom(),
    ];
    let size = image.max(UVec2::ONE).as_vec2();
    for row in 0..3 {
        for column in 0..3 {
            let target = Rect::from_min_max(
                Pos2::new(target_x[column], target_y[row]),
                Pos2::new(target_x[column + 1], target_y[row + 1]),
            );
            let source = Rect::from_min_max(
                Pos2::new(source_x[column] / size.x, source_y[row] / size.y),
                Pos2::new(source_x[column + 1] / size.x, source_y[row + 1] / size.y),
            );
            if target.width() > 0.0 && target.height() > 0.0 {
                painter.image(texture, target, source, Color32::WHITE);
            }
        }
    }
}
