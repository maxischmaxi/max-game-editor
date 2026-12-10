//! Edits the selected node, the selected style or the interface itself.

use bevy::math::Vec2;
use bevy_egui::egui;
use mge_format::{
    AssetRef, Rgba, UiAlign, UiAnchorDef, UiBorder, UiCorner, UiDef, UiDirection, UiEase, UiEdges,
    UiFill, UiJustify, UiLayoutDef, UiLookDef, UiMotionDef, UiNodeDef, UiPose, UiScaleMode,
    UiScroll, UiSize, UiStateLook, UiTextAlign, UiTextLook, UiTween, UiUsage, UiWidgetDef,
};

use super::inspector::{color, drag, grid, pick, pick_required, row, vec2};
use crate::state::Editor;
use crate::text_edit::{self, KeyIndex};
use crate::theme::{self, icon};
use crate::ui_edit::{self, KINDS};

/// Reference sizes offered for an interface.
const SIZES: [(&str, Vec2); 5] = [
    ("1920 x 1080", Vec2::new(1920.0, 1080.0)),
    ("1280 x 720", Vec2::new(1280.0, 720.0)),
    ("2560 x 1440", Vec2::new(2560.0, 1440.0)),
    ("3440 x 1440", Vec2::new(3440.0, 1440.0)),
    ("1080 x 1920", Vec2::new(1080.0, 1920.0)),
];

/// What the fields can choose from.
struct Options {
    images: Vec<String>,
    fonts: Vec<String>,
    /// Paths of the other interfaces.
    interfaces: Vec<String>,
    /// Paths of the sprite sheets with the names of their frames.
    sheets: Vec<(String, Vec<String>)>,
    styles: Vec<String>,
    flags: Vec<String>,
    /// Names of the input actions the game told of.
    actions: Vec<String>,
    keys: KeyIndex,
    /// A key that was asked to be created.
    create: std::cell::RefCell<Option<String>>,
}

fn refs(names: &[String]) -> Vec<&str> {
    names.iter().map(String::as_str).collect()
}

pub(super) fn combo<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    salt: &str,
    width: f32,
    value: &mut T,
    options: &[(&str, T)],
) {
    let current = (options.iter())
        .find(|(_, option)| option == value)
        .map_or("", |(label, _)| *label);
    egui::ComboBox::from_id_salt(salt)
        .width(width)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (label, option) in options {
                if ui.selectable_label(option == value, *label).clicked() {
                    *value = option.clone();
                }
            }
        });
}

/// A name out of a list, empty for none.
fn named(ui: &mut egui::Ui, salt: &str, value: &mut String, options: &[String]) {
    let current = if value.is_empty() {
        "none"
    } else {
        value.as_str()
    }
    .to_owned();
    egui::ComboBox::from_id_salt(salt)
        .width(ui.available_width())
        .selected_text(current)
        .show_ui(ui, |ui| {
            if ui.selectable_label(value.is_empty(), "None").clicked() {
                value.clear();
            }
            for option in options {
                if ui.selectable_label(option == value, option).clicked() {
                    *value = option.clone();
                }
            }
        });
}

fn text(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    let width = ui.available_width();
    theme::text_field(ui, value, hint, width)
}

/// A row for a string the player reads. A `#key` shows what the texts
/// say for it, the keys that match while it is typed, and a way to
/// create it when no texts have it.
fn shown_text(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    hint: &str,
    tip: &str,
    options: &Options,
) {
    let mut focused = false;
    row(ui, label, |ui| {
        let field = text(ui, value, hint);
        focused = field.has_focus();
        field.on_hover_text(tip);
    });
    let listed = ui.id().with((label, "keys"));
    let Some(key) = value
        .strip_prefix('#')
        .filter(|rest| !rest.starts_with('#'))
    else {
        ui.data_mut(|data| data.remove::<bool>(listed));
        return;
    };
    let key = key.to_owned();
    let mut open = focused || ui.data(|data| data.get_temp(listed).unwrap_or(false));
    let mut over = false;
    match options.keys.keys.get(&key) {
        Some((_, said)) => {
            let said = match said.as_str() {
                "" => "the key has no text yet".to_owned(),
                said => said.replace('\n', " ↵ "),
            };
            ui.add(egui::Label::new(egui::RichText::new(said).weak().small()).truncate());
        }
        None => {
            ui.horizontal(|ui| {
                let told = egui::RichText::new("no texts have this key").small();
                ui.label(told.color(theme::DANGER));
                let valid = mge_format::valid_key(&key);
                match &options.keys.first {
                    Some(first) if valid => {
                        let create = egui::RichText::new(format!("Create in {first}")).small();
                        if ui.button(create).clicked() {
                            *options.create.borrow_mut() = Some(key.clone());
                        }
                    }
                    Some(_) => {}
                    None => {
                        ui.label(egui::RichText::new("create texts in Data").weak().small());
                    }
                }
            });
        }
    }
    if open {
        for (found, said) in options.keys.matching(&key, 6) {
            if found == key {
                continue;
            }
            let line = format!("#{found}   {}", said.replace('\n', " "));
            let line = egui::Button::new(egui::RichText::new(line).small())
                .frame(false)
                .wrap_mode(egui::TextWrapMode::Truncate);
            let line = ui.add(line);
            over |= line.hovered();
            if line.clicked() {
                *value = format!("#{found}");
                open = false;
            }
        }
    }
    // the list outlives the focus for the click that picks from it
    if !focused && !over && ui.input(|input| input.pointer.any_pressed()) {
        open = false;
    }
    ui.data_mut(|data| data.insert_temp(listed, open));
}

