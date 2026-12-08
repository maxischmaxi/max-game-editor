//! The bones of the model on the stage as a tree.

use bevy_egui::egui::{self, Sense};

use super::{assets::part, tree};
use crate::{
    browse::Fuzzy,
    state::Editor,
    theme::{self, icon},
};

struct Line {
    /// Index among the bones.
    bone: usize,
    depth: usize,
    /// Whether it is unfolded, `None` without bones below it.
    open: Option<bool>,
    hits: Vec<usize>,
    /// The open clip moves it.
    moved: bool,
}

enum Action {
    Select(usize),
    Key(usize),
    SelectKeys(usize, bool),
    DeleteKeys(usize),
    Curves(usize),
    Chain(usize),
    Fold(Vec<usize>, bool),
}

pub fn ui(ui: &mut egui::Ui, editor: &mut Editor) {
    if editor.anim.model.is_none() {
        ui.weak("Open a clip, or right click a model in the assets and choose Animate.");
        return;
    }
    if editor.anim.load_failed {
        ui.colored_label(theme::DANGER, "The model could not be loaded.");
        return;
    }
    if editor.anim.bones.is_empty() {
        ui.weak("Loading the model…");
        return;
    }
    let full = ui.available_rect_before_wrap();
    // registered first, so it only gets what nothing above it takes
    let back = ui.interact(full, ui.id().with("back"), Sense::click());
    let reveal = editor.anim.bone_list.seen != editor.anim.selected;
    if reveal {
        editor.anim.bone_list.seen = editor.anim.selected;
        unfold_above(editor);
    }

    toolbar(ui, editor);
    ui.add_space(4.0);
    let rest = ui.available_rect_before_wrap();
    let (body, footer) = tree::areas(ui);

    let mut fuzzy = Fuzzy::new(&editor.anim.bone_list.query);
    let searching = !fuzzy.is_empty();
    let lines = lines(editor, &mut fuzzy);
    let mut action = None;
    // the tab never holds the focus, so the shortcuts of the editor keep working
    if editor.keyboard_free && ui.rect_contains_pointer(full) {
        editor.anim.list_keys = true;
        keys(ui, editor, &lines, searching, &mut action);
    }
    part(ui, body, |ui| {
        rows(ui, editor, &lines, reveal, searching, &mut action)
    });
    part(ui, footer, |ui| {
        tree::status(ui, status(editor, &lines, searching))
    });
    ui.allocate_rect(rest, Sense::hover());

    if back.clicked() {
        editor.anim.selected = None;
    }
    back.context_menu(|ui| fold_items(ui, editor));
    if let Some(action) = action {
        act(editor, action);
    }
}

fn act(editor: &mut Editor, action: Action) {
    let name = |editor: &Editor, bone: usize| editor.anim.bones[bone].name.clone();
    match action {
        Action::Select(bone) => editor.anim.selected = Some(bone),
        Action::Key(bone) => {
            let (name, time) = (name(editor, bone), editor.anim.time);
            editor.anim.selected = Some(bone);
            editor.key_bone_at(&name, time);
        }
        Action::SelectKeys(bone, add) => {
            let name = name(editor, bone);
            let track = editor
                .clip()
                .and_then(|clip| clip.tracks.iter().position(|track| track.bone == name));
            editor.anim.selected = Some(bone);
            if let Some(track) = track {
                editor.select_track_keys(track, add);
            }
        }
        Action::DeleteKeys(bone) => {
            let name = name(editor, bone);
            editor.delete_track(&name);
        }
        Action::Curves(bone) => {
            editor.anim.selected = Some(bone);
            editor.anim.graph = true;
        }
        Action::Chain(bone) => {
            editor.anim.selected = Some(bone);
            editor.add_ik_chain();
        }
        Action::Fold(bones, close) => {
            let closed = &mut editor.anim.bone_list.closed;
            for bone in bones {
                let name = &editor.anim.bones[bone].name;
                if close {
                    closed.insert(name.clone());
                } else {
                    closed.remove(name);
                }
            }
        }
    }
}

/// Opens everything above the selected bone, so its row is shown.
fn unfold_above(editor: &mut Editor) {
    let anim = &mut editor.anim;
    let mut above = anim.selected.and_then(|bone| anim.bones.get(bone)?.parent);
    while let Some(bone) = above {
        anim.bone_list.closed.remove(&anim.bones[bone].name);
        above = anim.bones[bone].parent;
    }
}

