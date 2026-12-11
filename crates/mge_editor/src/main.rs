//! World editor. Usage: `mge_editor [project folder or world file] [map]`,
//! without a project the start window with the recent projects opens.
//!
//! The start window loads a project by starting the editor again with
//! `--handoff`, which opens its window once everything is loaded.

mod agents;
mod anim;
mod anim_graph;
mod behavior_graph;
mod bench;
mod beside;
mod browse;
mod build;
mod bvh;
mod camera;
mod cli;
mod collider;
mod decal_edit;
mod doc_schema;
mod docs_site;
mod export;
mod fbx;
mod game_config;
mod game_crate;
mod glb_textures;
mod glb_write;
mod gltf_anim;
mod handoff;
mod headless;
mod history;
mod hit;
mod import;
mod import_plan;
mod impostor;
mod impostor_check;
mod incremental;
mod jobs;
mod keys;
mod launcher;
mod lod;
mod mac;
mod mcp;
mod multi;
mod nav;
mod nav_bake;
mod opener;
mod ops;
mod pace;
mod path_edit;
mod preload;
mod preview;
mod project;
mod quiet;
mod recent;
mod recovery;
mod save;
mod scan;
mod serve;
mod settings;
mod sheet_edit;
mod sound;
mod state;
mod steam;
mod table_edit;
mod templates;
mod terraform;
mod text_edit;
mod theme;
mod thumbnails;
mod ui;
mod ui_edit;
mod ui_stage;
mod undo_tree;
mod vfx_edit;
mod vfx_stage;
mod volume_fit;
mod water_presets;
mod workspace;
mod zip;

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

/// Update rates of the editor with its window open.
pub fn winit_settings() -> WinitSettings {
    WinitSettings {
        focused_mode: UpdateMode::Continuous,
        // a window in the background only needs to keep its jobs going
        unfocused_mode: UpdateMode::reactive_low_power(std::time::Duration::from_millis(100)),
    }
}

/// Renders the picture each template shows in the start window.
fn shoot_templates(folder: &std::path::Path) -> std::io::Result<()> {
    let scratch = std::env::temp_dir().join(format!("mge_templates_{}", std::process::id()));
    std::fs::create_dir_all(folder)?;
    std::fs::create_dir_all(&scratch)?;
    for template in templates::Template::ALL {
        let root = scratch.join(template.slug());
        templates::create(template, &root).map_err(std::io::Error::other)?;
        let file = folder.join(format!("{}.png", template.slug()));
        // a picture that is left over would hide a run that wrote none
        let _ = std::fs::remove_file(&file);
        let status = std::process::Command::new(std::env::current_exe()?)
            .arg(&root)
            .arg("--shoot")
            .arg(&file)
            .status()?;
        if !status.success() || !file.is_file() {
            return Err(std::io::Error::other(format!(
                "{} ended with {status} and wrote no picture",
                template.slug()
            )));
        }
        println!("{}", file.display());
    }
    std::fs::remove_dir_all(&scratch)
}