/// A text field with the known names in a menu behind it.
fn flag(ui: &mut egui::Ui, value: &mut String, known: &[String]) {
    let width = ui.available_width() - theme::CONTROL - 4.0;
    ui.spacing_mut().item_spacing.x = 4.0;
    theme::text_field(ui, value, "always", width.max(40.0))
        .on_hover_text("name of a flag, !name for its opposite");
    ui.menu_button(icon::CARET_DOWN, |ui| {
        if known.is_empty() {
            ui.weak("no flags used yet");
        }
        for name in known {
            if ui.button(name).clicked() {
                *value = name.clone();
                ui.close();
            }
        }
    });
}

/// The name of an input action, with the ones of the game in a menu.
fn action_name(ui: &mut egui::Ui, value: &mut String, known: &[String], tip: &str) {
    let width = ui.available_width() - theme::CONTROL - 4.0;
    ui.spacing_mut().item_spacing.x = 4.0;
    theme::text_field(ui, value, "none", width.max(40.0)).on_hover_text(tip);
    ui.menu_button(icon::CARET_DOWN, |ui| {
        if known.is_empty() {
            ui.weak("run the game once to list its actions");
        }
        for name in known {
            if ui.button(name).clicked() {
                *value = name.clone();
                ui.close();
            }
        }
    });
}

fn segments<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    salt: &str,
    value: &mut T,
    items: &[(T, &str, &str)],
) {
    let current = items.iter().position(|(item, ..)| item == value);
    let shown: Vec<(&str, &str)> = items.iter().map(|(_, icon, tip)| (*icon, *tip)).collect();
    if let Some(picked) = theme::segmented(ui, salt, current.unwrap_or(usize::MAX), &shown) {
        *value = items[picked].0;
    }
}

fn size(ui: &mut egui::Ui, label: &str, value: &mut UiSize) {
    row(ui, label, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut kind = match value {
            UiSize::Auto => 0,
            UiSize::Px(_) => 1,
            UiSize::Percent(_) => 2,
            UiSize::Fill(_) => 3,
        };
        let was = kind;
        let half = (ui.available_width() - 4.0) / 2.0;
        let kinds = [("Auto", 0), ("Pixels", 1), ("Percent", 2), ("Fill", 3)];
        combo(ui, "mode", half - 8.0, &mut kind, &kinds);
        if kind != was {
            *value = match kind {
                0 => UiSize::Auto,
                1 => UiSize::Px(100.0),
                2 => UiSize::Percent(100.0),
                _ => UiSize::Fill(1.0),
            };
        }
        match value {
            UiSize::Auto => {}
            UiSize::Px(pixels) => drag(ui, pixels, 1.0, 0.0),
            UiSize::Percent(part) => drag(ui, part, 0.5, 0.0),
            UiSize::Fill(share) => drag(ui, share, 0.05, 0.0),
        }
    });
}

fn edges(ui: &mut egui::Ui, label: &str, value: &mut UiEdges, min: f32) {
    row(ui, label, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let id = ui.id().with("linked");
        let even =
            value.left == value.right && value.left == value.top && value.top == value.bottom;
        let mut linked = ui.data_mut(|data| *data.get_temp_mut_or_insert_with(id, || even));
        let width = ((ui.available_width() - theme::CONTROL - 16.0) / 4.0).max(20.0);
        let height = ui.spacing().interact_size.y;
        let before = *value;
        for (side, tip) in [
            (&mut value.left, "left"),
            (&mut value.right, "right"),
            (&mut value.top, "top"),
            (&mut value.bottom, "bottom"),
        ] {
            let field = egui::DragValue::new(side).speed(1.0).range(min..=f32::MAX);
            ui.add_sized([width, height], field).on_hover_text(tip);
        }
        if linked {
            let sides = [value.left, value.right, value.top, value.bottom];
            let old = [before.left, before.right, before.top, before.bottom];
            if let Some(changed) = (0..4).find(|side| sides[*side] != old[*side]) {
                *value = UiEdges::all(sides[changed]);
            }
        }
        if theme::icon_toggle(ui, &mut linked, icon::LINK, "all sides").changed() && linked {
            *value = UiEdges::all(value.left);
        }
        ui.data_mut(|data| data.insert_temp(id, linked));
    });
}