fn toolbar(ui: &mut egui::Ui, editor: &mut Editor) {
    ui.horizontal(|ui| {
        let list = &mut editor.anim.bone_list;
        tree::search(
            ui,
            "bone search",
            "Search bones",
            2,
            &mut list.query,
            &mut list.focus_search,
        );
        if theme::icon_button(ui, icon::CARET_DOUBLE_DOWN, "Unfold everything").clicked() {
            list.closed.clear();
        }
        if theme::icon_button(ui, icon::CARET_DOUBLE_UP, "Fold everything").clicked() {
            fold_all(editor);
        }
    });
}

fn fold_all(editor: &mut Editor) {
    let bones = &editor.anim.bones;
    editor.anim.bone_list.closed = bones
        .iter()
        .filter_map(|bone| Some(bones[bone.parent?].name.clone()))
        .collect();
}

fn fold_items(ui: &mut egui::Ui, editor: &mut Editor) {
    if theme::menu_item(ui, icon::CARET_DOUBLE_DOWN, "Unfold Everything") {
        editor.anim.bone_list.closed.clear();
    }
    if theme::menu_item(ui, icon::CARET_DOUBLE_UP, "Fold Everything") {
        fold_all(editor);
    }
}

/// The rows from top to bottom: the tree, or what the search found.
fn lines(editor: &Editor, fuzzy: &mut Fuzzy) -> Vec<Line> {
    let bones = &editor.anim.bones;
    let clip = editor.clip();
    let moved = |name: &str| clip.is_none_or(|clip| clip.track(name).is_some());
    if !fuzzy.is_empty() {
        let mut found: Vec<(f32, usize)> = bones
            .iter()
            .enumerate()
            .filter_map(|(index, bone)| Some((fuzzy.score(&bone.name)?, index)))
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        return found
            .into_iter()
            .map(|(_, bone)| Line {
                bone,
                depth: 0,
                open: None,
                hits: fuzzy.hits(&bones[bone].name),
                moved: moved(&bones[bone].name),
            })
            .collect();
    }
    let mut parent = vec![false; bones.len()];
    for bone in bones {
        if let Some(above) = bone.parent {
            parent[above] = true;
        }
    }
    let closed = &editor.anim.bone_list.closed;
    // a bone comes after the one it hangs on
    let mut hidden = vec![false; bones.len()];
    let mut lines = Vec::new();
    for (index, bone) in bones.iter().enumerate() {
        hidden[index] = bone.parent.is_some_and(|above| {
            hidden.get(above).copied().unwrap_or(false) || closed.contains(&bones[above].name)
        });
        if hidden[index] {
            continue;
        }
        lines.push(Line {
            bone: index,
            depth: bone.depth,
            open: parent[index].then(|| !closed.contains(&bone.name)),
            hits: Vec::new(),
            moved: moved(&bone.name),
        });
    }
    lines
}

fn keys(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lines: &[Line],
    searching: bool,
    action: &mut Option<Action>,
) {
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    let command = ui.input(|input| input.modifiers.command);
    if command && pressed(egui::Key::F) {
        editor.anim.bone_list.focus_search = true;
    }
    if lines.is_empty() {
        return;
    }
    let at = editor
        .anim
        .selected
        .and_then(|bone| lines.iter().position(|line| line.bone == bone));
    if let Some(step) = tree::step(ui) {
        let next = tree::stepped(at, step, lines.len());
        *action = Some(Action::Select(lines[next].bone));
    }
    let Some(line) = at.map(|at| &lines[at]).filter(|_| !searching) else {
        return;
    };
    if pressed(egui::Key::ArrowRight) && line.open == Some(false) {
        *action = Some(Action::Fold(vec![line.bone], false));
    }
    if pressed(egui::Key::ArrowLeft) {
        if line.open == Some(true) {
            *action = Some(Action::Fold(vec![line.bone], true));
        } else if let Some(above) = editor.anim.bones[line.bone].parent {
            *action = Some(Action::Select(above));
        }
    }
}

/// A bone and all that hang below it.
fn subtree(editor: &Editor, top: usize) -> Vec<usize> {
    let bones = &editor.anim.bones;
    let mut inside = vec![false; bones.len()];
    inside[top] = true;
    for (index, bone) in bones.iter().enumerate() {
        if bone
            .parent
            .is_some_and(|above| inside.get(above) == Some(&true))
        {
            inside[index] = true;
        }
    }
    (0..bones.len()).filter(|index| inside[*index]).collect()
}

