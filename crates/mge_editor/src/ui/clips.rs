//! The clips of the project, grouped by the folder they are in.

use bevy_egui::egui::{self, Sense};
use mge_format::AssetRef;

use super::{assets::part, tree};
use crate::{
    browse::Fuzzy,
    project,
    state::{Doomed, Editor, Rename, RenameTarget},
    theme::{self, icon},
};

/// Clips right in here get no folder row.
const HOME: &str = "assets/anims";

enum Line {
    Folder {
        path: String,
        open: bool,
        count: usize,
    },
    Clip {
        path: String,
        name: String,
        depth: usize,
        hits: Vec<usize>,
        /// The folder, when the tree does not show it.
        note: String,
    },
}

enum Action {
    New,
    Open(String),
    Rename(String),
    Duplicate(String),
    Bring(String),
    Reveal(String),
    Delete,
}

/// What one frame of the tab collects.
struct Pass {
    rename: Option<Rename>,
    renamed: Option<bool>,
    action: Option<Action>,
    /// The shown clips from top to bottom.
    order: Vec<String>,
    /// The clip the editor has open.
    open: Option<String>,
    searching: bool,
    total: usize,
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// A folder the way the list names it.
fn label(folder: &str) -> &str {
    let short = folder.strip_prefix(HOME).unwrap_or(folder);
    let short = short.strip_prefix('/').unwrap_or(short);
    if short.is_empty() { folder } else { short }
}

/// Name of a clip without its folder and endings.
fn name_of(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    project::split_file_name(file).0
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    let full = ui.available_rect_before_wrap();
    // registered first, so it only gets what nothing above it takes
    let back = ui.interact(full, ui.id().with("back"), Sense::click());
    let files: Vec<String> = editor
        .project
        .assets
        .iter()
        .filter(|file| project::is_clip(file))
        .cloned()
        .collect();
    let open = editor.clip_doc().map(|doc| doc.path.as_str().to_owned());
    let list = &mut editor.anim.clip_list;
    list.picked.retain(|path| files.contains(path));
    // a clip opened elsewhere is picked and shown here as well
    let reveal = list.seen != open;
    if reveal {
        list.seen = open.clone();
        if let Some(open) = &open {
            list.picked = vec![open.clone()];
            list.anchor = Some(open.clone());
            list.closed.remove(folder_of(open));
        }
    }

    let mut pass = Pass {
        rename: editor.rename.take(),
        renamed: None,
        action: None,
        order: Vec::new(),
        open,
        searching: false,
        total: files.len(),
    };
    toolbar(ui, editor, &mut pass, &files);
    ui.add_space(4.0);
    let rest = ui.available_rect_before_wrap();
    let (body, footer) = tree::areas(ui);

    let mut fuzzy = Fuzzy::new(&editor.anim.clip_list.query);
    pass.searching = !fuzzy.is_empty();
    let lines = lines(editor, &files, &mut fuzzy);
    pass.order = lines
        .iter()
        .filter_map(|line| match line {
            Line::Clip { path, .. } => Some(path.clone()),
            Line::Folder { .. } => None,
        })
        .collect();
    // the tab never holds the focus, so the shortcuts of the editor keep working
    if editor.keyboard_free && pass.rename.is_none() && ui.rect_contains_pointer(full) {
        editor.anim.list_keys = true;
        keys(ui, editor, &mut pass);
    }
    part(ui, body, |ui| rows(ui, editor, &mut pass, &lines, reveal));
    part(ui, footer, |ui| tree::status(ui, status(editor, &pass)));
    ui.allocate_rect(rest, Sense::hover());

    if back.clicked() {
        editor.anim.clip_list.picked.clear();
    }
    back.context_menu(|ui| {
        if theme::menu_item(ui, icon::PLUS, "New Clip") {
            pass.action = Some(Action::New);
        }
        ui.separator();
        fold_items(ui, editor, &files);
    });

    editor.rename = pass.rename;
    if let Some(keep) = pass.renamed {
        editor.finish_rename(keep);
    }
    if let Some(action) = pass.action {
        act(editor, action);
    }
}

fn act(editor: &mut Editor, action: Action) {
    match action {
        Action::New => editor.new_clip(),
        Action::Open(path) => editor.open_clip(&AssetRef::new(path)),
        Action::Rename(path) => {
            editor.anim.clip_list.picked = vec![path.clone()];
            editor.start_rename(RenameTarget::File(path));
        }
        Action::Duplicate(path) => editor.duplicate_clip(&AssetRef::new(path)),
        Action::Bring(path) => editor.retarget_clip(&AssetRef::new(path)),
        Action::Reveal(folder) => {
            let folder = editor.project.root.join(folder);
            super::assets::open(editor, &folder);
        }
        Action::Delete => {
            let mut paths = editor.anim.clip_list.picked.clone();
            paths.retain(|path| editor.doomed_at(path).is_some());
            editor.confirm = match &paths[..] {
                [] => None,
                [path] => editor.doomed_at(path),
                _ => Some(Doomed::Paths(paths)),
            };
        }
    }
}

fn toolbar(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, files: &[String]) {
    ui.horizontal(|ui| {
        let list = &mut editor.anim.clip_list;
        tree::search(
            ui,
            "clip search",
            "Search clips",
            3,
            &mut list.query,
            &mut list.focus_search,
        );
        if theme::icon_button(ui, icon::PLUS, "New clip").clicked() {
            pass.action = Some(Action::New);
        }
        if theme::icon_button(ui, icon::CARET_DOUBLE_DOWN, "Unfold everything").clicked() {
            list.closed.clear();
        }
        if theme::icon_button(ui, icon::CARET_DOUBLE_UP, "Fold everything").clicked() {
            fold_all(editor, files);
        }
    });
}

fn fold_all(editor: &mut Editor, files: &[String]) {
    editor.anim.clip_list.closed = files
        .iter()
        .map(|file| folder_of(file).to_owned())
        .collect();
}

fn fold_items(ui: &mut egui::Ui, editor: &mut Editor, files: &[String]) {
    if theme::menu_item(ui, icon::CARET_DOUBLE_DOWN, "Unfold Everything") {
        editor.anim.clip_list.closed.clear();
    }
    if theme::menu_item(ui, icon::CARET_DOUBLE_UP, "Fold Everything") {
        fold_all(editor, files);
    }
}

/// The rows from top to bottom: the folders with their clips, or what the search found.
fn lines(editor: &Editor, files: &[String], fuzzy: &mut Fuzzy) -> Vec<Line> {
    let dirty = |path: &str| {
        let mut docs = editor.project.clips.iter();
        docs.any(|doc| doc.dirty && doc.path.as_str() == path)
    };
    let clip = |path: &String, depth: usize, hits: Vec<usize>, note: &str| {
        let mut name = name_of(path).to_owned();
        if dirty(path) {
            name.push_str(" •");
        }
        Line::Clip {
            path: path.clone(),
            name,
            depth,
            hits,
            note: note.to_owned(),
        }
    };
    if !fuzzy.is_empty() {
        let mut found: Vec<(f32, &String)> = files
            .iter()
            .filter_map(|file| Some((fuzzy.score(name_of(file))?, file)))
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        return found
            .into_iter()
            .map(|(_, file)| clip(file, 0, fuzzy.hits(name_of(file)), label(folder_of(file))))
            .collect();
    }
    let mut folders: Vec<&str> = files.iter().map(|file| folder_of(file)).collect();
    folders.sort_unstable();
    folders.dedup();
    let closed = &editor.anim.clip_list.closed;
    let mut lines = Vec::new();
    for folder in folders.iter().filter(|folder| **folder != HOME) {
        let inside: Vec<&String> = files
            .iter()
            .filter(|file| folder_of(file) == *folder)
            .collect();
        let open = !closed.contains(*folder);
        lines.push(Line::Folder {
            path: (*folder).to_owned(),
            open,
            count: inside.len(),
        });
        if open {
            lines.extend(inside.into_iter().map(|file| clip(file, 1, Vec::new(), "")));
        }
    }
    let loose = files.iter().filter(|file| folder_of(file) == HOME);
    lines.extend(loose.map(|file| clip(file, 0, Vec::new(), "")));
    lines
}

fn keys(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass) {
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    let (shift, command) = ui.input(|input| (input.modifiers.shift, input.modifiers.command));
    let list = &mut editor.anim.clip_list;
    if command && pressed(egui::Key::F) {
        list.focus_search = true;
    }
    if pressed(egui::Key::Escape) {
        list.query.clear();
    }
    if pass.order.is_empty() {
        return;
    }
    let main = list.picked.last().cloned();
    if let Some(step) = tree::step(ui) {
        let at = main
            .as_ref()
            .and_then(|main| pass.order.iter().position(|path| path == main));
        let next = pass.order[tree::stepped(at, step, pass.order.len())].clone();
        pick(editor, &next, false, shift, &pass.order);
    }
    if command && pressed(egui::Key::A) {
        editor.anim.clip_list.picked = pass.order.clone();
    }
    if pressed(egui::Key::Delete) && !editor.anim.clip_list.picked.is_empty() {
        pass.action = Some(Action::Delete);
    }
    let Some(main) = main else { return };
    if pressed(egui::Key::Enter) {
        pass.action = Some(Action::Open(main));
    } else if pressed(egui::Key::F2) {
        pass.action = Some(Action::Rename(main));
    } else if command && pressed(egui::Key::D) {
        pass.action = Some(Action::Duplicate(main));
    }
}

/// A click on a clip: alone, added to the others, or as the end of a range.
fn pick(editor: &mut Editor, path: &str, toggle: bool, range: bool, order: &[String]) {
    let list = &mut editor.anim.clip_list;
    let place = |path: &str| order.iter().position(|other| other == path);
    let anchor = list.anchor.clone().or(list.picked.last().cloned());
    if range
        && let Some(anchor) = anchor
        && let (Some(from), Some(to)) = (place(&anchor), place(path))
    {
        let (low, high) = (from.min(to), from.max(to));
        list.picked = order[low..=high].to_vec();
        // the clicked one is the main one
        list.picked.retain(|other| other != path);
        list.picked.push(path.to_owned());
        list.anchor = Some(anchor);
        return;
    }
    if toggle {
        match list.picked.iter().position(|other| other == path) {
            Some(index) => {
                list.picked.remove(index);
            }
            None => list.picked.push(path.to_owned()),
        }
    } else {
        list.picked = vec![path.to_owned()];
    }
    list.anchor = Some(path.to_owned());
}

fn rows(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, lines: &[Line], reveal: bool) {
    if lines.is_empty() {
        let text = if pass.searching {
            "No clip matches the search."
        } else {
            "No clips yet. Models bring their animations along when they are imported."
        };
        ui.add_space(4.0);
        ui.weak(text);
        return;
    }
    let index_of = |wanted: &str| {
        lines
            .iter()
            .position(|line| matches!(line, Line::Clip { path, .. } if path == wanted))
    };
    // a row that is being renamed has to be in view to take the keyboard
    let renaming = pass
        .rename
        .as_ref()
        .and_then(|rename| match &rename.target {
            RenameTarget::File(path) => index_of(path),
            _ => None,
        });
    let shown = reveal
        .then(|| pass.open.as_deref().and_then(index_of))
        .flatten();
    egui::ScrollArea::vertical()
        .id_salt("clips")
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            tree::rows(
                ui,
                viewport,
                lines.len(),
                renaming.or(shown),
                |ui, index, rect| match &lines[index] {
                    Line::Folder { path, open, count } => {
                        folder(ui, editor, pass, path, *open, *count, rect)
                    }
                    line => clip(ui, editor, pass, line, rect),
                },
            );
        });
}

