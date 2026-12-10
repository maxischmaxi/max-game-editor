//! Look of the editor: colors, fonts and the custom controls built on them.

use std::ops::RangeInclusive;

use bevy_egui::egui::emath::Numeric;
use bevy_egui::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Margin,
    Response, Sense, Stroke, TextStyle, Ui, Vec2, epaint::text::VariationCoords,
};
pub use egui_phosphor::regular as icon;

pub const BG: Color32 = Color32::from_rgb(0x0f, 0x10, 0x13);
pub const PANEL: Color32 = Color32::from_rgb(0x17, 0x18, 0x1d);
pub const SURFACE: Color32 = Color32::from_rgb(0x21, 0x23, 0x2a);
pub const SURFACE_HOVER: Color32 = Color32::from_rgb(0x2b, 0x2e, 0x37);
pub const SURFACE_ACTIVE: Color32 = Color32::from_rgb(0x35, 0x39, 0x44);
pub const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2c, 0x35);
pub const TEXT: Color32 = Color32::from_rgb(0xd5, 0xd8, 0xe0);
pub const TEXT_WEAK: Color32 = Color32::from_rgb(0x86, 0x8b, 0x99);
pub const TEXT_STRONG: Color32 = Color32::from_rgb(0xf3, 0xf4, 0xf7);
pub const ACCENT: Color32 = Color32::from_rgb(0x4f, 0x8c, 0xff);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x6b, 0x9f, 0xff);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x1f, 0x2f, 0x52);
pub const WARN: Color32 = Color32::from_rgb(0xf2, 0xb8, 0x4b);
pub const DANGER: Color32 = Color32::from_rgb(0xf0, 0x61, 0x6d);

/// Height of buttons and rows.
pub const CONTROL: f32 = 26.0;
pub const RADIUS: u8 = 6;
const FAST: f32 = 0.12;

const SANS: &[u8] = include_bytes!("../assets/fonts/AdwaitaSans-Regular.ttf");

/// Family of the semibold cut used for headings.
pub fn strong_family() -> FontFamily {
    FontFamily::Name("strong".into())
}

/// Installs fonts and style. Called once per egui context.
pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let weight = |weight: f32| {
        FontData::from_static(SANS).tweak(FontTweak {
            coords: VariationCoords::new([(b"wght", weight)]),
            ..Default::default()
        })
    };
    fonts.font_data.insert("sans".into(), weight(430.0).into());
    fonts
        .font_data
        .insert("sans-strong".into(), weight(620.0).into());
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "sans".into());
    // icons are appended to the proportional family as a fallback
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let mut strong = vec!["sans-strong".to_owned()];
    strong.extend(fonts.families[&FontFamily::Proportional].iter().cloned());
    fonts.families.insert(strong_family(), strong);
    // a family of its own, the text font covers the same codepoints; it only
    // follows so the family has a replacement glyph for missing characters
    fonts.families.insert(
        FontFamily::Name("icons".into()),
        vec!["phosphor".to_owned(), "sans".to_owned()],
    );
    ctx.set_fonts(fonts);

    ctx.global_style_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Monospace, FontId::monospace(12.5)),
            (TextStyle::Heading, FontId::new(16.0, strong_family())),
        ]
        .into();
        style.animation_time = FAST;

        let spacing = &mut style.spacing;
        spacing.item_spacing = Vec2::new(6.0, 5.0);
        spacing.button_padding = Vec2::new(9.0, 4.0);
        spacing.interact_size = Vec2::new(36.0, CONTROL);
        spacing.menu_margin = Margin::same(6);
        spacing.window_margin = Margin::same(14);
        spacing.indent = 14.0;
        spacing.icon_width = 16.0;
        spacing.icon_width_inner = 9.0;
        spacing.combo_width = 120.0;
        spacing.scroll.bar_width = 8.0;
        spacing.scroll.floating = true;

        let radius = CornerRadius::same(RADIUS);
        let visuals = &mut style.visuals;
        visuals.dark_mode = true;
        visuals.override_text_color = None;
        visuals.panel_fill = PANEL;
        visuals.window_fill = PANEL;
        visuals.window_stroke = Stroke::new(1.0, BORDER);
        visuals.window_corner_radius = CornerRadius::same(10);
        visuals.menu_corner_radius = CornerRadius::same(8);
        visuals.extreme_bg_color = BG;
        visuals.text_edit_bg_color = Some(BG);
        visuals.faint_bg_color = Color32::from_rgb(0x1b, 0x1c, 0x22);
        visuals.code_bg_color = SURFACE;
        visuals.hyperlink_color = ACCENT;
        visuals.warn_fg_color = WARN;
        visuals.error_fg_color = DANGER;
        visuals.weak_text_color = Some(TEXT_WEAK);
        visuals.selection.bg_fill = ACCENT_SOFT;
        visuals.selection.stroke = Stroke::new(1.0, TEXT_STRONG);
        visuals.indent_has_left_vline = false;
        visuals.slider_trailing_fill = true;
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        visuals.window_shadow = visuals.popup_shadow;

        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_fill = PANEL;
        widgets.noninteractive.weak_bg_fill = PANEL;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        widgets.noninteractive.corner_radius = radius;

        widgets.inactive.bg_fill = SURFACE_ACTIVE;
        widgets.inactive.weak_bg_fill = SURFACE;
        widgets.inactive.bg_stroke = Stroke::NONE;
        widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        widgets.inactive.corner_radius = radius;
        widgets.inactive.expansion = 0.0;

        widgets.hovered.bg_fill = SURFACE_ACTIVE;
        widgets.hovered.weak_bg_fill = SURFACE_HOVER;
        widgets.hovered.bg_stroke = Stroke::NONE;
        widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
        widgets.hovered.corner_radius = radius;
        widgets.hovered.expansion = 0.0;

        widgets.active.bg_fill = ACCENT;
        widgets.active.weak_bg_fill = SURFACE_ACTIVE;
        widgets.active.bg_stroke = Stroke::NONE;
        widgets.active.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
        widgets.active.corner_radius = radius;
        widgets.active.expansion = 0.0;

        widgets.open.bg_fill = SURFACE_ACTIVE;
        widgets.open.weak_bg_fill = SURFACE_HOVER;
        widgets.open.bg_stroke = Stroke::NONE;
        widgets.open.fg_stroke = Stroke::new(1.0, TEXT_STRONG);
        widgets.open.corner_radius = radius;
        widgets.open.expansion = 0.0;
    });
}

