//! Asset browser: everything in the project in one searchable place.

use bevy_egui::egui::{self, Color32, Rect, Sense, pos2, vec2};
use mge_format::{AssetRef, ComponentDef, MaterialDef, ModelDef};

use crate::{
    browse::{self, Item, Kind, Sort},
    state::{Doomed, Editor, ImportPick, Rename, RenameTarget},
    theme::{self, icon},
    thumbnails::{self, Picture},
};

/// Asset dragged out of the browser, named by its path.
pub struct Dragged(pub String);

const ROW: f32 = theme::CONTROL;
const SIDE: f32 = 190.0;
/// Below this width the list only shows names.
const WIDE: f32 = 520.0;
const LABEL: f32 = 24.0;
const TILES: std::ops::RangeInclusive<f32> = 64.0..=192.0;
/// Columns right of the name: sort key, title, width.
const COLUMNS: [(Sort, &str, f32); 4] = [
    (Sort::Kind, "Kind", 78.0),
    (Sort::Size, "Size", 70.0),
    (Sort::Modified, "Modified", 84.0),
    (Sort::Uses, "Uses", 48.0),
];

enum Action {
    Import(ImportPick),
    Refresh,
    NewMaterial,
    NewShaderMaterial,
    NewPrefab,
    NewInterface,
    /// An empty effect, or one of the starters.
    NewEffect(Option<&'static str>),
    /// An empty sheet, or one of an image.
    NewSheet(Option<String>),
    /// A cue of the picked sound files.
    NewCue,
    NewBehavior,
    /// What a double click does.
    Open(String),
    Place(String),
    Animate(String),
    Apply(String),
    Duplicate(String),
    Rename(String),
    Delete(Vec<String>),
    Reveal(String),
    OpenFile(String),
    /// Reads the file again from where it was imported from.
    Reimport(String),
    /// Switches a picture between blending and the nearest pixel.
    Filter(String, mge_format::TextureFilter),
}

/// What the parts of one frame share.
struct Pass {
    action: Option<Action>,
    rename: Option<Rename>,
    renamed: Option<bool>,
    /// Holds the keyboard focus of the browser.
    back: egui::Id,
    has_mesh: bool,
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    editor.browser.filter.sort = editor.settings.assets_sort;
    editor.browser.filter.descending = editor.settings.assets_descending;
    editor.browser.refresh(&editor.project);

    let full = ui.available_rect_before_wrap();
    // registered first, so it only gets what nothing above it takes
    let back = ui.interact(full, ui.id().with("back"), Sense::click());
    let has_mesh = editor
        .selection
        .and_then(|id| editor.entity(id))
        .is_some_and(|entity| {
            entity
                .components
                .iter()
                .any(|component| matches!(component, ComponentDef::Mesh(_)))
        });
    let mut pass = Pass {
        action: editor.browser.dropped.take().map(Action::Place),
        rename: editor.rename.take(),
        renamed: None,
        back: back.id,
        has_mesh,
    };
    // space and enter click whatever has the focus, only the mouse counts
    if back.clicked() && ui.input(|input| input.pointer.primary_clicked()) {
        back.request_focus();
        editor.browser.picked.clear();
    }
    back.context_menu(|ui| background_menu(ui, editor, &mut pass));
    if pass.rename.is_none() {
        keys(ui, editor, &mut pass, &back);
    }

    toolbar(ui, editor, &mut pass);
    ui.add_space(4.0);
    let mut rest = ui.available_rect_before_wrap();
    if !rest.height().is_finite() {
        rest.set_height(480.0);
    }
    let footer = Rect::from_min_max(pos2(rest.left(), rest.bottom() - ROW), rest.max);
    let body = Rect::from_min_max(rest.min, pos2(rest.right(), footer.top() - 4.0));
    let side = (body.width() > SIDE * 2.2).then(|| body.with_max_x(body.left() + SIDE));
    let main = side.map_or(body, |side| body.with_min_x(side.right() + 8.0));
    if let Some(side) = side {
        part(ui, side, |ui| sidebar(ui, editor));
        ui.painter()
            .vline(side.right() + 4.0, body.y_range(), (1.0, theme::BORDER));
    }
    part(ui, main, |ui| content(ui, editor, &mut pass));
    part(ui, footer, |ui| status(ui, editor));
    ui.allocate_rect(rest, Sense::hover());

    editor.rename = pass.rename;
    if let Some(keep) = pass.renamed {
        editor.finish_rename(keep);
    }
    if let Some(action) = pass.action {
        run(editor, action);
    }
}

/// A part of the browser with a place of its own.
pub(super) fn part(ui: &mut egui::Ui, rect: Rect, add: impl FnOnce(&mut egui::Ui)) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        add(ui);
    });
}

fn columns_id() -> egui::Id {
    egui::Id::new("asset columns")
}

fn width_id() -> egui::Id {
    egui::Id::new("asset list width")
}

