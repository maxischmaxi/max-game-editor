//! Saves all the time, to be killed from outside: `killed run <folder>`.
//! `killed check <folder>` says whether the slot still loads.

use std::path::PathBuf;
use std::process::ExitCode;

use bevy::prelude::*;
use mge_save::file::{read_with_backups, slot_file};
use mge_save::{SaveAppExt, SavePlugin, SaveSection, Saves};
use serde::{Deserialize, Serialize};

const GAME: &str = "killed";

#[derive(Resource, Default, Serialize, Deserialize)]
struct Counter {
    frames: u64,
    // makes the file big enough to be caught half written
    filler: Vec<u64>,
}

impl SaveSection for Counter {
    const KEY: &'static str = "counter";
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    let folder = PathBuf::from(args.next().unwrap_or_else(|| "saves".to_owned()));
    if mode == "check" {
        return match read_with_backups(&slot_file(&folder, "main"), GAME, 1) {
            Ok(read) => {
                let frames = &read.document.sections["counter"]["frames"];
                println!("frames {frames}, from backup: {}", read.from_backup);
                ExitCode::SUCCESS
            }
            Err(error) => {
                println!("lost: {error}");
                ExitCode::FAILURE
            }
        };
    }
    App::new()
        .add_plugins((
            MinimalPlugins,
            SavePlugin {
                game: GAME.to_owned(),
                autosave: 0.002,
                folder: Some(folder),
                ..default()
            },
        ))
        .save_resource::<Counter>()
        .add_systems(Startup, |mut saves: Saves| saves.load("main"))
        .add_systems(Update, |mut counter: ResMut<Counter>| {
            counter.frames += 1;
            counter.filler.resize(20_000, 7);
        })
        .run();
    ExitCode::SUCCESS
}