/// Style of the docked tabs.
pub fn dock_style(style: &egui::Style) -> egui_dock::Style {
    let mut dock = egui_dock::Style::from_egui(style);
    dock.dock_area_padding = None;
    dock.main_surface_border_stroke = Stroke::NONE;
    dock.separator.width = 1.0;
    dock.separator.extra_interact_width = 6.0;
    dock.separator.color_idle = BG;
    dock.separator.color_hovered = ACCENT;
    dock.separator.color_dragged = ACCENT;

    dock.tab_bar.bg_fill = BG;
    dock.tab_bar.height = 30.0;
    dock.tab_bar.hline_color = BG;
    dock.tab_bar.corner_radius = CornerRadius::ZERO;
    dock.tab.tab_body.bg_fill = PANEL;
    dock.tab.tab_body.stroke = Stroke::NONE;
    dock.tab.tab_body.inner_margin = Margin::same(8);
    dock.tab.tab_body.corner_radius = CornerRadius::ZERO;
    dock.tab.hline_below_active_tab_name = false;
    dock.tab.spacing = 12.0;

    let top = CornerRadius {
        nw: RADIUS,
        ne: RADIUS,
        sw: 0,
        se: 0,
    };
    let tab = |bg_fill, text_color| egui_dock::TabInteractionStyle {
        outline_color: Color32::TRANSPARENT,
        corner_radius: top,
        bg_fill,
        text_color,
    };
    dock.tab.active = tab(PANEL, TEXT_STRONG);
    dock.tab.focused = tab(PANEL, TEXT_STRONG);
    dock.tab.inactive = tab(BG, TEXT_WEAK);
    dock.tab.hovered = tab(SURFACE, TEXT);
    dock.tab.active_with_kb_focus = dock.tab.active.clone();
    dock.tab.focused_with_kb_focus = dock.tab.focused.clone();
    dock.tab.inactive_with_kb_focus = dock.tab.inactive.clone();
    dock.overlay.selection_color = ACCENT.gamma_multiply(0.3);
    dock
}

/// Font of the icons. The text font covers the same private use codepoints,
/// so icons have to ask for their own family.
pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// An icon followed by text, for labels and buttons.
pub fn with_icon(icon: &str, text: &str, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let format = |font_id| egui::TextFormat {
        font_id,
        color,
        valign: egui::Align::Center,
        ..Default::default()
    };
    job.append(icon, 0.0, format(icon_font(15.0)));
    job.append(text, 6.0, format(FontId::proportional(13.0)));
    job
}

/// First letter in upper case, for labels written in lower case in code.
pub fn title(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Small heading above a group of controls.
pub fn section(ui: &mut Ui, text: &str) -> Response {
    ui.add_space(8.0);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 16.0), Sense::click());
    let label = ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text.to_uppercase(),
        FontId::new(10.5, strong_family()),
        TEXT_WEAK,
    );
    // a hairline runs from the label to the edge of the panel
    if label.right() + 8.0 < rect.right() {
        ui.painter().hline(
            label.right() + 8.0..=rect.right(),
            rect.center().y,
            egui::Stroke::new(1.0, BORDER),
        );
    }
    ui.add_space(2.0);
    response
}