/// The corner a node is pinned to, a second click on it lets go.
fn anchor(ui: &mut egui::Ui, value: &mut Option<UiAnchorDef>) {
    use UiCorner::*;
    row(ui, "pin to", |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
            for corners in [
                [TopLeft, Top, TopRight],
                [Left, Center, Right],
                [BottomLeft, Bottom, BottomRight],
            ] {
                ui.horizontal(|ui| {
                    for corner in corners {
                        let active = value.is_some_and(|anchor| anchor.to == corner);
                        let button = egui::Button::new("")
                            .selected(active)
                            .min_size(egui::vec2(18.0, 18.0));
                        let tip = format!("{corner:?}");
                        if ui.add(button).on_hover_text(tip).clicked() {
                            *value = (!active).then(|| UiAnchorDef {
                                to: corner,
                                offset: value.map_or(Vec2::ZERO, |anchor| anchor.offset),
                            });
                        }
                    }
                });
            }
        });
    });
    if let Some(anchor) = value {
        row(ui, "offset", |ui| vec2(ui, &mut anchor.offset, 1.0));
    }
}

/// `leaf` is a node without children, its align and justify place the
/// node itself in its parent.
fn layout(ui: &mut egui::Ui, layout: &mut UiLayoutDef, leaf: bool) {
    theme::section(ui, "Layout");
    grid(ui, "layout", |ui| {
        if !leaf {
            row(ui, "direction", |ui| {
                let items = [
                    (UiDirection::Row, icon::ARROW_RIGHT, "children side by side"),
                    (
                        UiDirection::Column,
                        icon::ARROW_DOWN,
                        "children below each other",
                    ),
                ];
                segments(ui, "direction", &mut layout.direction, &items);
            });
        }
        let (across, along) = if leaf {
            (
                "start, across the direction of the parent",
                "start, along the direction of the parent",
            )
        } else {
            (
                "children at the start, across the direction",
                "children at the start, along the direction",
            )
        };
        row(ui, "align", |ui| {
            let items = [
                (UiAlign::Start, icon::ALIGN_TOP_SIMPLE, across),
                (
                    UiAlign::Center,
                    icon::ALIGN_CENTER_VERTICAL_SIMPLE,
                    "center",
                ),
                (UiAlign::End, icon::ALIGN_BOTTOM_SIMPLE, "end"),
                (
                    UiAlign::Stretch,
                    icon::ARROWS_OUT_LINE_VERTICAL,
                    if leaf {
                        "as the parent says"
                    } else {
                        "stretch"
                    },
                ),
            ];
            segments(ui, "align", &mut layout.align, &items);
        });
        row(ui, "justify", |ui| {
            let items = [
                (UiJustify::Start, icon::ALIGN_LEFT_SIMPLE, along),
                (
                    UiJustify::Center,
                    icon::ALIGN_CENTER_HORIZONTAL_SIMPLE,
                    "center",
                ),
                (UiJustify::End, icon::ALIGN_RIGHT_SIMPLE, "end"),
                (
                    UiJustify::SpaceBetween,
                    icon::ARROWS_HORIZONTAL,
                    "space between",
                ),
                (
                    UiJustify::SpaceAround,
                    icon::ARROWS_OUT_LINE_HORIZONTAL,
                    "space around",
                ),
            ];
            // spreading needs children
            let count = if leaf { 3 } else { items.len() };
            segments(ui, "justify", &mut layout.justify, &items[..count]);
        });
        if !leaf {
            row(ui, "gap", |ui| drag(ui, &mut layout.gap, 1.0, 0.0));
            row(ui, "wrap", |ui| {
                theme::switch(ui, &mut layout.wrap);
            });
        }
        edges(ui, "padding", &mut layout.padding, 0.0);
        edges(ui, "margin", &mut layout.margin, f32::MIN);
        size(ui, "width", &mut layout.width);
        size(ui, "height", &mut layout.height);
        row(ui, "min", |ui| vec2(ui, &mut layout.min, 1.0));
        row(ui, "max", |ui| vec2(ui, &mut layout.max, 1.0));
        layout.min = layout.min.max(Vec2::ZERO);
        layout.max = layout.max.max(Vec2::ZERO);
        row(ui, "scroll", |ui| {
            let items = [
                (UiScroll::None, icon::PROHIBIT, "no scrolling"),
                (
                    UiScroll::Vertical,
                    icon::ARROWS_VERTICAL,
                    "scrolls up and down",
                ),
                (
                    UiScroll::Horizontal,
                    icon::ARROWS_HORIZONTAL,
                    "scrolls sideways",
                ),
            ];
            segments(ui, "scroll", &mut layout.scroll, &items);
        });
        row(ui, "clip", |ui| {
            theme::switch(ui, &mut layout.clip);
        });
        anchor(ui, &mut layout.anchor);
    });
}

/// Shows what a field would be: its own value, or greyed out what the
/// style gives. `body` gets whether the field is overridden.
fn optional<T: Clone>(
    value: &mut Option<T>,
    inherited: Option<&T>,
    fallback: T,
    body: impl FnOnce(&mut bool, &mut T),
) {
    let mut on = value.is_some();
    let mut shown = (value.clone())
        .or_else(|| inherited.cloned())
        .unwrap_or(fallback);
    body(&mut on, &mut shown);
    *value = on.then_some(shown);
}