fn keys(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, back: &egui::Response) {
    let focused = back.has_focus();
    let free = ui.memory(|memory| memory.focused().is_none());
    let find = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::F);
    if (focused || (free && ui.rect_contains_pointer(back.rect)))
        && ui.input_mut(|input| input.consume_shortcut(&find))
    {
        editor.browser.focus_search = true;
    }
    if !focused {
        return;
    }
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            back.id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
                ..Default::default()
            },
        );
    });
    let columns = ui
        .data(|data| data.get_temp::<usize>(columns_id()))
        .unwrap_or(1) as isize;
    let (shift, command) = ui.input(|input| (input.modifiers.shift, input.modifiers.command));
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    let far = 1_000_000_000;
    let step = [
        (egui::Key::ArrowDown, columns),
        (egui::Key::ArrowUp, -columns),
        (egui::Key::ArrowRight, 1),
        (egui::Key::ArrowLeft, -1),
        (egui::Key::PageDown, columns * 8),
        (egui::Key::PageUp, -columns * 8),
        (egui::Key::End, far),
        (egui::Key::Home, -far),
    ]
    .into_iter()
    .find(|(key, _)| pressed(*key));
    if let Some((_, step)) = step
        && let Some(path) = editor.browser.step(step, shift)
    {
        follow(editor, &path);
    }
    let cursor = editor.browser.cursor.clone();
    if pressed(egui::Key::Space)
        && let Some(item) = cursor.as_deref().and_then(|path| editor.browser.item(path))
    {
        let item = item.clone();
        listen(editor, &item);
    }
    if pressed(egui::Key::Enter)
        && let Some(path) = cursor.clone()
    {
        pass.action = Some(Action::Open(path));
    }
    if pressed(egui::Key::F2)
        && let Some(path) = cursor
    {
        pass.action = Some(Action::Rename(path));
    }
    if pressed(egui::Key::Delete) && !editor.browser.picked.is_empty() {
        pass.action = Some(Action::Delete(
            editor.browser.picked.iter().cloned().collect(),
        ));
    }
    if command && pressed(egui::Key::A) {
        editor.browser.pick_all();
    }
    if pressed(egui::Key::Escape) {
        if editor.browser.filter.query.is_empty() {
            editor.browser.picked.clear();
        } else {
            editor.browser.filter.query.clear();
        }
    }
    // typing starts a search
    let typed: String = ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    });
    if !command && !typed.trim().is_empty() {
        editor.browser.filter.query.push_str(&typed);
        editor.browser.focus_search = true;
    }
}

/// A picked material or sound cue is the one the inspector shows.
fn follow(editor: &mut Editor, path: &str) {
    let Some(item) = editor.browser.item(path) else {
        return;
    };
    match item.kind {
        Kind::Material => editor.selected_material = Some(item.index),
        Kind::Cue => {
            editor.selected_cue = Some(item.name.clone());
            editor.selected_material = None;
        }
        _ => {}
    }
}

/// Plays a sound or a cue, or stops it when it plays.
fn listen(editor: &mut Editor, item: &Item) {
    match item.kind {
        Kind::Sound => editor.sound.toggle_file(&item.path),
        Kind::Cue => {
            if let Some(doc) = editor.project.cues.get(item.index) {
                editor.sound.toggle_cue(&item.path, &doc.def);
            }
        }
        _ => {}
    }
}

fn toolbar(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let id = egui::Id::new("asset search");
        let width = (ui.available_width() * 0.35).clamp(140.0, 320.0);
        let field = ui.add(
            egui::TextEdit::singleline(&mut editor.browser.filter.query)
                .id(id)
                .desired_width(width)
                .hint_text("Search assets"),
        );
        if std::mem::take(&mut editor.browser.focus_search) {
            field.request_focus();
            // what was typed in the list goes on at the end
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let end = egui::text::CCursor::new(editor.browser.filter.query.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), id);
        }
        let pressed = |key| ui.input(|input| input.key_pressed(key));
        let down = field.has_focus() && pressed(egui::Key::ArrowDown);
        let enter = field.lost_focus() && pressed(egui::Key::Enter);
        if field.lost_focus() && pressed(egui::Key::Escape) {
            editor.browser.filter.query.clear();
            ui.memory_mut(|memory| memory.request_focus(pass.back));
        }
        if down || enter {
            // on to the best hit
            editor.browser.refresh(&editor.project);
            editor.browser.cursor = None;
            if let Some(path) = editor.browser.step(1, false) {
                follow(editor, &path);
            }
            ui.memory_mut(|memory| memory.request_focus(pass.back));
        }
        if !editor.browser.filter.query.is_empty()
            && theme::icon_button(ui, icon::X, "Clear the search").clicked()
        {
            editor.browser.filter.query.clear();
        }
        theme::divider(ui);

        ui.menu_button(theme::with_icon(icon::PLUS, "New", theme::TEXT), |ui| {
            create_items(ui, pass);
        });
        ui.menu_button(
            theme::with_icon(icon::DOWNLOAD_SIMPLE, "Import", theme::TEXT),
            |ui| import_items(ui, pass),
        )
        .response
        .on_hover_text("Files can also be dropped onto the window");
        if theme::icon_button(ui, icon::ARROWS_COUNTER_CLOCKWISE, "Rescan the folder").clicked() {
            pass.action = Some(Action::Refresh);
        }
        theme::divider(ui);

        let settings = &mut editor.settings;
        egui::ComboBox::from_id_salt("asset sort")
            .selected_text(settings.assets_sort.label())
            .width(92.0)
            .show_ui(ui, |ui| {
                for sort in Sort::ALL {
                    ui.selectable_value(&mut settings.assets_sort, sort, sort.label());
                }
            })
            .response
            .on_hover_text("Order of the assets");
        let (arrow, tip) = if settings.assets_descending {
            (icon::SORT_DESCENDING, "Descending")
        } else {
            (icon::SORT_ASCENDING, "Ascending")
        };
        if theme::icon_button(ui, arrow, tip).clicked() {
            settings.assets_descending ^= true;
        }
        theme::icon_toggle(
            ui,
            &mut settings.assets_grid,
            icon::SQUARES_FOUR,
            "Tiles with previews",
        );
        if settings.assets_grid {
            if theme::icon_button(ui, icon::MINUS, "Smaller tiles").clicked() {
                settings.assets_tile -= 16.0;
            }
            if theme::icon_button(ui, icon::PLUS, "Larger tiles").clicked() {
                settings.assets_tile += 16.0;
            }
            settings.assets_tile = settings.assets_tile.clamp(*TILES.start(), *TILES.end());
        }
    });
}

