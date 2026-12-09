//! The profiler measures the frames and writes them where the editor reads them.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use mge_runtime::prelude::*;
use mge_runtime::profile::{self, Profile};

const TICK: f32 = 1.0 / 64.0;

fn app(launch: Launch, measure: bool) -> App {
    let mut app = App::new();
    app.insert_resource(launch)
        .add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            TransformPlugin,
            bevy::world_serialization::WorldSerializationPlugin,
            bevy::gltf::GltfPlugin::default(),
            MgePlugin {
                profile: measure,
                ..default()
            },
        ))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>()
        .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            TICK,
        )));
    #[cfg(feature = "avian3d")]
    app.add_plugins(avian3d::prelude::PhysicsPlugins::default());
    app.finish();
    app.cleanup();
    app
}

fn run(app: &mut App, frames: usize) {
    for _ in 0..frames {
        app.update();
    }
}

#[test]
fn nothing_is_measured_unless_somebody_asks() {
    let mut app = app(Launch::default(), false);
    run(&mut app, 4);
    assert!(app.world().get_resource::<Profile>().is_none());
}

#[test]
fn the_editor_reads_the_frames_and_sections_of_its_own_runtime() {
    let mut app = app(Launch::default(), true);
    run(&mut app, 40);
    let snapshot = app.world().resource::<Profile>().snapshot().clone();
    assert!(
        snapshot.frames.len() >= 20,
        "{} frames",
        snapshot.frames.len()
    );
    // time moves by a fixed step in the test
    assert!(
        snapshot
            .frames
            .iter()
            .all(|ms| (ms - TICK * 1000.0).abs() < 0.01)
    );
    let names: Vec<&str> = snapshot
        .sections
        .iter()
        .map(|section| section.name.as_str())
        .collect();
    for name in ["perception", "behavior", "navigation", "animation"] {
        assert!(names.contains(&name), "{name} is missing from {names:?}");
    }
    #[cfg(feature = "avian3d")]
    assert!(names.contains(&"physics"), "{names:?}");
    assert!(
        snapshot
            .sections
            .iter()
            .all(|section| section.mean >= 0.0 && section.peak >= section.mean)
    );
    assert!(snapshot.entities > 0);
}

#[test]
fn a_section_without_systems_takes_no_time() {
    let mut app = app(Launch::default(), true);
    // a frame that takes long, while nothing at all runs in the sections
    app.add_systems(Update, || std::thread::sleep(Duration::from_millis(3)));
    run(&mut app, 40);
    let snapshot = app.world().resource::<Profile>().snapshot().clone();
    // the first frames start the threads and may be slow, so the mean says it
    // the physics has systems of its own to run, also without bodies
    for section in snapshot
        .sections
        .iter()
        .filter(|section| section.name != "physics")
    {
        assert!(
            section.mean < 0.5,
            "{} took {} ms",
            section.name,
            section.mean
        );
    }
}

#[test]
fn a_game_writes_its_times_to_the_file_it_was_given() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("profile");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("game.ron");
    let _ = std::fs::remove_file(&file);
    let launch = Launch {
        profile: Some(file.clone()),
        ..default()
    };
    let mut app = app(launch, false);
    run(&mut app, 40);
    let read = profile::read(&file).expect("the game wrote no profile");
    assert!(!read.frames.is_empty());
    assert!(
        read.sections
            .iter()
            .any(|section| section.name == "perception")
    );
    // nothing half written is left lying around
    assert!(!file.with_extension("new").exists());
}