fn overrides(ui: &mut egui::Ui, on: &mut bool) {
    theme::switch(ui, on).on_hover_text("set here instead of taking it from the style");
}

/// The rows of a fill below the one that chooses its kind.
fn fill_rows(ui: &mut egui::Ui, label: &str, fill: &mut UiFill, options: &Options) {
    match fill {
        UiFill::Color(rgba) => row(ui, &format!("{label} color"), |ui| color(ui, rgba)),
        UiFill::Image { image, tint, slice } => {
            row(ui, &format!("{label} image"), |ui| {
                pick_required(ui, "image", image, &refs(&options.images));
            });
            row(ui, &format!("{label} tint"), |ui| color(ui, tint));
            row(ui, &format!("{label} slice"), |ui| {
                drag(ui, slice, 1.0, 0.0)
            });
        }
    }
}

fn fill_kind(ui: &mut egui::Ui, fill: &mut UiFill) {
    let mut image = matches!(fill, UiFill::Image { .. });
    let was = image;
    let width = ui.available_width() - 8.0;
    combo(
        ui,
        "kind",
        width,
        &mut image,
        &[("Color", false), ("Image", true)],
    );
    if image != was {
        let tint = match fill {
            UiFill::Color(rgba) => *rgba,
            UiFill::Image { tint, .. } => *tint,
        };
        *fill = if image {
            UiFill::Image {
                image: AssetRef::new(""),
                tint,
                slice: 0.0,
            }
        } else {
            UiFill::Color(tint)
        };
    }
}

fn background(
    ui: &mut egui::Ui,
    value: &mut Option<UiFill>,
    inherited: Option<&UiFill>,
    options: &Options,
) {
    let fallback = UiFill::Color(Rgba([0.1, 0.1, 0.12, 1.0]));
    optional(value, inherited, fallback, |on, fill| {
        row(ui, "background", |ui| {
            overrides(ui, on);
            ui.add_enabled_ui(*on, |ui| fill_kind(ui, fill));
        });
        ui.add_enabled_ui(*on, |ui| fill_rows(ui, "background", fill, options));
    });
}

fn border(ui: &mut egui::Ui, value: &mut Option<UiBorder>, inherited: Option<&UiBorder>) {
    let fallback = UiBorder {
        width: 1.0,
        color: Rgba::WHITE,
    };
    optional(value, inherited, fallback, |on, border| {
        row(ui, "border", |ui| {
            overrides(ui, on);
            ui.add_enabled_ui(*on, |ui| drag(ui, &mut border.width, 0.25, 0.0));
        });
        ui.add_enabled_ui(*on, |ui| {
            row(ui, "border color", |ui| color(ui, &mut border.color));
        });
    });
}

fn number(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<f32>,
    inherited: Option<f32>,
    fallback: f32,
    speed: f64,
    max: f32,
) {
    optional(value, inherited.as_ref(), fallback, |on, number| {
        row(ui, label, |ui| {
            overrides(ui, on);
            ui.add_enabled_ui(*on, |ui| {
                let field = egui::DragValue::new(number).speed(speed).range(0.0..=max);
                ui.add_sized(ui.available_size(), field);
            });
        });
    });
}

fn text_look(
    ui: &mut egui::Ui,
    value: &mut Option<UiTextLook>,
    inherited: Option<&UiTextLook>,
    options: &Options,
) {
    optional(value, inherited, UiTextLook::default(), |on, look| {
        row(ui, "text", |ui| {
            overrides(ui, on);
            ui.add_enabled_ui(*on, |ui| drag(ui, &mut look.size, 0.5, 1.0));
        });
        ui.add_enabled_ui(*on, |ui| {
            row(ui, "text color", |ui| color(ui, &mut look.color));
            row(ui, "font", |ui| {
                pick(ui, "font", &mut look.font, &refs(&options.fonts))
            });
            row(ui, "bold", |ui| {
                theme::switch(ui, &mut look.bold);
            });
            row(ui, "text align", |ui| {
                let items = [
                    (UiTextAlign::Left, icon::TEXT_ALIGN_LEFT, "left"),
                    (UiTextAlign::Center, icon::TEXT_ALIGN_CENTER, "center"),
                    (UiTextAlign::Right, icon::TEXT_ALIGN_RIGHT, "right"),
                ];
                segments(ui, "text align", &mut look.align, &items);
            });
        });
    });
}