fn rows(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    lines: &[Line],
    reveal: bool,
    searching: bool,
    action: &mut Option<Action>,
) {
    if lines.is_empty() {
        ui.add_space(4.0);
        ui.weak("No bone matches the search.");
        return;
    }
    let shown = reveal
        .then_some(editor.anim.selected)
        .flatten()
        .and_then(|bone| lines.iter().position(|line| line.bone == bone));
    egui::ScrollArea::vertical()
        .id_salt("bones")
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            tree::rows(ui, viewport, lines.len(), shown, |ui, index, rect| {
                entry(ui, editor, &lines[index], rect, searching, action);
            });
        });
}

fn entry(
    ui: &mut egui::Ui,
    editor: &Editor,
    line: &Line,
    rect: egui::Rect,
    searching: bool,
    action: &mut Option<Action>,
) {
    let bone = &editor.anim.bones[line.bone];
    let look = tree::Look {
        depth: line.depth,
        icon: if bone.joint { icon::BONE } else { icon::CUBE },
        name: &bone.name,
        hits: &line.hits,
        selected: editor.anim.selected == Some(line.bone),
        dim: !line.moved,
        open: line.open,
        ..Default::default()
    };
    let hit = tree::row(ui, rect, ("bone", line.bone), &look, Sense::click());
    let alt = ui.input(|input| input.modifiers.alt);
    if let Some(open) = line.open
        && (hit.fold || hit.row.double_clicked())
    {
        // with alt everything below folds along
        let bones = match alt {
            true => subtree(editor, line.bone),
            false => vec![line.bone],
        };
        *action = Some(Action::Fold(bones, open));
    } else if hit.row.clicked() || hit.row.secondary_clicked() {
        *action = Some(Action::Select(line.bone));
    }
    hit.row
        .context_menu(|ui| menu(ui, editor, line, searching, action));
}

fn menu(
    ui: &mut egui::Ui,
    editor: &Editor,
    line: &Line,
    searching: bool,
    action: &mut Option<Action>,
) {
    let bone = &editor.anim.bones[line.bone];
    let clip = editor.clip();
    let keyed = clip.is_some_and(|clip| clip.track(&bone.name).is_some());
    if theme::menu_item_enabled(ui, clip.is_some(), icon::KEY, "Key Here") {
        *action = Some(Action::Key(line.bone));
    }
    if theme::menu_item_enabled(ui, keyed, icon::SELECTION_ALL, "Select Its Keys") {
        let add = ui.input(|input| input.modifiers.shift);
        *action = Some(Action::SelectKeys(line.bone, add));
    }
    if theme::menu_item_enabled(ui, keyed, icon::CHART_LINE, "Show Curves") {
        *action = Some(Action::Curves(line.bone));
    }
    ui.separator();
    let chained = editor.rig().is_some_and(|rig| {
        let mut chains = rig.ik_chains.iter();
        chains.any(|chain| chain.tip == bone.name)
    });
    let can_chain = bone.depth > 0 && !chained;
    if theme::menu_item_enabled(ui, can_chain, icon::LINK, "Add IK Chain to This Bone") {
        *action = Some(Action::Chain(line.bone));
    }
    theme::copy_item(ui, "Copy Name", &bone.name);
    if line.open.is_some() && !searching {
        ui.separator();
        if theme::menu_item(ui, icon::CARET_DOUBLE_DOWN, "Unfold All Below") {
            *action = Some(Action::Fold(subtree(editor, line.bone), false));
        }
        if theme::menu_item(ui, icon::CARET_DOUBLE_UP, "Fold All Below") {
            *action = Some(Action::Fold(subtree(editor, line.bone), true));
        }
    }
    ui.separator();
    if theme::menu_item_enabled(ui, keyed, icon::TRASH, "Delete Its Keys") {
        *action = Some(Action::DeleteKeys(line.bone));
    }
}

fn status(editor: &Editor, lines: &[Line], searching: bool) -> String {
    let bones = &editor.anim.bones;
    if searching {
        return format!("{} of {}", lines.len(), bones.len());
    }
    let mut text = format!("{} bones", bones.len());
    if let Some(clip) = editor.clip() {
        let moved = bones
            .iter()
            .filter(|bone| clip.track(&bone.name).is_some())
            .count();
        text.push_str(&format!("  ·  {moved} move in this clip"));
    }
    text
}