fn folder(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    pass: &mut Pass,
    path: &str,
    open: bool,
    count: usize,
    rect: egui::Rect,
) {
    let glyph = if open {
        icon::FOLDER_OPEN
    } else {
        icon::FOLDER
    };
    let note = count.to_string();
    let look = tree::Look {
        icon: glyph,
        name: label(path),
        note: &note,
        open: Some(open),
        ..Default::default()
    };
    let hit = tree::row(ui, rect, ("folder", path), &look, Sense::click());
    let closed = &mut editor.anim.clip_list.closed;
    if hit.fold || hit.row.double_clicked() {
        if open {
            closed.insert(path.to_owned());
        } else {
            closed.remove(path);
        }
    }
    hit.row.context_menu(|ui| {
        let (glyph, text) = if open {
            (icon::CARET_DOUBLE_UP, "Fold")
        } else {
            (icon::CARET_DOUBLE_DOWN, "Unfold")
        };
        if theme::menu_item(ui, glyph, text) {
            if open {
                closed.insert(path.to_owned());
            } else {
                closed.remove(path);
            }
        }
        theme::copy_item(ui, "Copy Project Path", path);
        if theme::menu_item(ui, icon::ARROW_SQUARE_OUT, "Show in File Manager") {
            pass.action = Some(Action::Reveal(path.to_owned()));
        }
    });
}