/// What a state changes, everything left off stays as it is.
fn state(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut Option<Box<UiStateLook>>,
    inherited: Option<&UiStateLook>,
    options: &Options,
) {
    let mut look = value.as_deref().cloned().unwrap_or_default();
    let none = UiStateLook::default();
    let from = inherited.unwrap_or(&none);
    theme::fold(
        ui,
        ("ui state", name),
        name,
        |_| {},
        |ui| {
            grid(ui, name, |ui| {
                background(ui, &mut look.background, from.background.as_ref(), options);
                border(ui, &mut look.border, from.border.as_ref());
                optional(
                    &mut look.text_color,
                    from.text_color.as_ref(),
                    Rgba::WHITE,
                    |on, rgba| {
                        row(ui, "text color", |ui| {
                            overrides(ui, on);
                            ui.add_enabled_ui(*on, |ui| color(ui, rgba));
                        });
                    },
                );
                number(ui, "scale", &mut look.scale, from.scale, 1.0, 0.01, 4.0);
            });
        },
    );
    *value = (look != none).then(|| Box::new(look));
}

/// `states` shows the looks of hovered, pressed and disabled even when
/// nothing is set there.
fn look(
    ui: &mut egui::Ui,
    def: &UiDef,
    theme: Option<&UiDef>,
    look: &mut UiLookDef,
    own: &str,
    states: bool,
    options: &Options,
) {
    theme::section(ui, "Look");
    grid(ui, "look", |ui| {
        row(
            ui,
            if own.is_empty() { "style" } else { "based on" },
            |ui| {
                let styles: Vec<String> = (options.styles.iter())
                    .filter(|style| style.as_str() != own)
                    .cloned()
                    .collect();
                named(ui, "style", &mut look.style, &styles);
            },
        );
        let from = def.resolved(
            &UiLookDef {
                style: look.style.clone(),
                ..Default::default()
            },
            theme,
        );
        background(ui, &mut look.background, from.background.as_ref(), options);
        border(ui, &mut look.border, from.border.as_ref());
        number(
            ui,
            "radius",
            &mut look.radius,
            from.radius,
            0.0,
            0.5,
            4096.0,
        );
        number(
            ui,
            "opacity",
            &mut look.opacity,
            from.opacity,
            1.0,
            0.01,
            1.0,
        );
        text_look(ui, &mut look.text, from.text.as_ref(), options);
        for (name, value, inherited) in [
            ("hovered", &mut look.hovered, &from.hovered),
            ("pressed", &mut look.pressed, &from.pressed),
            ("disabled", &mut look.disabled, &from.disabled),
        ] {
            if states || value.is_some() || inherited.is_some() {
                state(ui, name, value, inherited.as_deref(), options);
            }
        }
    });
}

