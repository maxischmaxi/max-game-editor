//! Work around project files: import dialog, dropped files and material autosave.

use std::{
    path::PathBuf,
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::Duration,
};

use bevy::{asset::AssetPath, prelude::*, window::FileDragAndDrop};
use mge_runtime::MgeMaterial;

use crate::{
    PROJECT_SOURCE,
    state::{Editor, Sync},
};

/// Pause after the last edit before a material is written.
const WRITE_DELAY: Duration = Duration::from_millis(120);

/// Result of the file dialog that is currently open.
#[derive(Resource, Default)]
struct ImportDialog(Option<Mutex<Receiver<Vec<PathBuf>>>>);

pub fn plugin(app: &mut App) {
    app.init_resource::<ImportDialog>().add_systems(
        Update,
        (import_dialog, dropped_files, write_materials, rebuild_on_reload),
    );
}

fn import(editor: &mut Editor, files: Vec<PathBuf>) {
    let mut imported = 0;
    for file in &files {
        match editor.project.import(file) {
            Ok(_) => imported += 1,
            Err(error) => {
                editor.status = format!("could not import {}: {error}", file.display());
                return;
            }
        }
    }
    if imported > 0 {
        editor.status = format!("imported {imported} file(s)");
    }
}

fn import_dialog(mut editor: ResMut<Editor>, mut dialog: ResMut<ImportDialog>) {
    if editor.import_requested {
        editor.import_requested = false;
        if dialog.0.is_none() {
            let (sender, receiver) = channel();
            // the dialog blocks, keep it off the main thread
            std::thread::spawn(move || {
                let files = rfd::FileDialog::new()
                    .set_title("import assets")
                    .pick_files();
                let _ = sender.send(files.unwrap_or_default());
            });
            dialog.0 = Some(Mutex::new(receiver));
        }
    }
    let Some(receiver) = &dialog.0 else {
        return;
    };
    let result = match receiver.lock() {
        Ok(receiver) => receiver.try_recv(),
        Err(_) => Err(TryRecvError::Disconnected),
    };
    match result {
        Err(TryRecvError::Empty) => {}
        Ok(files) => {
            dialog.0 = None;
            import(&mut editor, files);
        }
        Err(TryRecvError::Disconnected) => dialog.0 = None,
    }
}

fn dropped_files(mut editor: ResMut<Editor>, mut drops: MessageReader<FileDragAndDrop>) {
    let files: Vec<PathBuf> = drops
        .read()
        .filter_map(|drop| match drop {
            FileDragAndDrop::DroppedFile { path_buf, .. } => Some(path_buf.clone()),
            _ => None,
        })
        .collect();
    if !files.is_empty() {
        import(&mut editor, files);
    }
}

/// Writes edited materials and makes the asset server load them again.
fn write_materials(mut editor: ResMut<Editor>, server: Res<AssetServer>) {
    for index in 0..editor.project.materials.len() {
        let due = editor.project.materials[index]
            .edited
            .is_some_and(|edited| edited.elapsed() >= WRITE_DELAY);
        if !due {
            continue;
        }
        match editor.project.write_material(index) {
            Ok(path) => server.reload(
                AssetPath::from_path_buf(PathBuf::from(path.as_str())).with_source(PROJECT_SOURCE),
            ),
            Err(error) => editor.status = format!("could not write material: {error}"),
        }
    }
}

fn rebuild_on_reload(
    mut editor: ResMut<Editor>,
    mut events: MessageReader<AssetEvent<MgeMaterial>>,
) {
    let modified = events
        .read()
        .filter(|event| matches!(event, AssetEvent::Modified { .. }))
        .count();
    if modified > 0 && editor.rebuild_after_reload {
        editor.rebuild_after_reload = false;
        editor.sync = editor.sync.max(Sync::Rebuild);
    }
}