fn create_items(ui: &mut egui::Ui, pass: &mut Pass) {
    if theme::menu_item(ui, icon::PALETTE, "Material") {
        pass.action = Some(Action::NewMaterial);
    }
    if theme::menu_item(ui, icon::CODE, "Shader Material") {
        pass.action = Some(Action::NewShaderMaterial);
    }
    if theme::menu_item(ui, icon::PACKAGE, "Prefab") {
        pass.action = Some(Action::NewPrefab);
    }
    if theme::menu_item(ui, icon::LAYOUT, "Interface") {
        pass.action = Some(Action::NewInterface);
    }
    if theme::menu_item(ui, icon::WAVEFORM, "Sound Cue") {
        pass.action = Some(Action::NewCue);
    }
    if theme::menu_item(ui, icon::GRID_FOUR, "Sprite Sheet") {
        pass.action = Some(Action::NewSheet(None));
    }
    if theme::menu_item(ui, icon::TREE_STRUCTURE, "Behavior Tree") {
        pass.action = Some(Action::NewBehavior);
    }
    if theme::menu_item(ui, icon::SPARKLE, "Effect") {
        pass.action = Some(Action::NewEffect(None));
    }
    ui.menu_button(
        theme::with_icon(icon::SPARKLE, "Starter Effect", theme::TEXT),
        |ui| {
            for name in crate::vfx_edit::STARTERS {
                if theme::menu_item(ui, icon::SPARKLE, name) {
                    pass.action = Some(Action::NewEffect(Some(name)));
                }
            }
        },
    );
}

fn import_items(ui: &mut egui::Ui, pass: &mut Pass) {
    if theme::menu_item(ui, icon::DOWNLOAD_SIMPLE, "Files") {
        pass.action = Some(Action::Import(ImportPick::Files));
    }
    if theme::menu_item(ui, icon::FOLDER_OPEN, "Folder") {
        pass.action = Some(Action::Import(ImportPick::Folder));
    }
}

fn background_menu(ui: &mut egui::Ui, editor: &Editor, pass: &mut Pass) {
    import_items(ui, pass);
    ui.separator();
    create_items(ui, pass);
    ui.separator();
    if theme::menu_item(ui, icon::ARROWS_COUNTER_CLOCKWISE, "Rescan Folder") {
        pass.action = Some(Action::Refresh);
    }
    let root = editor.project.root.display().to_string();
    theme::copy_item(ui, "Copy Project Path", &root);
}

fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Material => icon::PALETTE,
        Kind::Prefab => icon::PACKAGE,
        Kind::Interface => icon::LAYOUT,
        Kind::Model => icon::CUBE,
        Kind::Animation => icon::PERSON_SIMPLE_WALK,
        Kind::Behavior => icon::TREE_STRUCTURE,
        Kind::Texture => icon::FILE_IMAGE,
        Kind::Sound => icon::SPEAKER_HIGH,
        Kind::Cue => icon::WAVEFORM,
        Kind::Effect => icon::SPARKLE,
        Kind::SpriteSheet => icon::GRID_FOUR,
        Kind::Shader => icon::FILE_CODE,
        Kind::Other => icon::FILE,
    }
}

fn sidebar(ui: &mut egui::Ui, editor: &mut Editor) {
    egui::ScrollArea::vertical()
        .id_salt("side")
        .auto_shrink(false)
        .show(ui, |ui| {
            let browser = &mut editor.browser;
            let total = browser.items.len().to_string();
            let all = browser.filter.kind.is_none() && !browser.filter.unused;
            if theme::list_row_detail(ui, all, 0, icon::STACK, "All", &total, false).clicked() {
                browser.filter.kind = None;
                browser.filter.unused = false;
            }
            for kind in Kind::ALL {
                let count = browser.counts[kind as usize];
                let on = browser.filter.kind == Some(kind);
                let text = kind.label();
                let row = theme::list_row_detail(
                    ui,
                    on,
                    0,
                    kind_icon(kind),
                    text,
                    &count.to_string(),
                    count == 0,
                );
                if row.clicked() {
                    browser.filter.kind = (!on).then_some(kind);
                }
            }
            let unused = browser.filter.unused;
            if theme::list_row_detail(ui, unused, 0, icon::FUNNEL, "Unused", "", false)
                .on_hover_text("Only what no map, prefab or material refers to")
                .clicked()
            {
                browser.filter.unused = !unused;
            }

            ui.add_space(6.0);
            theme::section(ui, "Folders");
            let everywhere = browser.filter.folder.is_none();
            if theme::list_row_detail(ui, everywhere, 0, icon::FOLDERS, "Everywhere", "", false)
                .clicked()
            {
                browser.filter.folder = None;
            }
            let mut clicked = None;
            for folder in &browser.folders {
                // shown when every folder above it is open
                let shown = folder
                    .path
                    .char_indices()
                    .filter(|(_, letter)| *letter == '/')
                    .all(|(at, _)| browser.open_folders.contains(&folder.path[..at]));
                if !shown {
                    continue;
                }
                let open = folder.parent && browser.open_folders.contains(&folder.path);
                let symbol = if open {
                    icon::FOLDER_OPEN
                } else {
                    icon::FOLDER
                };
                let on = browser.filter.folder.as_deref() == Some(folder.path.as_str());
                let row = theme::list_row_detail(
                    ui,
                    on,
                    folder.depth,
                    symbol,
                    &folder.name,
                    &folder.count.to_string(),
                    false,
                );
                if row.clicked() {
                    clicked = Some((folder.path.clone(), folder.parent, on));
                }
            }
            if let Some((path, parent, on)) = clicked {
                // a click on the chosen folder only folds it
                if parent
                    && (on || !browser.open_folders.contains(&path))
                    && !browser.open_folders.remove(&path)
                {
                    browser.open_folders.insert(path.clone());
                }
                browser.filter.folder = Some(path);
            }
        });
}