fn widget(ui: &mut egui::Ui, widget: &mut UiWidgetDef, own: &str, options: &Options) {
    theme::section(ui, "Widget");
    grid(ui, "widget", |ui| {
        row(ui, "kind", |ui| {
            let mut kind = ui_edit::kind_of(widget);
            let was = kind;
            let kinds: Vec<(&str, usize)> = KINDS.iter().copied().zip(0..).collect();
            let width = ui.available_width() - 8.0;
            combo(ui, "kind", width, &mut kind, &kinds);
            if kind != was {
                *widget = ui_edit::widget_of(kind);
            }
        });
        match widget {
            UiWidgetDef::Panel | UiWidgetDef::Slot => {}
            UiWidgetDef::Text { text: written } => {
                let tip = "{name} shows a value, {name:short} formats it, #key shows a text \
                           of the game in the language of the player";
                shown_text(ui, "text", written, "{money:short} coins", tip, options);
            }
            UiWidgetDef::Image {
                image,
                tint,
                keep_aspect,
                action,
                sheet,
                frame,
                value,
            } => {
                let sheets: Vec<&str> = options
                    .sheets
                    .iter()
                    .map(|(path, _)| path.as_str())
                    .collect();
                row(ui, "sheet", |ui| {
                    pick(ui, "sheet", sheet, &sheets);
                    ui.response()
                        .on_hover_text("shows a frame of a sprite sheet instead of an image");
                });
                match sheet {
                    None => row(ui, "image", |ui| {
                        pick_required(ui, "image", image, &refs(&options.images));
                    }),
                    Some(sheet) => row(ui, "frame", |ui| {
                        let frames = (options.sheets.iter())
                            .find(|(path, _)| path == sheet.as_str())
                            .map_or(&[][..], |(_, frames)| frames.as_slice());
                        let shown = if frame.is_empty() {
                            "choose a frame"
                        } else {
                            frame.as_str()
                        };
                        egui::ComboBox::from_id_salt("frame")
                            .selected_text(shown.to_owned())
                            .show_ui(ui, |ui| {
                                for name in frames {
                                    if ui.selectable_label(frame == name, name).clicked() {
                                        *frame = name.clone();
                                    }
                                }
                            });
                    }),
                }
                row(ui, "from value", |ui| {
                    text(ui, value, "none").on_hover_text(
                        "name of a value with the image to show instead, so every item of \
                         a list has its own: an image, the path of one or the name of a frame",
                    );
                });
                row(ui, "tint", |ui| color(ui, tint));
                row(ui, "keep aspect", |ui| {
                    theme::switch(ui, keep_aspect);
                });
                row(ui, "binding glyph", |ui| {
                    let tip = "shows the glyph of what this action is bound to instead";
                    action_name(ui, action, &options.actions, tip);
                });
            }
            UiWidgetDef::Button {
                action,
                argument,
                repeat,
                shortcut,
            } => {
                row(ui, "action", |ui| {
                    text(ui, action, "buy");
                });
                row(ui, "shortcut", |ui| {
                    let tip = "pressing this input action presses the button";
                    action_name(ui, shortcut, &options.actions, tip);
                });
                row(ui, "argument", |ui| {
                    text(ui, argument, "{id}");
                });
                row(ui, "repeat", |ui| {
                    drag(ui, repeat, 0.01, 0.0);
                    ui.response()
                        .on_hover_text("seconds between actions while held, 0 for once");
                });
            }
            UiWidgetDef::Bar {
                value,
                fill,
                direction,
            } => {
                row(ui, "value", |ui| {
                    text(ui, value, "progress");
                });
                row(ui, "fill", |ui| fill_kind(ui, fill));
                fill_rows(ui, "fill", fill, options);
                row(ui, "grows", |ui| {
                    let items = [
                        (UiDirection::Row, icon::ARROW_RIGHT, "to the right"),
                        (UiDirection::Column, icon::ARROW_UP, "upwards"),
                    ];
                    segments(ui, "grows", direction, &items);
                });
            }
            UiWidgetDef::List { items } => {
                row(ui, "items", |ui| {
                    text(ui, items, "generators");
                });
            }
            UiWidgetDef::Slider {
                value,
                min,
                max,
                step,
                action,
            } => {
                row(ui, "value", |ui| {
                    text(ui, value, "volume");
                });
                row(ui, "from", |ui| drag(ui, min, 0.1, f32::MIN));
                row(ui, "to", |ui| drag(ui, max, 0.1, f32::MIN));
                row(ui, "step", |ui| drag(ui, step, 0.01, 0.0));
                row(ui, "action", |ui| {
                    text(ui, action, "volume");
                });
            }
            UiWidgetDef::Toggle { value, action } => {
                row(ui, "value", |ui| {
                    text(ui, value, "muted");
                });
                row(ui, "action", |ui| {
                    text(ui, action, "mute");
                });
            }
            UiWidgetDef::Input {
                value,
                placeholder,
                max,
                action,
                submit,
            } => {
                row(ui, "value", |ui| {
                    text(ui, value, "code");
                    ui.response().on_hover_text(
                        "a text value the field shows, empty keeps what was written",
                    );
                });
                row(ui, "placeholder", |ui| {
                    text(ui, placeholder, "paste a save here");
                });
                row(ui, "characters", |ui| {
                    ui.add(egui::DragValue::new(max).speed(1.0).range(0..=100_000));
                    ui.response().on_hover_text("at most, 0 for no limit");
                });
                row(ui, "action", |ui| {
                    text(ui, action, "code_changed");
                    ui.response()
                        .on_hover_text("sent on every change, the argument is the text");
                });
                row(ui, "on enter", |ui| {
                    text(ui, submit, "import_save");
                });
            }
            UiWidgetDef::Tabs { value, action } => {
                row(ui, "value", |ui| {
                    text(ui, value, "page");
                    ui.response().on_hover_text(
                        "a number value that picks the child, empty lets the player pick",
                    );
                });
                row(ui, "action", |ui| {
                    text(ui, action, "open_page");
                });
            }
            UiWidgetDef::Instance { ui: other } => {
                let others: Vec<&str> = (options.interfaces.iter())
                    .map(String::as_str)
                    .filter(|path| *path != own)
                    .collect();
                row(ui, "interface", |ui| {
                    pick_required(ui, "interface", other, &others)
                });
            }
        }
    });
}

/// One tween of a motion with the switch that turns it on.
fn tween(ui: &mut egui::Ui, label: &str, tip: &str, tween: &mut Option<UiTween>, from: UiPose) {
    let mut on = tween.is_some();
    row(ui, label, |ui| {
        theme::switch(ui, &mut on).on_hover_text(tip);
    });
    match (on, tween.is_some()) {
        (true, false) => {
            *tween = Some(UiTween {
                pose: from,
                ..Default::default()
            })
        }
        (false, true) => *tween = None,
        _ => {}
    }
    let Some(tween) = tween else {
        return;
    };
    ui.push_id(label, |ui| {
        row(ui, "  offset", |ui| vec2(ui, &mut tween.pose.offset, 0.5));
        row(ui, "  scale", |ui| {
            drag(ui, &mut tween.pose.scale, 0.01, 0.0)
        });
        row(ui, "  opacity", |ui| {
            ui.add(theme::Slider::new(&mut tween.pose.opacity, 0.0..=1.0));
        });
        row(ui, "  rotation", |ui| {
            ui.add(
                egui::DragValue::new(&mut tween.pose.rotation)
                    .speed(0.5)
                    .suffix("°"),
            );
        });
        row(ui, "  seconds", |ui| {
            drag(ui, &mut tween.seconds, 0.01, 0.0)
        });
        row(ui, "  delay", |ui| drag(ui, &mut tween.delay, 0.01, 0.0));
        row(ui, "  ease", |ui| {
            let eases = UiEase::ALL.map(|ease| (ease_name(ease), ease));
            combo(ui, "ease", 90.0, &mut tween.ease, &eases);
        });
    });
}