fn clip(ui: &mut egui::Ui, editor: &mut Editor, pass: &mut Pass, line: &Line, rect: egui::Rect) {
    let Line::Clip {
        path,
        name,
        depth,
        hits,
        note,
    } = line
    else {
        return;
    };
    let here = |target: &RenameTarget| matches!(target, RenameTarget::File(file) if file == path);
    if pass
        .rename
        .as_ref()
        .is_some_and(|rename| here(&rename.target))
    {
        // the text field must not change the height of its row
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        super::rename_field(
            &mut ui,
            &mut pass.rename,
            here,
            depth + 1,
            &mut pass.renamed,
        );
        return;
    }
    let picked = editor.anim.clip_list.picked.contains(path);
    let look = tree::Look {
        depth: *depth,
        icon: icon::FILM_STRIP,
        name,
        hits,
        note,
        selected: picked,
        lit: pass.open.as_ref() == Some(path),
        ..Default::default()
    };
    let row = tree::row(ui, rect, ("clip", path), &look, Sense::click()).row;
    let (shift, command) = ui.input(|input| (input.modifiers.shift, input.modifiers.command));
    if row.double_clicked() {
        pass.action = Some(Action::Rename(path.clone()));
    } else if row.clicked() {
        pick(editor, path, command, shift, &pass.order);
        if !command && !shift {
            pass.action = Some(Action::Open(path.clone()));
        }
    }
    // a right click on a clip outside the selection picks it first
    if row.secondary_clicked() && !picked {
        pick(editor, path, false, false, &pass.order);
    }
    row.context_menu(|ui| menu(ui, editor, pass, path));
}