fn content(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass) {
    // the search may have changed in this frame
    editor.browser.refresh(&editor.project);
    let count = editor.browser.results.len();
    if count == 0 {
        let text = if editor.browser.items.is_empty() {
            "No assets yet. Import files or drop them onto the window."
        } else {
            "Nothing matches."
        };
        ui.add_space(24.0);
        ui.vertical_centered(|ui| ui.weak(text));
        return;
    }
    let grid = editor.settings.assets_grid;
    if !grid {
        header(ui, editor);
    }
    let tile = editor.settings.assets_tile;
    let gap = if grid { 8.0 } else { 2.0 };
    egui::ScrollArea::vertical()
        .id_salt("items")
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            let width = ui.available_width();
            let origin = ui.cursor().min;
            let cell = if grid {
                vec2(tile, tile + LABEL)
            } else {
                vec2(width, ROW)
            };
            let columns = if grid {
                (((width + gap) / (cell.x + gap)).floor() as usize).max(1)
            } else {
                1
            };
            let pitch = cell.y + gap;
            let rows = count.div_ceil(columns);
            let place = |position: usize| {
                let at = vec2(
                    (position % columns) as f32 * (cell.x + gap),
                    (position / columns) as f32 * pitch,
                );
                Rect::from_min_size(origin + at, cell)
            };
            ui.allocate_rect(
                Rect::from_min_size(origin, vec2(width, rows as f32 * pitch)),
                Sense::hover(),
            );
            ui.data_mut(|data| {
                data.insert_temp(columns_id(), columns);
                data.insert_temp(width_id(), width);
            });
            if std::mem::take(&mut editor.browser.reveal)
                && let Some(position) = editor
                    .browser
                    .cursor
                    .as_deref()
                    .and_then(|cursor| editor.browser.position(cursor))
            {
                ui.scroll_to_rect(place(position), None);
            }
            let first = (viewport.min.y / pitch).floor().max(0.0) as usize;
            let last = ((viewport.max.y / pitch).ceil().max(0.0) as usize).min(rows);
            for position in first * columns..(last * columns).min(count) {
                let Some(item) = editor.browser.result(position).cloned() else {
                    continue;
                };
                entry(ui, editor, pass, &item, place(position), grid);
            }
        });
}

/// Places of the columns right of the name, from the left.
fn cells(row: Rect) -> [Rect; 4] {
    let mut right = row.right() - 8.0;
    let mut cells = [Rect::NOTHING; 4];
    for (cell, (_, _, width)) in cells.iter_mut().zip(COLUMNS).rev() {
        *cell = Rect::from_min_max(pos2(right - width, row.top()), pos2(right, row.bottom()));
        right -= width;
    }
    cells
}

/// Titles of the list, a click sorts by that column.
fn header(ui: &mut egui::Ui, editor: &mut Editor) {
    let width = ui
        .data(|data| data.get_temp::<f32>(width_id()))
        .unwrap_or(ui.available_width())
        .min(ui.available_width());
    let (row, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let wide = row.width() > WIDE;
    let cells = cells(row);
    let name = row.with_max_x(if wide { cells[0].left() } else { row.right() });
    let mut titles = vec![(Sort::Name, "Name", name.with_min_x(name.left() + 30.0))];
    if wide {
        titles.extend(
            COLUMNS
                .iter()
                .zip(cells)
                .map(|((sort, title, _), cell)| (*sort, *title, cell)),
        );
    }
    let settings = &mut editor.settings;
    for (sort, title, rect) in titles {
        let response = ui.interact(rect, ui.id().with(("title", title)), Sense::click());
        let sorted = settings.assets_sort == sort;
        let arrow = match (sorted, settings.assets_descending) {
            (false, _) => "",
            (true, false) => "  ↑",
            (true, true) => "  ↓",
        };
        let color = if sorted || response.hovered() {
            theme::TEXT
        } else {
            theme::TEXT_WEAK
        };
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            format!("{title}{arrow}"),
            egui::FontId::proportional(11.5),
            color,
        );
        if response.clicked() {
            if sorted {
                settings.assets_descending ^= true;
            } else {
                settings.assets_sort = sort;
                settings.assets_descending = false;
            }
        }
    }
    ui.painter()
        .hline(row.x_range(), row.bottom(), (1.0, theme::BORDER));
}

/// How an asset is shown besides its name.
enum Look {
    Icon(&'static str),
    Picture(Picture),
    /// A material: its color and the texture it tints.
    Color(Color32, Option<Picture>),
}

fn look(editor: &mut Editor, item: &Item) -> Look {
    match item.kind {
        Kind::Texture if thumbnails::supported(&item.path) => editor
            .thumbnails
            .get(&item.path, item.modified)
            .map_or(Look::Icon(icon::FILE_IMAGE), Look::Picture),
        Kind::Material => {
            let Some(material) = editor.project.materials.get(item.index) else {
                return Look::Icon(icon::PALETTE);
            };
            match material.def {
                MaterialDef::Custom(_) => return Look::Icon(icon::CODE),
                MaterialDef::Graph(_) => return Look::Icon(icon::GRAPH),
                MaterialDef::Standard(_) => {}
            }
            let base = material.def.base();
            let [red, green, blue, _] = base.base_color.0;
            let color = Color32::from(egui::Rgba::from_rgb(red, green, blue));
            let texture = base
                .base_color_texture
                .as_ref()
                .map(|texture| texture.as_str().to_owned())
                .filter(|texture| thumbnails::supported(texture));
            let picture = texture.and_then(|texture| {
                let modified = editor.browser.item(&texture).and_then(|file| file.modified);
                editor.thumbnails.get(&texture, modified)
            });
            Look::Color(color, picture)
        }
        kind => Look::Icon(kind_icon(kind)),
    }
}

fn paint_look(painter: &egui::Painter, rect: Rect, look: &Look, tint: Color32) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    // a picture keeps its shape
    let fit = |picture: &Picture| {
        let scale = (rect.width() / picture.size.x).min(rect.height() / picture.size.y);
        Rect::from_center_size(rect.center(), picture.size * scale)
    };
    let radius = (rect.width() * 0.12).min(6.0);
    match look {
        Look::Icon(symbol) => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                symbol,
                theme::icon_font((rect.width() * 0.5).clamp(15.0, 56.0)),
                tint,
            );
        }
        Look::Picture(picture) => {
            painter.image(picture.texture, fit(picture), whole, Color32::WHITE);
        }
        Look::Color(color, Some(picture)) => {
            painter.image(picture.texture, fit(picture), whole, *color);
        }
        Look::Color(color, None) => {
            painter.rect_filled(rect, radius, *color);
        }
    }
}