/// Group that folds away under its header, remembered by `salt`.
///
/// `trailing` puts buttons at the right end of the header. Returns the header,
/// for a context menu.
pub fn fold(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    trailing: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) -> Response {
    let id = ui.make_persistent_id(("fold", salt));
    let mut open = ui.data_mut(|data| *data.get_persisted_mut_or(id, true));
    ui.add_space(4.0);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, CONTROL), Sense::click());
    if response.clicked() {
        open = !open;
        ui.data_mut(|data| data.insert_persisted(id, open));
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), response.hovered(), FAST);
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(RADIUS),
        SURFACE.lerp_to_gamma(SURFACE_HOVER, hover),
    );
    let caret = if open {
        icon::CARET_DOWN
    } else {
        icon::CARET_RIGHT
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        caret,
        icon_font(12.0),
        TEXT_WEAK,
    );
    painter.text(
        egui::pos2(rect.left() + 26.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::new(13.0, strong_family()),
        TEXT_STRONG,
    );
    // added after the header, so the buttons win the click
    let mut buttons = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(2.0, 0.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    trailing(&mut buttons);
    if open {
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: 6,
                right: 2,
                top: 4,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                body(ui);
            });
    }
    response
}

/// Text in the semibold cut.
pub fn strong(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .font(FontId::new(13.0, strong_family()))
        .color(TEXT_STRONG)
}

/// Filled button for the main action of a view.
pub fn primary_button(ui: &mut Ui, icon: &str, text: &str) -> Response {
    ui.add(egui::Button::new(with_icon(icon, text, Color32::WHITE)).fill(ACCENT))
}

/// Small rounded label, right aligned at `right`. Returns its rect.
fn paint_badge(painter: &egui::Painter, right: egui::Pos2, text: &str, fade: f32) -> egui::Rect {
    let font = FontId::new(10.0, strong_family());
    let galley = painter.layout_no_wrap(text.to_owned(), font, TEXT_WEAK.gamma_multiply(fade));
    let size = galley.size() + Vec2::new(12.0, 4.0);
    let rect =
        egui::Rect::from_min_size(egui::pos2(right.x - size.x, right.y - size.y / 2.0), size);
    painter.rect_filled(
        rect,
        CornerRadius::same(4),
        SURFACE_ACTIVE.gamma_multiply(fade),
    );
    painter.galley(
        rect.min + Vec2::new(6.0, 2.0),
        galley,
        TEXT_WEAK.gamma_multiply(fade),
    );
    rect
}

/// What a row of the start window shows.
pub struct ProjectRow<'a> {
    pub icon: &'a str,
    pub name: &'a str,
    pub detail: &'a str,
    /// Short label like the kind of the project.
    pub badge: &'a str,
    /// Weak text at the right end, like when it was opened.
    pub trailing: &'a str,
    pub enabled: bool,
}

/// Height of a [`project_row`].
pub const PROJECT_ROW: f32 = 52.0;

/// Entry of the start window: a name with a weaker line below it. The right
/// end stays free for `reserve` pixels of buttons.
pub fn project_row(ui: &mut Ui, row: &ProjectRow, reserve: f32) -> Response {
    let size = Vec2::new(ui.available_width(), PROJECT_ROW);
    let sense = if row.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    // the hover fades in but goes at once: a fading out row next to one
    // fading in looked as if both were hovered when the pointer moves fast
    let hovered = response.hovered() && row.enabled;
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        hovered,
        if hovered { FAST } else { 0.0 },
    );
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(8),
        Color32::TRANSPARENT.lerp_to_gamma(SURFACE, hover),
    );
    let fade = if row.enabled { 1.0 } else { 0.45 };
    let painter = ui.painter();
    // the icon sits on a tile of its own
    let tile = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 28.0, rect.center().y),
        Vec2::splat(34.0),
    );
    painter.rect_filled(
        tile,
        CornerRadius::same(8),
        SURFACE
            .lerp_to_gamma(ACCENT_SOFT, hover)
            .gamma_multiply(fade),
    );
    painter.text(
        tile.center(),
        egui::Align2::CENTER_CENTER,
        row.icon,
        icon_font(18.0),
        TEXT_WEAK
            .lerp_to_gamma(ACCENT_HOVER, hover)
            .gamma_multiply(fade),
    );
    let mut right = rect.right() - 12.0 - reserve;
    if !row.trailing.is_empty() {
        let text = painter.text(
            egui::pos2(right, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            row.trailing,
            FontId::proportional(11.5),
            TEXT_WEAK.gamma_multiply(fade),
        );
        right = text.left() - 10.0;
    }
    if !row.badge.is_empty() {
        let badge = paint_badge(painter, egui::pos2(right, rect.center().y), row.badge, fade);
        right = badge.left() - 10.0;
    }
    let left = rect.left() + 56.0;
    let text = painter.with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2(right.max(left), rect.bottom()),
    ));
    text.text(
        egui::pos2(left, rect.top() + 18.0),
        egui::Align2::LEFT_CENTER,
        row.name,
        FontId::new(13.5, strong_family()),
        TEXT_STRONG.gamma_multiply(fade),
    );
    text.text(
        egui::pos2(left, rect.bottom() - 16.0),
        egui::Align2::LEFT_CENTER,
        row.detail,
        FontId::proportional(11.5),
        TEXT_WEAK.gamma_multiply(fade),
    );
    response
}