fn menu(ui: &mut egui::Ui, editor: &Editor, pass: &mut Pass, path: &str) {
    let many = editor.anim.clip_list.picked.len();
    let own = || path.to_owned();
    if many <= 1 {
        if theme::menu_item(ui, icon::FILM_STRIP, "Open") {
            pass.action = Some(Action::Open(own()));
        }
        if theme::menu_item(ui, icon::TEXTBOX, "Rename") {
            pass.action = Some(Action::Rename(own()));
        }
        if theme::menu_item(ui, icon::COPY, "Duplicate") {
            pass.action = Some(Action::Duplicate(own()));
        }
        let staged = !editor.anim.bones.is_empty();
        if theme::menu_item_enabled(ui, staged, icon::PERSON, "Bring to the model on the stage") {
            pass.action = Some(Action::Bring(own()));
        }
        ui.separator();
        theme::copy_item(ui, "Copy Name", name_of(path));
        theme::copy_item(ui, "Copy Project Path", path);
        if theme::menu_item(ui, icon::ARROW_SQUARE_OUT, "Show in File Manager") {
            pass.action = Some(Action::Reveal(folder_of(path).to_owned()));
        }
        ui.separator();
    }
    let text = if many > 1 {
        format!("Delete {many} Clips")
    } else {
        "Delete".to_owned()
    };
    if theme::menu_item(ui, icon::TRASH, &text) {
        pass.action = Some(Action::Delete);
    }
}

fn status(editor: &Editor, pass: &Pass) -> String {
    let total = pass.total;
    let mut text = if pass.searching {
        format!("{} of {total}", pass.order.len())
    } else {
        format!("{total} clips")
    };
    let picked = editor.anim.clip_list.picked.len();
    if picked > 1 {
        text.push_str(&format!("  ·  {picked} selected"));
    }
    text
}