/// The name with the letters the search hit set apart.
fn name_job(
    editor: &mut Editor,
    item: &Item,
    selected: bool,
    folder: bool,
) -> egui::text::LayoutJob {
    let hits = if editor.browser.filter.query.is_empty() {
        Vec::new()
    } else {
        editor.browser.hits(&item.name)
    };
    let plain = if selected {
        theme::TEXT_STRONG
    } else {
        theme::TEXT
    };
    let mut job = theme::highlighted(&item.name, &hits, plain, 13.0);
    if folder && !item.folder().is_empty() {
        let format = egui::TextFormat {
            font_id: egui::FontId::proportional(11.5),
            color: theme::TEXT_WEAK,
            valign: egui::Align::Center,
            ..Default::default()
        };
        job.append(item.folder(), 10.0, format);
    }
    job
}

fn names(target: &RenameTarget, item: &Item) -> bool {
    match target {
        RenameTarget::Material(index) => item.kind == Kind::Material && item.index == *index,
        RenameTarget::Prefab(index) => item.kind == Kind::Prefab && item.index == *index,
        RenameTarget::Interface(index) => item.kind == Kind::Interface && item.index == *index,
        RenameTarget::Cue(index) => item.kind == Kind::Cue && item.index == *index,
        RenameTarget::Effect(index) => item.kind == Kind::Effect && item.index == *index,
        RenameTarget::Sheet(index) => item.kind == Kind::SpriteSheet && item.index == *index,
        RenameTarget::File(file) => {
            let document = matches!(
                item.kind,
                Kind::Material
                    | Kind::Prefab
                    | Kind::Interface
                    | Kind::Cue
                    | Kind::Effect
                    | Kind::SpriteSheet
            );
            !document && *file == item.path
        }
        _ => false,
    }
}

/// One asset, as a row or as a tile.
fn entry(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    pass: &mut Pass,
    item: &Item,
    rect: Rect,
    grid: bool,
) {
    let id = ui.id().with(("item", &item.path));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let selected = editor.browser.picked.contains(&item.path);
    let at_cursor = editor.browser.cursor.as_deref() == Some(item.path.as_str());
    let hover = ui
        .ctx()
        .animate_bool_with_time(id, response.hovered(), 0.08);
    let fill = if selected {
        theme::ACCENT_SOFT
    } else {
        Color32::TRANSPARENT.lerp_to_gamma(theme::SURFACE, hover)
    };
    let corners = egui::CornerRadius::same(theme::RADIUS);
    let painter = ui.painter().clone();
    painter.rect_filled(rect, corners, fill);
    if at_cursor && ui.memory(|memory| memory.has_focus(pass.back)) {
        painter.rect_stroke(
            rect,
            corners,
            (1.0, theme::ACCENT),
            egui::StrokeKind::Inside,
        );
    }

    let tint = if selected {
        theme::ACCENT_HOVER
    } else {
        theme::TEXT_WEAK
    };
    let look = look(editor, item);
    let name_rect = if grid {
        let picture = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width())).shrink(6.0);
        if !matches!(look, Look::Icon(_)) || item.kind == Kind::Texture {
            painter.rect_filled(picture, 4.0, theme::BG);
        }
        paint_look(&painter, picture.shrink(2.0), &look, tint);
        Rect::from_min_max(
            pos2(rect.left() + 2.0, rect.bottom() - LABEL),
            rect.max - vec2(2.0, 2.0),
        )
    } else {
        let picture =
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(18.0, 18.0));
        paint_look(&painter, picture, &look, tint);
        let wide = rect.width() > WIDE;
        let cells = cells(rect);
        if wide {
            let uses = if matches!(item.kind, Kind::Shader | Kind::Other) && item.uses == 0 {
                String::new()
            } else {
                item.uses.to_string()
            };
            let texts = [
                item.kind.label().to_owned(),
                browse::size_text(item.size),
                item.modified.map(browse::age_text).unwrap_or_default(),
                uses,
            ];
            for (cell, text) in cells.iter().zip(texts) {
                painter.text(
                    cell.left_center(),
                    egui::Align2::LEFT_CENTER,
                    text,
                    egui::FontId::proportional(11.5),
                    theme::TEXT_WEAK,
                );
            }
        }
        let right = if wide {
            cells[0].left() - 8.0
        } else {
            rect.right() - 6.0
        };
        Rect::from_min_max(
            pos2(rect.left() + 30.0, rect.top()),
            pos2(right, rect.bottom()),
        )
    };

    if let Some(rename) = pass
        .rename
        .as_mut()
        .filter(|rename| names(&rename.target, item))
    {
        let edit = name_rect.expand2(vec2(4.0, 0.0)).shrink2(vec2(0.0, 1.0));
        let field = ui.put(
            edit,
            egui::TextEdit::singleline(&mut rename.text).margin(egui::Margin::symmetric(6, 2)),
        );
        if std::mem::take(&mut rename.fresh) {
            field.request_focus();
        } else if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            pass.renamed = Some(false);
        } else if field.lost_focus() {
            pass.renamed = Some(true);
        }
        return;
    }

    // folders only tell something when several are mixed
    let folder = !grid && editor.browser.filter.folder.is_none();
    let mut job = name_job(editor, item, selected, folder);
    job.wrap = egui::text::TextWrapping::truncate_at_width(name_rect.width());
    let galley = painter.layout_job(job);
    let left = if grid {
        name_rect.center().x - galley.size().x / 2.0
    } else {
        name_rect.left()
    };
    painter.galley(
        pos2(left, name_rect.center().y - galley.size().y / 2.0),
        galley,
        theme::TEXT,
    );

    let playing = editor.sound.is_playing(&item.path);
    if matches!(item.kind, Kind::Sound | Kind::Cue) && (playing || ui.rect_contains_pointer(rect)) {
        let button = if grid {
            let corner = pos2(rect.right() - 10.0, rect.top() + rect.width() - 10.0);
            Rect::from_min_max(corner - vec2(24.0, 24.0), corner)
        } else {
            Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(20.0, 20.0))
        };
        let play = ui.interact(button, id.with("play"), Sense::click());
        let fill = if play.hovered() {
            theme::ACCENT_HOVER
        } else {
            theme::ACCENT
        };
        painter.rect_filled(button, button.height() / 2.0, fill);
        painter.text(
            button.center(),
            egui::Align2::CENTER_CENTER,
            if playing { icon::STOP } else { icon::PLAY },
            egui::FontId::proportional(12.0),
            theme::BG,
        );
        if play
            .on_hover_text(if playing { "Stop" } else { "Play" })
            .clicked()
        {
            listen(editor, item);
        }
    }

    if response.clicked() {
        let (toggle, range) = ui.input(|input| (input.modifiers.command, input.modifiers.shift));
        editor.browser.pick(&item.path, toggle, range);
        ui.memory_mut(|memory| memory.request_focus(pass.back));
        if !toggle && !range {
            follow(editor, &item.path);
        }
    }
    if response.double_clicked() {
        pass.action = Some(Action::Open(item.path.clone()));
    }
    if response.secondary_clicked() && !selected {
        editor.browser.pick(&item.path, false, false);
    }
    response.context_menu(|ui| item_menu(ui, editor, pass, item));
    let placed = matches!(
        item.kind,
        Kind::Model | Kind::Prefab | Kind::Sound | Kind::Effect | Kind::SpriteSheet
    );
    if placed {
        response.dnd_set_drag_payload(Dragged(item.path.clone()));
        if response.dragged()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
        {
            // the name follows the pointer into the viewport
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("asset drag"));
            ui.ctx().layer_painter(layer).text(
                pointer + vec2(14.0, 10.0),
                egui::Align2::LEFT_TOP,
                &item.name,
                egui::FontId::proportional(13.0),
                theme::TEXT_STRONG,
            );
        }
    }
    response.on_hover_ui(|ui| {
        ui.label(theme::strong(item.name.as_str()));
        ui.weak(&item.path);
        let mut facts = vec![item.kind.label().to_owned(), browse::size_text(item.size)];
        if let Some(modified) = item.modified {
            facts.push(browse::age_text(modified));
        }
        facts.push(format!("used {} times", item.uses));
        ui.weak(facts.join("  ·  "));
    });
}