/// Entry of a navigation rail, lit while `selected`.
pub fn nav_item(ui: &mut Ui, selected: bool, icon: &str, text: &str) -> Response {
    let size = Vec2::new(ui.available_width(), 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let ctx = ui.ctx();
    let lit = ctx.animate_bool_with_time(response.id.with("on"), selected, FAST);
    let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), FAST);
    let fill = Color32::TRANSPARENT
        .lerp_to_gamma(SURFACE, hover)
        .lerp_to_gamma(ACCENT_SOFT, lit);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let color = TEXT
        .lerp_to_gamma(TEXT_STRONG, hover)
        .lerp_to_gamma(Color32::WHITE, lit);
    ui.painter().text(
        egui::pos2(rect.left() + 20.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(16.0),
        TEXT_WEAK.lerp_to_gamma(ACCENT_HOVER, lit.max(hover * 0.5)),
    );
    ui.painter().text(
        egui::pos2(rect.left() + 38.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        color,
    );
    response
}

/// Bar that fills from the left as `progress` goes from 0 to 1.
pub fn progress_bar(ui: &mut Ui, progress: f32) -> Response {
    let size = Vec2::new(ui.available_width(), 6.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let shown =
        ui.ctx()
            .animate_value_with_time(response.id.with("fill"), progress.clamp(0.0, 1.0), 0.3);
    let radius = CornerRadius::same(3);
    ui.painter().rect_filled(rect, radius, SURFACE);
    let mut fill = rect;
    fill.set_width((rect.width() * shown).max(rect.height()));
    ui.painter().rect_filled(fill, radius, ACCENT);
    // a sheen runs along the bar, so a slow step still looks alive
    let time = ui.input(|input| input.time) as f32;
    let band = 80.0;
    let at = fill.left() - band + (time * 0.7).fract() * (fill.width() + band);
    let sheen = egui::Rect::from_min_max(
        egui::pos2(at, fill.top()),
        egui::pos2(at + band, fill.bottom()),
    );
    ui.painter()
        .with_clip_rect(fill)
        .rect_filled(sheen, radius, ACCENT_HOVER.gamma_multiply(0.7));
    ui.ctx().request_repaint();
    response
}

/// Height of the text below the picture of a [`template_card`].
const CARD_TEXT: f32 = 44.0;

/// Size of a [`template_card`] that is `width` wide.
pub fn template_card_size(width: f32) -> Vec2 {
    Vec2::new(width, (width * 0.625).round() + CARD_TEXT)
}

/// Card of the template picker: a picture with a name and a kind below it.
pub fn template_card(
    ui: &mut Ui,
    width: f32,
    selected: bool,
    picture: Option<egui::TextureId>,
    name: &str,
    badge: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(template_card_size(width), Sense::click());
    let ctx = ui.ctx();
    let lit = ctx.animate_bool_with_time(response.id.with("on"), selected, FAST);
    let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), FAST);
    let corner = 8;
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(corner),
        SURFACE.lerp_to_gamma(SURFACE_HOVER, hover),
    );
    let mut image = rect;
    image.set_height(rect.height() - CARD_TEXT);
    let top = CornerRadius {
        nw: corner,
        ne: corner,
        sw: 0,
        se: 0,
    };
    match picture {
        Some(texture) => {
            let tint = Color32::from_gray(215).lerp_to_gamma(Color32::WHITE, hover.max(lit));
            egui::Image::new((texture, image.size()))
                .corner_radius(top)
                .tint(tint)
                .paint_at(ui, image);
        }
        None => {
            ui.painter().rect_filled(image, top, PANEL);
        }
    }
    let painter = ui.painter().with_clip_rect(rect.shrink(1.0));
    let line = image.bottom() + CARD_TEXT / 2.0;
    let badge = paint_badge(&painter, egui::pos2(rect.right() - 10.0, line), badge, 1.0);
    painter
        .with_clip_rect(egui::Rect::from_min_max(
            egui::pos2(rect.left(), image.bottom()),
            egui::pos2(badge.left() - 6.0, rect.bottom()),
        ))
        .text(
            egui::pos2(rect.left() + 12.0, line),
            egui::Align2::LEFT_CENTER,
            name,
            FontId::new(12.5, strong_family()),
            TEXT.lerp_to_gamma(TEXT_STRONG, hover.max(lit)),
        );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(corner),
        egui::Stroke::new(1.0 + lit * 0.5, BORDER.lerp_to_gamma(ACCENT, lit)),
        egui::StrokeKind::Inside,
    );
    response
}

