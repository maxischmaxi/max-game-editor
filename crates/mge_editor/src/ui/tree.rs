//! What the tree tabs share: hierarchy, bones and clips.

use std::hash::Hash;

use bevy_egui::egui::{self, Color32, Pos2, Rect, Response, Sense, pos2, vec2};

use crate::theme::{self, icon};

pub const ROW: f32 = theme::CONTROL;
/// Space between two rows.
pub const GAP: f32 = 1.0;
pub const PITCH: f32 = ROW + GAP;
pub const INDENT: f32 = 14.0;

/// How one row is drawn.
#[derive(Default)]
pub struct Look<'a> {
    pub depth: usize,
    pub icon: &'a str,
    pub name: &'a str,
    /// Letters of the name a search found.
    pub hits: &'a [usize],
    /// Quiet text after the name.
    pub note: &'a str,
    pub selected: bool,
    /// The icon is lit without the row being selected.
    pub lit: bool,
    pub dim: bool,
    /// Whether it is unfolded, `None` with nothing below it.
    pub open: Option<bool>,
}

pub struct Hit {
    pub row: Response,
    /// The caret was clicked.
    pub fold: bool,
}

/// Draws a row at `rect` and tells what the pointer did to it.
pub fn row(
    ui: &mut egui::Ui,
    rect: Rect,
    salt: impl Hash + std::fmt::Debug,
    look: &Look,
    sense: Sense,
) -> Hit {
    let id = ui.id().with(("row", &salt));
    let row = ui.interact(rect, id, sense);
    let hover = ui.ctx().animate_bool_with_time(id, row.hovered(), 0.08);
    let fill = if look.selected {
        theme::ACCENT_SOFT
    } else {
        Color32::TRANSPARENT.lerp_to_gamma(theme::SURFACE, hover)
    };
    let painter = ui.painter().clone();
    painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS), fill);

    let left = rect.left() + 6.0 + look.depth as f32 * INDENT;
    let middle = rect.center().y;
    let mut fold = false;
    if let Some(open) = look.open {
        let caret = Rect::from_center_size(pos2(left + 7.0, middle), vec2(16.0, ROW));
        // registered after the row, so it gets the click
        let hit = ui.interact(caret, ui.id().with(("fold", &salt)), Sense::click());
        let symbol = if open {
            icon::CARET_DOWN
        } else {
            icon::CARET_RIGHT
        };
        let color = if hit.hovered() {
            theme::TEXT
        } else {
            theme::TEXT_WEAK
        };
        painter.text(
            caret.center(),
            egui::Align2::CENTER_CENTER,
            symbol,
            theme::icon_font(11.0),
            color,
        );
        fold = hit.clicked();
    }
    let tint = if look.selected || look.lit {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_WEAK
    };
    painter.text(
        pos2(left + 25.0, middle),
        egui::Align2::CENTER_CENTER,
        look.icon,
        theme::icon_font(15.0),
        tint,
    );
    let text = left + 38.0;
    let plain = match (look.dim, look.selected) {
        (true, _) => theme::TEXT_WEAK,
        (false, true) => theme::TEXT_STRONG,
        (false, false) => theme::TEXT,
    };
    let mut job = theme::highlighted(look.name, look.hits, plain, 13.0);
    if !look.note.is_empty() {
        let format = egui::TextFormat {
            font_id: egui::FontId::proportional(11.5),
            color: theme::TEXT_WEAK,
            valign: egui::Align::Center,
            ..Default::default()
        };
        job.append(look.note, 10.0, format);
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 6.0 - text).max(0.0));
    let galley = painter.layout_job(job);
    painter.galley(
        pos2(text, middle - galley.size().y / 2.0),
        galley,
        theme::TEXT,
    );
    Hit { row, fold }
}

/// Lays out `count` rows inside a scroll area and draws those in view.
/// Returns where the first row starts.
pub fn rows(
    ui: &mut egui::Ui,
    viewport: Rect,
    count: usize,
    reveal: Option<usize>,
    mut row: impl FnMut(&mut egui::Ui, usize, Rect),
) -> Pos2 {
    let width = ui.available_width();
    let origin = ui.cursor().min;
    let place = |index: usize| {
        Rect::from_min_size(origin + vec2(0.0, index as f32 * PITCH), vec2(width, ROW))
    };
    ui.allocate_rect(
        Rect::from_min_size(origin, vec2(width, count as f32 * PITCH)),
        Sense::hover(),
    );
    if let Some(index) = reveal {
        ui.scroll_to_rect(place(index), None);
    }
    let first = (viewport.min.y / PITCH).floor().max(0.0) as usize;
    let last = ((viewport.max.y / PITCH).ceil().max(0.0) as usize).min(count);
    for index in first..last {
        row(ui, index, place(index));
    }
    origin
}

/// Search field of a tab, leaves room for `buttons` icon buttons after it.
pub fn search(
    ui: &mut egui::Ui,
    salt: &str,
    hint: &str,
    buttons: usize,
    query: &mut String,
    focus: &mut bool,
) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let taken = buttons as f32 * (theme::CONTROL + 4.0) + 24.0;
    let width = (ui.available_width() - taken).max(60.0);
    let field = ui.add(
        egui::TextEdit::singleline(query)
            .id(egui::Id::new(salt))
            .desired_width(width)
            .hint_text(hint),
    );
    if std::mem::take(focus) {
        field.request_focus();
    }
    if field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        query.clear();
    }
}

/// The rows of a tab and the status line below them, out of what is left of it.
pub fn areas(ui: &egui::Ui) -> (Rect, Rect) {
    let mut rest = ui.available_rect_before_wrap();
    if !rest.height().is_finite() {
        rest.set_height(480.0);
    }
    let footer = Rect::from_min_max(pos2(rest.left(), rest.bottom() - ROW), rest.max);
    let body = Rect::from_min_max(rest.min, pos2(rest.right(), footer.top() - 4.0));
    (body, footer)
}

/// Quiet line below the rows.
pub fn status(ui: &mut egui::Ui, text: String) {
    let text = egui::RichText::new(text).size(11.5).color(theme::TEXT_WEAK);
    ui.horizontal_centered(|ui| {
        ui.add_space(4.0);
        ui.add(egui::Label::new(text).truncate());
    });
}

/// How many rows the keys move the selection by, when one of them was pressed.
pub fn step(ui: &egui::Ui) -> Option<isize> {
    [
        (egui::Key::ArrowDown, 1),
        (egui::Key::ArrowUp, -1),
        (egui::Key::PageDown, 12),
        (egui::Key::PageUp, -12),
        (egui::Key::End, isize::MAX / 2),
        (egui::Key::Home, isize::MIN / 2),
    ]
    .into_iter()
    .find(|(key, _)| ui.input(|input| input.key_pressed(*key)))
    .map(|(_, step)| step)
}

/// The row `step` away from `at`, among `count` rows.
pub fn stepped(at: Option<usize>, step: isize, count: usize) -> usize {
    let last = count as isize - 1;
    let next = match at {
        Some(at) => (at as isize + step).clamp(0, last),
        None if step > 0 => 0,
        None => last,
    };
    next.max(0) as usize
}