fn ease_name(ease: UiEase) -> &'static str {
    match ease {
        UiEase::Linear => "linear",
        UiEase::In => "in",
        UiEase::Out => "out",
        UiEase::InOut => "in out",
        UiEase::Back => "back",
    }
}

fn motion(ui: &mut egui::Ui, motion: &mut UiMotionDef, options: &Options) {
    theme::section(ui, "Motion");
    grid(ui, "motion", |ui| {
        let from = UiPose {
            opacity: 0.0,
            offset: Vec2::new(0.0, 8.0),
            ..Default::default()
        };
        let tip = "comes from this pose whenever the node is shown";
        tween(ui, "appear", tip, &mut motion.appear, from);
        let pop = UiPose {
            scale: 1.15,
            ..Default::default()
        };
        let tip = "jumps to this pose and settles whenever a value changes";
        tween(ui, "on change", tip, &mut motion.change, pop);
        if motion.change.is_some() {
            row(ui, "  of value", |ui| {
                text(ui, &mut motion.on, "name of a value");
            });
        }
        let tip = "swings to this pose and back while a flag is set";
        tween(ui, "pulse", tip, &mut motion.pulse, pop);
        if motion.pulse.is_some() {
            row(ui, "  while", |ui| {
                flag(ui, &mut motion.pulse_if, &options.flags)
            });
        }
        row(ui, "glide", |ui| {
            drag(ui, &mut motion.glide, 0.01, 0.0);
            ui.response().on_hover_text(
                "seconds the numbers of a text and the fill of a bar take to follow their value",
            );
        });
    });
}

fn node(
    ui: &mut egui::Ui,
    def: &mut UiDef,
    theme: Option<&UiDef>,
    index: usize,
    own: &str,
    options: &Options,
) {
    let mut node: UiNodeDef = def.nodes[index].clone();
    theme::section(ui, "Node");
    grid(ui, "node", |ui| {
        row(ui, "name", |ui| {
            text(ui, &mut node.name, KINDS[ui_edit::kind_of(&node.widget)]);
        });
    });
    widget(ui, &mut node.widget, own, options);
    let leaf = !ui_edit::holds_children(&node.widget)
        && !matches!(
            node.widget,
            UiWidgetDef::Instance { .. } | UiWidgetDef::Slot
        );
    layout(ui, &mut node.layout, leaf);
    let states = matches!(
        node.widget,
        UiWidgetDef::Button { .. }
            | UiWidgetDef::Slider { .. }
            | UiWidgetDef::Toggle { .. }
            | UiWidgetDef::Input { .. }
    );
    look(ui, def, theme, &mut node.look, "", states, options);
    theme::section(ui, "Behaviour");
    grid(ui, "behaviour", |ui| {
        row(ui, "visible if", |ui| {
            flag(ui, &mut node.visible_if, &options.flags)
        });
        row(ui, "enabled if", |ui| {
            flag(ui, &mut node.enabled_if, &options.flags)
        });
        let tip = "Shown while the pointer rests on the node, #key for a text of the game";
        shown_text(ui, "tooltip", &mut node.tooltip, "none", tip, options);
        let others: Vec<&str> = (options.interfaces.iter())
            .map(String::as_str)
            .filter(|path| *path != own)
            .collect();
        row(ui, "tooltip interface", |ui| {
            pick(ui, "tooltip interface", &mut node.tooltip_ui, &others);
            ui.response().on_hover_text(
                "an interface shown instead of the text, it reads the values this node reads",
            );
        });
        row(ui, "colour value", |ui| {
            text(ui, &mut node.color, "none").on_hover_text(
                "name of a colour value that replaces the colour of what the node draws",
            );
        });
    });
    motion(ui, &mut node.motion, options);
    def.nodes[index] = node;
}