/// Single line of text to type into, with a hint while it is empty.
pub fn text_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    ui.scope(|ui| {
        // an outline keeps the field visible on the dark background
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER);
        widgets.hovered.bg_stroke = egui::Stroke::new(1.0, SURFACE_ACTIVE);
        ui.add(
            egui::TextEdit::singleline(text)
                .desired_width(width)
                .hint_text(hint)
                .background_color(SURFACE)
                .margin(egui::Margin::symmetric(8, 5)),
        )
    })
    .inner
}

/// Filled button for an action that destroys something.
pub fn danger_button(ui: &mut Ui, icon: &str, text: &str) -> Response {
    ui.add(egui::Button::new(with_icon(icon, text, Color32::WHITE)).fill(DANGER))
}

/// Square button showing only an icon.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(CONTROL), Sense::click());
    let enabled = ui.is_enabled();
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered() && enabled,
        FAST,
    );
    let fill = Color32::TRANSPARENT.lerp_to_gamma(SURFACE_HOVER, hover);
    let fill = if response.is_pointer_button_down_on() {
        SURFACE_ACTIVE
    } else {
        fill
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let color = if enabled {
        TEXT_WEAK.lerp_to_gamma(TEXT_STRONG, hover)
    } else {
        TEXT_WEAK.gamma_multiply(0.4)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(16.0),
        color,
    );
    response.on_hover_text(tip)
}

/// Icon button that stays lit while `on`.
pub fn icon_toggle(ui: &mut Ui, on: &mut bool, icon: &str, tip: &str) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(Vec2::splat(CONTROL), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let ctx = ui.ctx();
    let lit = ctx.animate_bool_with_time(response.id.with("on"), *on, FAST);
    let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), FAST);
    let fill = Color32::TRANSPARENT
        .lerp_to_gamma(SURFACE_HOVER, hover)
        .lerp_to_gamma(ACCENT_SOFT, lit);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), fill);
    let color = TEXT_WEAK
        .lerp_to_gamma(TEXT_STRONG, hover)
        .lerp_to_gamma(ACCENT_HOVER, lit);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        icon_font(16.0),
        color,
    );
    response.on_hover_text(tip)
}

/// Row of exclusive icon buttons with a pill sliding to the chosen one.
/// Returns the index that was clicked.
pub fn segmented(ui: &mut Ui, salt: &str, current: usize, items: &[(&str, &str)]) -> Option<usize> {
    let cell = Vec2::new(30.0, CONTROL - 4.0);
    let pad = 2.0;
    let size = Vec2::new(cell.x * items.len() as f32 + pad * 2.0, CONTROL);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.id().with(salt);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), BG);

    let cell_rect = |index: f32| {
        egui::Rect::from_min_size(rect.min + Vec2::new(pad + cell.x * index, pad), cell)
    };
    let slide = ui.ctx().animate_value_with_time(id, current as f32, 0.16);
    ui.painter().rect_filled(
        cell_rect(slide),
        CornerRadius::same(RADIUS - 2),
        SURFACE_ACTIVE,
    );

    let mut clicked = None;
    for (index, (icon, tip)) in items.iter().enumerate() {
        let item = cell_rect(index as f32);
        let response = ui.interact(item, id.with(index), Sense::click());
        if response.clicked() {
            clicked = Some(index);
        }
        let color = if index == current {
            TEXT_STRONG
        } else if response.hovered() {
            TEXT
        } else {
            TEXT_WEAK
        };
        ui.painter().text(
            item.center(),
            egui::Align2::CENTER_CENTER,
            *icon,
            icon_font(16.0),
            color,
        );
        response.on_hover_text(*tip);
    }
    clicked
}

/// Row of text tabs, the current one is underlined.
pub fn tabs(ui: &mut Ui, salt: &str, current: usize, items: &[&str]) -> Option<usize> {
    let id = ui.id().with(salt);
    let font = FontId::new(13.0, strong_family());
    let mut clicked = None;
    for (index, text) in items.iter().enumerate() {
        let galley = ui
            .painter()
            .layout_no_wrap((*text).to_owned(), font.clone(), TEXT);
        let size = Vec2::new(galley.size().x + 20.0, CONTROL);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let response = ui.interact(rect, id.with(index), Sense::click());
        if response.clicked() {
            clicked = Some(index);
        }
        let on = index == current;
        let lit = ui
            .ctx()
            .animate_bool_with_time(id.with((index, "on")), on, FAST);
        let color = if on {
            TEXT_STRONG
        } else if response.hovered() {
            TEXT
        } else {
            TEXT_WEAK
        };
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            *text,
            font.clone(),
            color,
        );
        let line = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 8.0, rect.bottom() - 2.0),
            egui::pos2(rect.right() - 8.0, rect.bottom()),
        );
        ui.painter().rect_filled(
            line,
            CornerRadius::same(1),
            Color32::TRANSPARENT.lerp_to_gamma(ACCENT, lit),
        );
    }
    clicked
}