fn full_path(editor: &Editor, path: &str) -> String {
    editor.project.root.join(path).display().to_string()
}

fn item_menu(ui: &mut egui::Ui, editor: &Editor, pass: &mut Pass, item: &Item) {
    let picked = &editor.browser.picked;
    if picked.len() > 1 && picked.contains(&item.path) {
        let paths: Vec<String> = picked.iter().cloned().collect();
        theme::copy_item(ui, "Copy Project Paths", &paths.join("\n"));
        ui.separator();
        if theme::menu_item(ui, icon::TRASH, &format!("Delete {} Items", paths.len())) {
            pass.action = Some(Action::Delete(paths));
        }
        return;
    }
    let path = || item.path.clone();
    let edited = item.kind == Kind::Prefab && editor.active_prefab == Some(item.index);
    match item.kind {
        Kind::Material => {
            if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Edit") {
                pass.action = Some(Action::Open(path()));
            }
            if theme::menu_item_enabled(ui, pass.has_mesh, icon::PAINT_BRUSH, "Apply to Selection")
            {
                pass.action = Some(Action::Apply(path()));
            }
            if theme::menu_item(ui, icon::COPY, "Duplicate") {
                pass.action = Some(Action::Duplicate(path()));
            }
        }
        Kind::Prefab => {
            if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Edit") {
                pass.action = Some(Action::Open(path()));
            }
            if theme::menu_item_enabled(ui, !edited, icon::PLUS, "Place in Map") {
                pass.action = Some(Action::Place(path()));
            }
        }
        Kind::Sound => {
            if theme::menu_item(ui, icon::PLAY, "Play") {
                pass.action = Some(Action::Open(path()));
            }
            if theme::menu_item(ui, icon::WAVEFORM, "New Sound Cue") {
                pass.action = Some(Action::NewCue);
            }
        }
        Kind::Texture if thumbnails::supported(&item.path) => {
            if theme::menu_item(ui, icon::GRID_FOUR, "Create Sprite Sheet") {
                pass.action = Some(Action::NewSheet(Some(path())));
            }
            use mge_format::TextureFilter;
            let nearest =
                editor.project.world.filter(&AssetRef::new(&item.path)) == TextureFilter::Nearest;
            let mut on = nearest;
            if ui
                .checkbox(&mut on, "Pixel Art (nearest pixel)")
                .on_hover_text("Draws the picture without blending its pixels")
                .clicked()
            {
                let filter = if on {
                    TextureFilter::Nearest
                } else {
                    TextureFilter::Linear
                };
                pass.action = Some(Action::Filter(path(), filter));
                ui.close();
            }
        }
        Kind::Animation
        | Kind::Behavior
        | Kind::Interface
        | Kind::Cue
        | Kind::Effect
        | Kind::SpriteSheet => {
            if theme::menu_item(ui, icon::PENCIL_SIMPLE, "Edit") {
                pass.action = Some(Action::Open(path()));
            }
        }
        Kind::Model => {
            if theme::menu_item(ui, icon::PLUS, "Place in Map") {
                pass.action = Some(Action::Place(path()));
            }
            if theme::menu_item(ui, icon::PERSON_SIMPLE_WALK, "Animate") {
                pass.action = Some(Action::Animate(path()));
            }
            if theme::menu_item(ui, icon::ARROW_SQUARE_OUT, "Open") {
                pass.action = Some(Action::OpenFile(path()));
            }
        }
        _ => {
            if theme::menu_item(ui, icon::ARROW_SQUARE_OUT, "Open") {
                pass.action = Some(Action::OpenFile(path()));
            }
        }
    }
    let imported = (editor.project.world.imports.get(&AssetRef::new(&item.path)))
        .is_some_and(|import| import.source.is_some());
    if imported && theme::menu_item(ui, icon::ARROW_CLOCKWISE, "Reimport") {
        pass.action = Some(Action::Reimport(path()));
    }
    if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
        pass.action = Some(Action::Rename(path()));
    }
    ui.separator();
    theme::copy_item(ui, "Copy Name", &item.name);
    theme::copy_item(ui, "Copy Project Path", &item.path);
    theme::copy_item(ui, "Copy Path", &full_path(editor, &item.path));
    if theme::menu_item(ui, icon::FOLDER_OPEN, "Show in File Manager") {
        pass.action = Some(Action::Reveal(path()));
    }
    ui.separator();
    if theme::menu_item_enabled(ui, !edited, icon::TRASH, "Delete") {
        pass.action = Some(Action::Delete(vec![path()]));
    }
}

