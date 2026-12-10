//! Plays a cue on a bus of its own, a placed sound in a room with reverb and
//! two pieces of music that fade into each other, without a window: `cargo run -p mge_runtime --example audio --features audio`.

use std::f32::consts::TAU;
use std::path::Path;
use std::time::Duration;

use bevy::app::ScheduleRunnerPlugin;
use bevy::log::LogPlugin;
use bevy::prelude::*;
use mge_runtime::format::{AssetRef, AudioBusDef, AudioDef, CueDef, Document, NamedRef, WorldDef};
use mge_runtime::prelude::*;

/// A short tone as a 16 bit mono wav file.
fn write_tone(path: &Path, hertz: f32, seconds: f32) {
    let rate = 44_100u32;
    let count = (rate as f32 * seconds) as u32;
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend((36 + count * 2).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 2).to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((count * 2).to_le_bytes());
    for index in 0..count {
        let time = index as f32 / rate as f32;
        // fades out so the end does not click
        let level = 0.4 * (1.0 - index as f32 / count as f32);
        let sample = (time * hertz * TAU).sin() * level;
        bytes.extend(((sample * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

/// What the example does, and when.
#[derive(Resource, Default)]
struct Script {
    step: usize,
    blips: Vec<Entity>,
}

fn main() {
    let folder = std::env::temp_dir().join("mge_audio_example");
    std::fs::create_dir_all(folder.join("audio")).unwrap();
    write_tone(&folder.join("audio/blip_1.wav"), 660.0, 0.15);
    write_tone(&folder.join("audio/blip_2.wav"), 880.0, 0.15);
    write_tone(&folder.join("audio/low.wav"), 220.0, 1.0);
    write_tone(&folder.join("audio/high.wav"), 330.0, 1.0);
    let cue = CueDef {
        files: vec![
            AssetRef::new("audio/blip_1.wav"),
            AssetRef::new("audio/blip_2.wav"),
        ],
        bus: AudioBus::Named("blips".into()),
        ..default()
    };
    std::fs::write(folder.join("audio/blip.cue.ron"), cue.to_ron().unwrap()).unwrap();
    let world = WorldDef {
        name: "audio".into(),
        documents: vec![NamedRef {
            name: "blip".into(),
            path: AssetRef::new("audio/blip.cue.ron"),
        }],
        // a bus of the game, it plays into the effects
        audio: AudioDef {
            buses: vec![AudioBusDef {
                name: "blips".into(),
                volume: 0.8,
                ..default()
            }],
        },
        ..default()
    };
    std::fs::write(folder.join("audio.world.ron"), world.to_ron().unwrap()).unwrap();

    App::new()
        .add_plugins((
            MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(Duration::from_millis(16))),
            LogPlugin::default(),
            TransformPlugin,
            AssetPlugin {
                file_path: folder.to_string_lossy().into_owned(),
                ..default()
            },
            MgePlugin::default(),
        ))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<Image>()
        .init_resource::<Script>()
        .add_systems(
            Startup,
            |server: Res<AssetServer>, mut commands: Commands| {
                commands.insert_resource(ActiveWorld(server.load("audio.world.ron")));
                // who listens stands in a hall, what has a place in it echoes
                commands.spawn((AudioListener, Transform::default()));
                commands.spawn((
                    ReverbZone::new(ReverbZoneDef::default()),
                    Transform::default(),
                ));
            },
        )
        .add_systems(Update, perform)
        .run();
}

fn perform(
    time: Res<Time>,
    mut script: ResMut<Script>,
    mut audio: Audio,
    alive: Query<Entity>,
    mut exit: MessageWriter<AppExit>,
) {
    // seconds at which the next step is due
    const DUE: [f32; 8] = [0.0, 0.3, 0.6, 0.9, 1.2, 2.4, 4.4, 5.4];
    if time.elapsed_secs() < DUE[script.step] {
        return;
    }
    match script.step {
        0..=2 => {
            info!("blip");
            let blip = audio.play_with("blip", PlayOptions::default());
            script.blips.extend(blip);
        }
        3 => {
            info!("a blip to the right");
            audio.play_at("blip", Vec3::new(4.0, 0.0, 0.0));
        }
        4 => {
            info!("low music");
            audio.music(Some("audio/low.wav"), 0.5);
        }
        5 => {
            info!("high music fades in");
            audio.music(Some("audio/high.wav"), 1.0);
        }
        6 => {
            info!("the music fades out");
            audio.music(None, 0.5);
        }
        _ => {
            let left = script.blips.iter().filter(|blip| alive.contains(**blip));
            let left = left.count();
            if script.blips.len() == 3 && left == 0 {
                info!("three blips were played to their end");
                exit.write(AppExit::Success);
            } else {
                error!("{left} of {} blips never ended", script.blips.len());
                exit.write(AppExit::error());
            }
            return;
        }
    }
    script.step += 1;
}