/// Full width entry of a list with an icon, indented by `depth`.
pub fn list_row(ui: &mut Ui, selected: bool, depth: usize, icon: &str, text: &str) -> Response {
    list_row_detail(ui, selected, depth, icon, text, "", false)
}

/// Draws the rows of a long list that are in view, each [`CONTROL`] high.
/// The others only take their space, in one block above and one below.
pub fn rows(ui: &mut Ui, count: usize, mut row: impl FnMut(&mut Ui, usize)) {
    let gap = ui.spacing().item_spacing.y;
    let step = CONTROL + gap;
    let (top, width) = (ui.cursor().top(), ui.available_width());
    let clip = ui.clip_rect();
    let index = |y: f32| ((y - top) / step).max(0.0);
    let first = (index(clip.top()).floor() as usize).min(count);
    let last = (index(clip.bottom()).ceil() as usize).clamp(first, count);
    let skip = |ui: &mut Ui, rows: usize| {
        if rows > 0 {
            ui.allocate_space(Vec2::new(width, rows as f32 * step - gap));
        }
    };
    skip(ui, first);
    for index in first..last {
        let (_, rect) = ui.allocate_space(Vec2::new(width, CONTROL));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(index));
        row(&mut ui, index);
    }
    skip(ui, count - last);
}

/// A [`list_row`] with a quiet note at its right end. `dim` greys the row out.
pub fn list_row_detail(
    ui: &mut Ui,
    selected: bool,
    depth: usize,
    icon: &str,
    text: &str,
    detail: &str,
    dim: bool,
) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, CONTROL), Sense::click());
    // long lists only pay for the rows that are scrolled into view
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let ctx = ui.ctx();
    let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), FAST);
    let lit = ctx.animate_bool_with_time(response.id.with("on"), selected, FAST);
    let fill = Color32::TRANSPARENT
        .lerp_to_gamma(SURFACE, hover)
        .lerp_to_gamma(ACCENT_SOFT, lit);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS), fill);

    let left = rect.left() + 8.0 + depth as f32 * 14.0;
    let mut text_rect = rect;
    if !detail.is_empty() {
        let note = ui.painter().with_clip_rect(rect).text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            detail,
            FontId::proportional(11.5),
            TEXT_WEAK,
        );
        // the name gives way to the note, down to a readable rest
        text_rect.max.x = (note.left() - 8.0).max(left + 70.0).min(rect.right());
    }
    let painter = ui.painter().with_clip_rect(text_rect);
    let text_color = if dim {
        TEXT_WEAK
    } else {
        TEXT.lerp_to_gamma(TEXT_STRONG, lit.max(hover))
    };
    painter.text(
        egui::pos2(left, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon,
        icon_font(15.0),
        TEXT_WEAK.lerp_to_gamma(ACCENT_HOVER, lit),
    );
    painter.text(
        egui::pos2(left + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        text_color,
    );
    response
}

/// Name field in place of a [`list_row`]. Returns whether the name is kept
/// once editing ends.
pub fn rename_row(ui: &mut Ui, depth: usize, text: &mut String, fresh: &mut bool) -> Option<bool> {
    let indent = 4.0 + depth as f32 * 14.0;
    let response = ui
        .horizontal(|ui| {
            ui.add_space(indent);
            ui.add(
                egui::TextEdit::singleline(text)
                    .desired_width(ui.available_width())
                    .margin(egui::Margin::symmetric(6, 2)),
            )
        })
        .inner;
    if std::mem::take(fresh) {
        response.request_focus();
        return None;
    }
    if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        return Some(false);
    }
    response.lost_focus().then_some(true)
}

/// Thin vertical line between groups of a toolbar.
pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, CONTROL), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        (rect.top() + 5.0)..=(rect.bottom() - 5.0),
        Stroke::new(1.0, BORDER),
    );
}

/// Frame of a bar at the edge of the window.
pub fn bar(fill: Color32, margin: Margin) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(margin)
}

/// Entry of a menu with an icon. Closes the menu when clicked.
pub fn menu_item(ui: &mut Ui, icon: &str, text: &str) -> bool {
    menu_item_enabled(ui, true, icon, text)
}

