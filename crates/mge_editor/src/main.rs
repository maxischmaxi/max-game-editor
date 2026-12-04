//! World editor. Usage: `mge_editor [project folder or world file]`, without
//! a project the start window with the recent projects opens.

mod anim;
mod anim_graph;
mod bench;
mod browse;
mod bvh;
mod camera;
mod collider;
mod export;
mod fbx;
mod glb_write;
mod gltf_anim;
mod history;
mod import;
mod import_plan;
mod impostor;
mod launcher;
mod lod;
mod preview;
mod project;
mod quiet;
mod recent;
mod settings;
mod state;
mod terraform;
mod theme;
mod thumbnails;
mod ui;
mod undo_tree;
mod workspace;

use std::path::PathBuf;

use bevy::{
    asset::io::AssetSourceBuilder,
    dev_tools::infinite_grid::InfiniteGridPlugin,
    gizmos::transform_gizmo::TransformGizmoPlugin,
    prelude::*,
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::{EguiGlobalSettings, EguiPlugin};
use mge_runtime::MgePlugin;

use crate::{project::Project, state::Editor};

/// Asset source the project folder is mounted as.
pub const PROJECT_SOURCE: &str = "project";

fn main() {
    let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) else {
        launcher::run();
        return;
    };
    let project = match Project::open(&path) {
        Ok(project) => project,
        Err(error) => {
            eprintln!("could not open {}: {error}", path.display());
            std::process::exit(1);
        }
    };
    // bakes the project without opening a window
    if std::env::args().nth(2).as_deref() == Some("--export") {
        let Some(target) = std::env::args_os().nth(3).map(PathBuf::from) else {
            eprintln!("--export needs a folder");
            std::process::exit(2);
        };
        match export::export(&project, &target) {
            Ok(report) => println!("{}", report.summary()),
            Err(error) => {
                eprintln!("export failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let bench = mge_runtime::bench::BenchConfig::from_args(&args, "editor");
    if bench.is_none() {
        recent::remember(&project.root);
    }
    let root = project.root.to_string_lossy().into_owned();
    let title = format!("mge editor - {}", project.world.name);

    let mut editor = Editor::new(project);
    // back to where the project was left
    editor.workspace = workspace::last(&editor.project.root);
    editor.settings = settings::Settings::load();
    // optional name of the map to start with
    if let Some(name) = args.get(2).filter(|name| !name.starts_with("--")) {
        match editor.project.maps.iter().position(|map| &map.name == name) {
            Some(index) => editor.active_map = index,
            None => eprintln!("no map named {name:?}, opening the first one"),
        }
    }
    if let Some(config) = &bench {
        bench::prepare(&mut editor, config);
    }

    let mut app = App::new();
    // has to happen before the asset plugin is added
    app.register_asset_source(
        PROJECT_SOURCE,
        AssetSourceBuilder::platform_default(&root, None),
    );
    app.add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some({
                    let window = Window { title, ..default() };
                    match &bench {
                        Some(config) => config.window(window),
                        None => window,
                    }
                }),
                // closing asks first when there are unsaved changes
                close_when_requested: false,
                ..default()
            })
            .set(mge_runtime::render_plugin())
            .set(bevy::log::LogPlugin {
                fmt_layer: quiet::layer,
                ..default()
            }),
        TransformGizmoPlugin,
        InfiniteGridPlugin,
        EguiPlugin::default(),
        MgePlugin {
            graphics: editor.settings.graphics.clone(),
            // the window is the editor's, and only the viewport is drawn
            // with the settings, not the cameras that bake or draw overlays
            graphics_config: mge_runtime::GraphicsConfig {
                display: false,
                all_cameras: false,
                ..default()
            },
            // picking and the lod tab read the vertices of the generated meshes
            lod: mge_runtime::LodSettings {
                keep_mesh_data: true,
                ..default()
            },
            // the time slider of the viewport sets the hour
            sky: mge_runtime::SkyConfig {
                advance_time: false,
                // only the viewport, not the cameras that bake or draw overlays
                cameras: mge_runtime::SkyCameraSettings {
                    all_cameras: false,
                    ..default()
                },
                ..default()
            },
            ..default()
        },
    ))
    // a window in the background only needs to keep its jobs going
    .insert_resource(WinitSettings {
        focused_mode: UpdateMode::Continuous,
        unfocused_mode: UpdateMode::reactive_low_power(std::time::Duration::from_millis(100)),
    })
    // the egui camera is spawned by the editor itself
    .insert_resource(EguiGlobalSettings {
        auto_create_primary_context: false,
        ..default()
    })
    .insert_resource(editor)
    .add_plugins((
        camera::plugin,
        preview::plugin,
        import::plugin,
        terraform::plugin,
        collider::plugin,
        lod::plugin,
        anim::plugin,
        impostor::plugin,
        export::plugin,
        settings::plugin,
        thumbnails::plugin,
        ui::plugin,
    ));
    if let Some(config) = bench {
        bench::plugin(&mut app, config);
    }
    app.run();
    recent::follow();
}