/// Line below the assets: how many there are and what is picked.
fn status(ui: &mut egui::Ui, editor: &Editor) {
    let browser = &editor.browser;
    let small = |text: String| egui::RichText::new(text).size(11.5).color(theme::TEXT_WEAK);
    ui.horizontal_centered(|ui| {
        ui.label(small(format!(
            "{} of {}",
            browser.results.len(),
            browser.items.len()
        )));
        let text = match browser.picked.len() {
            0 => "Double click opens or places, models and prefabs can be dragged into the map"
                .to_owned(),
            1 => {
                let Some(item) = browser.picked.first().and_then(|path| browser.item(path)) else {
                    return;
                };
                let mut facts = vec![item.path.clone(), browse::size_text(item.size)];
                if let Some(modified) = item.modified {
                    facts.push(browse::age_text(modified));
                }
                facts.push(format!("used {} times", item.uses));
                facts.join("  ·  ")
            }
            count => format!("{count} picked"),
        };
        ui.add(egui::Label::new(small(text)).truncate());
    });
}

fn created(editor: &mut Editor, result: crate::project::Result<usize>) {
    match result {
        Ok(index) => editor.selected_material = Some(index),
        Err(error) => editor.status = format!("could not create material: {error}"),
    }
}

fn run(editor: &mut Editor, action: Action) {
    let item = |editor: &Editor, path: &str| editor.browser.item(path).cloned();
    match action {
        Action::Import(pick) => editor.import_requested = Some(pick),
        Action::Refresh => editor.project.request_scan(),
        Action::NewMaterial => {
            let result = editor.project.add_material(MaterialDef::default());
            created(editor, result);
        }
        Action::NewShaderMaterial => {
            let result = editor.project.add_shader_material();
            created(editor, result);
        }
        Action::NewPrefab => match editor.project.add_prefab(Vec::new()) {
            Ok(index) => editor.open_prefab(index),
            Err(error) => editor.status = format!("could not create prefab: {error}"),
        },
        Action::NewInterface => {
            let name = editor.project.free_interface_name("interface");
            match editor.project.add_interface(&name) {
                Ok(index) => editor.open_interface(index),
                Err(error) => editor.status = format!("could not create interface: {error}"),
            }
        }
        Action::NewSheet(image) => {
            let base = image.as_deref().and_then(|image| {
                let file = image.rsplit('/').next()?;
                Some(file.split('.').next()?.to_owned())
            });
            let name = editor
                .project
                .free_sheet_name(base.as_deref().unwrap_or("sheet"));
            let mut def = mge_format::SpriteSheetDef::default();
            if let Some(image) = image {
                let file = editor.project.root.join(&image);
                if let Ok((width, height)) = image::image_dimensions(file) {
                    def.image_size = bevy::math::UVec2::new(width, height);
                }
                def.image = AssetRef::new(image);
            }
            match editor.project.add_sheet(&name, def) {
                Ok(index) => editor.open_sheet(index),
                Err(error) => editor.status = format!("could not create sprite sheet: {error}"),
            }
        }
        Action::NewEffect(starter) => {
            let name = editor.project.free_effect_name(starter.unwrap_or("effect"));
            let def = starter
                .and_then(crate::vfx_edit::starter)
                .unwrap_or_default();
            match editor.project.add_effect(&name, def) {
                Ok(index) => editor.open_effect(index),
                Err(error) => editor.status = format!("could not create effect: {error}"),
            }
        }
        Action::NewBehavior => editor.new_behavior(),
        Action::NewCue => {
            let sounds: Vec<&Item> = (editor.browser.picked.iter())
                .filter_map(|path| editor.browser.item(path))
                .filter(|item| item.kind == Kind::Sound)
                .collect();
            let base = match sounds.as_slice() {
                [only] => (only.name.rsplit_once('.')).map_or(only.name.as_str(), |(stem, _)| stem),
                _ => "cue",
            };
            let name = editor.project.free_cue_name(base);
            let files = sounds
                .iter()
                .map(|item| AssetRef::new(item.path.as_str()))
                .collect();
            match editor.project.add_cue(&name, files) {
                Ok(_) => {
                    editor.selected_cue = Some(name);
                    editor.selected_material = None;
                }
                Err(error) => editor.status = format!("could not create sound cue: {error}"),
            }
        }
        Action::Open(path) => {
            let Some(item) = item(editor, &path) else {
                return;
            };
            match item.kind {
                Kind::Sound => listen(editor, &item),
                Kind::Cue => {
                    editor.selected_cue = Some(item.name.clone());
                    editor.selected_material = None;
                }
                Kind::Material => editor.selected_material = Some(item.index),
                Kind::Prefab => editor.open_prefab(item.index),
                Kind::Interface => editor.open_interface(item.index),
                Kind::Effect => editor.open_effect(item.index),
                Kind::SpriteSheet => editor.open_sheet(item.index),
                Kind::Model => run(editor, Action::Place(path)),
                Kind::Animation if crate::project::is_animator(&path) => {
                    editor.open_animator(&AssetRef::new(path));
                }
                Kind::Animation => editor.open_clip(&AssetRef::new(path)),
                Kind::Behavior => editor.open_behavior(&AssetRef::new(path)),
                _ => run(editor, Action::OpenFile(path)),
            }
        }
        Action::Animate(path) => editor.animate_model(&AssetRef::new(path)),
        Action::Place(path) => {
            let Some(item) = item(editor, &path) else {
                return;
            };
            match item.kind {
                Kind::Prefab if editor.active_prefab != Some(item.index) => {
                    editor.place_prefab(item.index);
                    editor.selected_material = None;
                }
                Kind::Model => {
                    let name = std::path::Path::new(&path)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("model")
                        .to_owned();
                    let model = ModelDef {
                        source: AssetRef::new(path),
                        scene: 0,
                    };
                    editor.add_entity(&name, None, vec![ComponentDef::Model(model)]);
                    editor.selected_material = None;
                }
                Kind::Sound | Kind::Cue => {
                    let source = mge_format::AudioSourceDef {
                        sound: Some(AssetRef::new(path)),
                        ..Default::default()
                    };
                    let name = item.name.clone();
                    editor.add_entity(&name, None, vec![ComponentDef::AudioSource(source)]);
                    editor.selected_material = None;
                }
                Kind::Effect => {
                    let emitter = mge_format::ParticleEmitterDef {
                        effect: Some(AssetRef::new(path)),
                        ..Default::default()
                    };
                    let name = item.name.clone();
                    editor.add_entity(&name, None, vec![ComponentDef::ParticleEmitter(emitter)]);
                    editor.selected_material = None;
                }
                Kind::SpriteSheet if editor.view_kind() == mge_format::MapKind::D2 => {
                    let Some(doc) = editor.project.sheets.get(item.index) else {
                        return;
                    };
                    let frame = doc.def.frames.first().map(|frame| frame.name.clone());
                    let animation = doc.def.animations.first().map(|anim| anim.name.clone());
                    let mut components = vec![ComponentDef::Sprite(mge_format::SpriteDef {
                        sheet: Some(AssetRef::new(path)),
                        frame: frame.unwrap_or_default(),
                        ..mge_format::SpriteDef::new("")
                    })];
                    if let Some(animation) = animation {
                        components.push(ComponentDef::SpriteAnimator(
                            mge_format::SpriteAnimatorDef {
                                animation,
                                ..Default::default()
                            },
                        ));
                    }
                    let name = item.name.clone();
                    editor.add_entity(&name, None, components);
                    editor.selected_material = None;
                }
                // an image becomes a decal where it was dropped
                Kind::Texture if editor.view_kind() == mge_format::MapKind::D3 => {
                    editor.decal_drop = Some(path);
                    editor.selected_material = None;
                }
                _ => {}
            }
        }
        Action::Apply(path) => {
            if let Some(item) = item(editor, &path) {
                apply(editor, item.index);
            }
        }
        Action::Duplicate(path) => {
            if let Some(item) = item(editor, &path) {
                editor.duplicate_material(item.index);
            }
        }
        Action::Rename(path) => {
            let Some(item) = item(editor, &path) else {
                return;
            };
            editor.start_rename(match item.kind {
                Kind::Material => RenameTarget::Material(item.index),
                Kind::Prefab => RenameTarget::Prefab(item.index),
                Kind::Interface => RenameTarget::Interface(item.index),
                Kind::Cue => RenameTarget::Cue(item.index),
                Kind::Effect => RenameTarget::Effect(item.index),
                Kind::SpriteSheet => RenameTarget::Sheet(item.index),
                _ => RenameTarget::File(path),
            });
        }
        Action::Delete(mut paths) => {
            paths.retain(|path| editor.doomed_at(path).is_some());
            editor.confirm = match paths.as_slice() {
                [] => None,
                [path] => editor.doomed_at(path),
                _ => Some(Doomed::Paths(paths)),
            };
        }
        Action::Reveal(path) => {
            let file = editor.project.root.join(&path);
            let folder = file.parent().unwrap_or(&editor.project.root).to_owned();
            open(editor, &folder);
        }
        Action::OpenFile(path) => {
            let file = editor.project.root.join(&path);
            open(editor, &file);
        }
        Action::Reimport(path) => {
            if let Err(error) = crate::import::reimport(editor, &path) {
                editor.status = error;
            }
        }
        Action::Filter(path, filter) => editor.project.set_filter(&path, filter),
    }
}

/// Hands a file to the text editor, or to the program the system opens it with.
pub(super) fn open(editor: &mut Editor, path: &std::path::Path) {
    if let Err(error) = crate::opener::open_file(path, &editor.settings.text_editor) {
        editor.status = error;
    }
}

fn apply(editor: &mut Editor, index: usize) {
    let Some(path) = editor.project.materials.get(index).map(|m| m.path.clone()) else {
        return;
    };
    let Some(mut entity) = editor.selection.and_then(|id| editor.entity(id)).cloned() else {
        return;
    };
    for component in &mut entity.components {
        if let ComponentDef::Mesh(mesh) = component {
            mesh.material = Some(path.clone());
        }
    }
    editor.set_entity(entity, false);
}