pub fn menu_item_enabled(ui: &mut Ui, enabled: bool, icon: &str, text: &str) -> bool {
    let color = if enabled { TEXT } else { TEXT_WEAK };
    let clicked = ui
        .add_enabled(enabled, egui::Button::new(with_icon(icon, text, color)))
        .clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// Menu entry that puts `value` on the system clipboard.
pub fn copy_item(ui: &mut Ui, text: &str, value: &str) {
    if menu_item(ui, icon::COPY, text) {
        ui.ctx().copy_text(value.to_owned());
    }
}

/// Text with the letters at `hits` (ascending char indices) in the accent color.
pub fn highlighted(text: &str, hits: &[usize], plain: Color32, size: f32) -> egui::text::LayoutJob {
    let format = |color| egui::TextFormat {
        font_id: FontId::proportional(size),
        color,
        valign: egui::Align::Center,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    let mut run = String::new();
    let mut lit = false;
    for (at, letter) in text.chars().enumerate() {
        let hit = hits.binary_search(&at).is_ok();
        if hit != lit && !run.is_empty() {
            let color = if lit { ACCENT_HOVER } else { plain };
            job.append(&std::mem::take(&mut run), 0.0, format(color));
        }
        lit = hit;
        run.push(letter);
    }
    let color = if lit { ACCENT_HOVER } else { plain };
    job.append(&run, 0.0, format(color));
    job
}

/// On/off switch with a sliding knob.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let size = Vec2::new(34.0, 18.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, "")
    });
    if ui.is_rect_visible(rect) {
        let ctx = ui.ctx();
        let lit = ctx.animate_bool_with_time(response.id.with("on"), *on, FAST);
        let hover = ctx.animate_bool_with_time(response.id.with("hover"), response.hovered(), FAST);
        let fill = SURFACE_ACTIVE
            .lerp_to_gamma(SURFACE_HOVER.lerp_to_gamma(SURFACE_ACTIVE, 0.5), hover)
            .lerp_to_gamma(ACCENT, lit);
        let radius = rect.height() / 2.0;
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius as u8), fill);
        let x = egui::lerp(rect.left() + radius..=rect.right() - radius, lit);
        ui.painter().circle_filled(
            egui::pos2(x, rect.center().y),
            radius - 3.0,
            TEXT_WEAK.lerp_to_gamma(Color32::WHITE, lit.max(hover * 0.5)),
        );
    }
    response
}

/// A switch with its text beside it, the text switches too.
pub fn labeled_switch(ui: &mut Ui, on: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    ui.horizontal(|ui| {
        let mut response = switch(ui, on);
        let label = ui.add(egui::Label::new(text).sense(Sense::click()));
        if label.clicked() {
            *on = !*on;
            response.mark_changed();
        }
        response | label
    })
    .inner
}

/// Pointer distance to a slider up to which it follows the pointer one to one.
const SCRUB_NEAR: f32 = 40.0;
/// Distance beyond that after which the travel counts half.
const SCRUB_FALLOFF: f32 = 50.0;
const SCRUB_FINEST: f32 = 0.02;

/// Share of the pointer travel a slider takes, less the further the pointer is away.
pub fn scrub_factor(distance: f32) -> f32 {
    (1.0 / (1.0 + (distance - SCRUB_NEAR).max(0.0) / SCRUB_FALLOFF)).max(SCRUB_FINEST)
}

/// The slider that is dragged from far away.
#[derive(Clone, Copy)]
struct Scrub {
    owner: egui::Id,
    /// Where the value is in its range, zero to one.
    share: f64,
    /// Height of the slider on screen.
    line: f32,
}

/// The slider of egui, getting finer the further the pointer moves away while dragging.
pub struct Slider<'a, N: Numeric> {
    value: &'a mut N,
    range: RangeInclusive<N>,
    logarithmic: bool,
    suffix: Option<String>,
    decimals: Option<usize>,
}

impl<'a, N: Numeric> Slider<'a, N> {
    pub fn new(value: &'a mut N, range: RangeInclusive<N>) -> Self {
        Self {
            value,
            range,
            logarithmic: false,
            suffix: None,
            decimals: None,
        }
    }

    pub fn logarithmic(mut self, logarithmic: bool) -> Self {
        self.logarithmic = logarithmic;
        self
    }

    pub fn suffix(mut self, suffix: impl ToString) -> Self {
        self.suffix = Some(suffix.to_string());
        self
    }

    pub fn fixed_decimals(mut self, decimals: usize) -> Self {
        self.decimals = Some(decimals);
        self
    }
}