fn main() {
    // bakes share these threads, two cores stay free for the window
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs::threads())
        .build_global();
    let args: Vec<String> = std::env::args().collect();
    // a command runs without a window and ends
    if let Some(code) = cli::try_run(&args) {
        std::process::exit(code);
    }
    let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) else {
        launcher::run(launcher::Start::Home);
        return;
    };
    if path.as_os_str() == "--check-impostors" {
        let Some(out) = std::env::args_os().nth(2).map(PathBuf::from) else {
            eprintln!("usage: mge_editor --check-impostors <folder>");
            std::process::exit(2);
        };
        std::process::exit(if impostor_check::run(&out) { 0 } else { 1 });
    }
    // adds the data an incremental game reads to a project, whatever it lacks
    if path.as_os_str() == "--incremental-data" {
        let added = std::env::args_os()
            .nth(2)
            .ok_or_else(|| "name the project folder".to_owned())
            .and_then(|root| {
                project::Project::open(std::path::Path::new(&root)).map_err(|e| e.to_string())
            })
            .and_then(|mut project| incremental::add(&mut project).map_err(|e| e.to_string()));
        // an optional third argument names the crate of the game
        if let (Some(root), Some(folder)) = (std::env::args_os().nth(2), std::env::args_os().nth(3))
        {
            let (root, folder) = (PathBuf::from(root), PathBuf::from(folder));
            if game_config::of(&root).is_none() {
                let config = game_config::GameConfig {
                    program: game_config::detect(&folder).unwrap_or_default(),
                    package: game_config::BuildConfig::of_crate(&folder).unwrap_or_default(),
                    folder,
                    ..Default::default()
                };
                match game_config::write_shared(&root, &config) {
                    Ok(()) => println!("the project knows its game now"),
                    Err(error) => eprintln!("could not store the game: {error}"),
                }
            }
        }
        match added {
            Ok(added) if added.0.is_empty() => println!("nothing was missing"),
            Ok(added) => println!("added: {}", added.0.join(", ")),
            Err(error) => {
                eprintln!("could not add the data: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if path.as_os_str() == "--shoot-templates" {
        let folder = std::env::args_os().nth(2).map_or_else(
            || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/templates")),
            PathBuf::from,
        );
        if let Err(error) = shoot_templates(&folder) {
            eprintln!("could not shoot the templates: {error}");
            std::process::exit(1);
        }
        return;
    }
    let flag = |name: &str| {
        args.iter()
            .skip(2)
            .position(|arg| arg == name)
            .map(|at| at + 2)
    };
    let bench = mge_runtime::bench::BenchConfig::from_args(&args, "editor");
    let export = args.get(2).is_some_and(|arg| arg == "--export");
    // writes a picture of the viewport and ends
    let shoot = flag("--shoot").map(|at| args.get(at + 1).map(PathBuf::from));
    let handoff = flag(handoff::FLAG).is_some();
    // optional name of the map to start with
    let map = args.get(2).filter(|name| !name.starts_with("--")).cloned();
    if !export && !handoff && bench.is_none() && shoot.is_none() {
        launcher::run(launcher::Start::Load { path, map });
        return;
    }
    if handoff {
        handoff::emit(&handoff::Report::Stage {
            progress: 0.02,
            label: "Reading project".into(),
        });
    }
    // the launcher shows the bar while the maps and their tiles are read
    let mut reading = |share: f32, label: &str| {
        if handoff {
            handoff::emit(&handoff::Report::Stage {
                progress: 0.02 + 0.08 * share,
                label: label.to_owned(),
            });
        }
    };
    let serves = !export && bench.is_none() && shoot.is_none();
    if serves {
        // a session without a window saves and makes room
        mcp::retire_sessions(&path);
    }
    let project = match Project::open_with(&path, &mut reading) {
        Ok(project) => project,
        Err(error) => {
            eprintln!("could not open {}: {error}", path.display());
            if handoff {
                handoff::emit(&handoff::Report::Error(error.to_string()));
            }
            std::process::exit(1);
        }
    };
    // bakes the project without opening a window
    if export {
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
    let shoot = match shoot {
        Some(Some(file)) => Some(file),
        Some(None) => {
            eprintln!("--shoot needs a file");
            std::process::exit(2);
        }
        None => None,
    };
    if bench.is_none() && shoot.is_none() {
        recent::remember(&project);
    }
    let root = project.root.to_string_lossy().into_owned();
    let title = format!("mge editor - {}", project.world.name);

    let mut editor = Editor::new(project);
    // back to where the project was left
    editor.workspace = workspace::last(&editor.project.root);
    editor.settings = settings::Settings::load();
    if let Some(name) = &map {
        match editor.project.maps.iter().position(|map| &map.name == name) {
            Some(index) => editor.active_map = index,
            None => eprintln!("no map named {name:?}, opening the first one"),
        }
    }
    if shoot.is_some() {
        // an empty map has nothing but the grid to show
        let entities = editor.project.maps.get(editor.active_map);
        editor.settings.show_grid = entities.is_some_and(|map| map.def.entities.len() < 2);
        // fog would wash the picture out
        editor.sky_effects = false;
    }
    // the window opens once the project is loaded, unless asked otherwise
    let windowed = std::env::var_os("MGE_PRELOAD").is_some_and(|mode| mode == "window");
    let finish = shoot.map(preload::Finish::Shoot);
    let preloads = finish.is_some() || (handoff && !windowed);
    if let Some(config) = &bench {
        bench::prepare(&mut editor, config);
    }

    let window = Window {
        title,
        name: Some("mge-editor".into()),
        ..default()
    };
    let window = match &bench {
        Some(config) => config.window(window),
        None => window,
    };
    if handoff {
        handoff::emit(&handoff::Report::Stage {
            progress: 0.1,
            label: "Starting renderer".into(),
        });
    }

    if let Some(config) = mcp::discovery::config() {
        mge_save::crash::install_panic_log_in(config);
    }
    let mut app = App::new();
    // a failed command or system is logged, the work in the editor stays
    #[cfg(not(debug_assertions))]
    app.set_error_handler(bevy::ecs::error::error);
    // has to happen before the asset plugin is added
    app.register_asset_source(
        PROJECT_SOURCE,
        AssetSourceBuilder::platform_default(&root, None),
    );
    app.add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: (!preloads).then(|| window.clone()),
                // closing asks first when there are unsaved changes
                close_when_requested: false,
                // the editor ends itself, also while it has no window yet
                exit_condition: bevy::window::ExitCondition::DontExit,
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
            // clicks in the viewport select, they do not play
            interaction: false,
            // a big map opens over a few frames, nothing here plays on a half of it
            spawn_budget: Some(std::time::Duration::from_millis(8)),
            graphics: editor.settings.graphics.clone(),
            // for the profiler window
            profile: true,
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
    .insert_resource(if preloads {
        preload::winit_settings()
    } else {
        winit_settings()
    })
    // the egui camera is spawned by the editor itself
    .insert_resource(EguiGlobalSettings {
        auto_create_primary_context: false,
        ..default()
    })
    .insert_resource(editor);
    // before the plugins of the editor, their startup systems look for it
    match finish {
        Some(finish) => preload::plugin(&mut app, finish),
        None if preloads => {
            preload::plugin(&mut app, preload::Finish::OpenWindow(Box::new(window)))
        }
        None if handoff => preload::announce(&mut app),
        None => {}
    }
    app.add_plugins((
        camera::plugin,
        preview::plugin,
        import::plugin,
        terraform::plugin,
        collider::plugin,
        lod::plugin,
        anim::plugin,
        impostor::plugin,
        export::plugin,
        game_config::plugin,
        settings::plugin,
        thumbnails::plugin,
        ui_stage::plugin,
        sound::plugin,
        ui::plugin,
    ));
    app.add_plugins(vfx_stage::plugin);
    app.add_plugins(nav::plugin);
    app.add_plugins(path_edit::plugin);
    app.add_plugins(decal_edit::plugin);
    app.add_plugins(volume_fit::plugin);
    app.add_plugins(beside::plugin);
    app.add_plugins(agents::ui::plugin);
    app.add_plugins(recovery::plugin);
    match bench {
        Some(config) => bench::plugin(&mut app, config),
        None => pace::plugin(&mut app),
    }
    if serves {
        mcp::plugin(&mut app);
    }
    app.run();
    // ended on purpose, what was not saved was meant to go
    if let Some(mut recovery) = app.world_mut().get_resource_mut::<recovery::Recovery>() {
        recovery.clear();
    }
    mcp::discovery::remove_own();
    recent::follow();
}