fn document(ui: &mut egui::Ui, def: &mut UiDef, own: &str, options: &Options) {
    theme::section(ui, "Interface");
    grid(ui, "interface", |ui| {
        row(ui, "designed for", |ui| {
            let mut size = def.reference;
            let width = ui.available_width() - 8.0;
            let current = (SIZES.iter()).find(|(_, preset)| *preset == size);
            egui::ComboBox::from_id_salt("preset")
                .width(width)
                .selected_text(current.map_or("custom", |(label, _)| *label))
                .show_ui(ui, |ui| {
                    for (label, preset) in SIZES {
                        if ui.selectable_label(preset == size, label).clicked() {
                            size = preset;
                        }
                    }
                });
            def.reference = size;
        });
        row(ui, "size", |ui| vec2(ui, &mut def.reference, 1.0));
        def.reference = def.reference.max(Vec2::ONE);
        row(ui, "scales with", |ui| {
            let modes = [
                ("Height", UiScaleMode::Height),
                ("Width", UiScaleMode::Width),
                ("Smaller side", UiScaleMode::Fit),
                ("Nothing", UiScaleMode::None),
            ];
            let width = ui.available_width() - 8.0;
            combo(ui, "scale", width, &mut def.scale_mode, &modes);
        });
        row(ui, "theme", |ui| {
            let others: Vec<&str> = (options.interfaces.iter())
                .map(String::as_str)
                .filter(|path| *path != own)
                .collect();
            pick(ui, "theme", &mut def.theme, &others);
            ui.response()
                .on_hover_text("styles not found here are taken from this interface");
        });
        row(ui, "initial focus", |ui| {
            let takes_focus = |node: &&mge_format::UiNodeDef| {
                matches!(
                    node.widget,
                    UiWidgetDef::Button { .. }
                        | UiWidgetDef::Slider { .. }
                        | UiWidgetDef::Toggle { .. }
                )
            };
            let mut nodes: Vec<(&str, Option<u32>)> = vec![("First", None)];
            nodes.extend(
                (def.nodes.iter().filter(takes_focus))
                    .map(|node| (node.name.as_str(), Some(node.id))),
            );
            let mut focus = def
                .focus
                .filter(|id| nodes.iter().any(|(_, node)| *node == Some(*id)));
            let width = ui.available_width() - 8.0;
            combo(ui, "focus", width, &mut focus, &nodes);
            ui.response()
                .on_hover_text("what a gamepad points at when this is opened as a screen");
            def.focus = focus;
        });
    });
}

/// The names of the flags an interface asks for, also inside its lists.
fn flags(def: &UiDef) -> Vec<String> {
    let mut found = Vec::new();
    for binding in def.bindings() {
        match binding.usage {
            UiUsage::Flag => found.push(binding.name),
            UiUsage::List { fields } => {
                let flags = fields
                    .into_iter()
                    .filter(|field| field.usage == UiUsage::Flag);
                found.extend(flags.map(|field| field.name));
            }
            _ => {}
        }
    }
    found.sort();
    found.dedup();
    found
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let Some(doc) = editor.ui_doc() else {
        ui.add_space(12.0);
        ui.vertical_centered(|ui| ui.weak("open an interface from the asset browser"));
        return;
    };
    let project = &editor.project;
    let own = doc.path.as_str().to_owned();
    let theme = (doc.def.theme.as_ref())
        .and_then(|theme| project.interfaces.iter().find(|other| other.path == *theme))
        .map(|other| other.def.clone());
    let font = |file: &&String| file.ends_with(".ttf") || file.ends_with(".otf");
    let mut styles: Vec<String> = (doc.def.styles.iter())
        .chain(theme.iter().flat_map(|theme| theme.styles.iter()))
        .map(|style| style.name.clone())
        .collect();
    styles.sort();
    styles.dedup();
    let options = Options {
        images: project.kinds.images.to_vec(),
        fonts: project.assets.iter().filter(font).cloned().collect(),
        interfaces: (project.interfaces.iter())
            .map(|other| other.path.as_str().to_owned())
            .collect(),
        sheets: (project.sheets.iter())
            .map(|sheet| {
                let frames = sheet.def.frames.iter().map(|frame| frame.name.clone());
                (sheet.path.as_str().to_owned(), frames.collect())
            })
            .collect(),
        styles,
        flags: flags(&doc.def),
        actions: (project.schema.iter())
            .flat_map(|schema| schema.actions.iter().map(|action| action.name.clone()))
            .collect(),
        keys: KeyIndex::of(project),
        create: Default::default(),
    };
    let mut def = doc.def.clone();
    let style = (editor.ui_edit.style.as_ref())
        .and_then(|name| def.styles.iter().position(|style| style.name == *name));
    let selected =
        (editor.ui_edit.node).and_then(|id| def.nodes.iter().position(|node| node.id == id));

    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if let Some(index) = style {
                let mut edited = def.styles[index].look.clone();
                let name = def.styles[index].name.clone();
                theme::section(ui, "Style");
                grid(ui, "style", |ui| {
                    row(ui, "name", |ui| {
                        ui.label(&name);
                    });
                });
                look(ui, &def, theme.as_ref(), &mut edited, &name, true, &options);
                def.styles[index].look = edited;
            } else if let Some(index) = selected {
                node(ui, &mut def, theme.as_ref(), index, &own, &options);
            } else {
                document(ui, &mut def, &own, &options);
            }
            ui.add_space(8.0);
        });

    if let Some(doc) = editor.ui_doc_mut()
        && def != doc.def
    {
        doc.checkpoint(true);
        doc.def = def;
        doc.touch();
    }
    if let Some(key) = options.create.take()
        && !editor.project.texts.is_empty()
    {
        text_edit::add_entry(&mut editor.project, 0, &key, "");
        let name = &editor.project.texts[0].name;
        editor.status = format!("created {key} in {name}, write its texts in Data");
    }
}