impl<N: Numeric> egui::Widget for Slider<'_, N> {
    fn ui(self, ui: &mut Ui) -> Response {
        let key = ui.next_auto_id();
        let store = egui::Id::new("slider scrub");
        let (min, max) = (self.range.start().to_f64(), self.range.end().to_f64());
        // a range from zero has no logarithm, far away it moves evenly
        let curved = self.logarithmic && min > 0.0 && max > min;
        let share_of = |value: f64| {
            if curved {
                (value / min).ln() / (max / min).ln()
            } else if max > min {
                (value - min) / (max - min)
            } else {
                0.0
            }
        };
        let width = ui.spacing().slider_width.max(1.0);
        let down = ui.input(|input| input.pointer.primary_down());
        let mut scrub = ui
            .data(|data| data.get_temp::<Scrub>(store))
            .filter(|scrub| scrub.owner == key);
        if scrub.is_some() && !down {
            ui.data_mut(|data| data.remove::<Scrub>(store));
            scrub = None;
        }

        let value = self.value;
        let before = value.to_f64();
        if let Some(scrub) = &mut scrub {
            let (travel, at) =
                ui.input(|input| (input.pointer.delta().x, input.pointer.latest_pos()));
            let away = at.map_or(0.0, |at| (at.y - scrub.line).abs());
            let step = f64::from(travel / width * scrub_factor(away));
            scrub.share = (scrub.share + step).clamp(0.0, 1.0);
            ui.data_mut(|data| data.insert_temp(store, *scrub));
            let mut fine = if curved {
                min * (max / min).powf(scrub.share)
            } else {
                min + (max - min) * scrub.share
            };
            if N::INTEGRAL {
                fine = fine.round();
            }
            *value = N::from_f64(fine.clamp(min, max));
        }

        let fine = scrub.is_some();
        let mut slider = egui::Slider::from_get_set(min..=max, |set| {
            // far away the pointer of egui is not the one to follow
            if let Some(set) = set
                && !fine
            {
                *value = N::from_f64(set);
            }
            value.to_f64()
        })
        .logarithmic(self.logarithmic);
        if N::INTEGRAL {
            slider = slider.integer();
        }
        if let Some(suffix) = self.suffix.clone() {
            slider = slider.suffix(suffix);
        }
        if let Some(decimals) = self.decimals {
            slider = slider.fixed_decimals(decimals);
        }
        // the number next to the rail is as wide as its text, which can be
        // more than the room egui keeps for it: the rail gives way, so the
        // slider never gets wider than the space it is in
        let number = {
            let text = format!(
                "{}{}",
                egui::emath::format_with_decimals_in_range(
                    before,
                    self.decimals.unwrap_or(0)..=self.decimals.unwrap_or(3)
                ),
                self.suffix.as_deref().unwrap_or("")
            );
            let font = egui::TextStyle::Button.resolve(ui.style());
            let text_width =
                ui.fonts_mut(|fonts| fonts.layout_no_wrap(text, font, Color32::WHITE).size().x);
            (text_width + 2.0 * ui.spacing().button_padding.x).max(ui.spacing().interact_size.x)
        };
        // what the number took last time, egui shows more decimals than guessed
        let seen = egui::Id::new("slider number").with(key);
        let number = number.max(ui.data(|data| data.get_temp::<f32>(seen)).unwrap_or(0.0));
        let room = ui.available_width() - number - ui.spacing().item_spacing.x;
        if room.is_finite() && room < ui.spacing().slider_width {
            ui.spacing_mut().slider_width = room.max(24.0);
        }
        let rail = ui.spacing().slider_width;
        let mut response = ui.add(slider);
        let took = response.rect.width() - rail - ui.spacing().item_spacing.x;
        if took > number + 0.5 {
            ui.data_mut(|data| data.insert_temp(seen, took));
            ui.ctx()
                .request_discard("a slider number was wider than guessed");
        }

        if fine {
            if value.to_f64() != before {
                response.mark_changed();
            }
        } else if down && response.dragged() {
            let (origin, at) =
                ui.input(|input| (input.pointer.press_origin(), input.pointer.latest_pos()));
            // only the rail, the number next to it is dragged on its own
            if let (Some(origin), Some(at)) = (origin, at)
                && origin.x <= response.rect.left() + width
            {
                let line = response.rect.center().y;
                if scrub_factor((at.y - line).abs()) < 1.0 {
                    let share = share_of(value.to_f64()).clamp(0.0, 1.0);
                    let scrub = Scrub {
                        owner: key,
                        share,
                        line,
                    };
                    ui.data_mut(|data| data.insert_temp(store, scrub));
                }
            }
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_away_a_slider_moves_less() {
        assert_eq!(scrub_factor(0.0), 1.0);
        assert_eq!(scrub_factor(SCRUB_NEAR), 1.0);
        assert_eq!(scrub_factor(SCRUB_NEAR + SCRUB_FALLOFF), 0.5);
        assert!(scrub_factor(300.0) < scrub_factor(150.0));
        assert_eq!(scrub_factor(1.0e6), SCRUB_FINEST);
    }
}
