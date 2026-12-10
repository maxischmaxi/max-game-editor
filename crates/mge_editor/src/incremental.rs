//! The data an incremental game reads: a table of generators, texts in two
//! languages, cues and effects. Added to a project where it is missing.

use std::{f32::consts::TAU, fs, path::Path};

use mge_format::num::{Big, Growth};
use mge_format::*;

use crate::project::Project;
use crate::text_edit;
use crate::vfx_edit::starter;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The table the game reads its generators from.
pub const TABLE: &str = "generators";
/// The type of a row, as the game registers it.
pub const ROW_TYPE: &str = "GeneratorRow";
const TEXTS: &str = "game";
const CSV: &str = include_str!("../assets/incremental/texts.csv");
const EFFECTS: [&str; 2] = ["click_burst", "coin_pop"];
const RATE: u32 = 22_050;

/// What `add` put into a project.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added(pub Vec<String>);

/// id, name, first cost, growth of the cost, production per second, unlocked at.
const GENERATORS: [(&str, &str, f64, f64, f64, f64); 6] = [
    ("cursor", "Cursor", 10.0, 1.15, 0.1, 0.0),
    ("worker", "Worker", 100.0, 1.15, 1.0, 50.0),
    ("farm", "Farm", 1_100.0, 1.15, 8.0, 500.0),
    ("mine", "Mine", 12_000.0, 1.15, 47.0, 6_000.0),
    ("factory", "Factory", 130_000.0, 1.15, 260.0, 60_000.0),
    ("bank", "Bank", 1_400_000.0, 1.15, 1_400.0, 700_000.0),
];

fn generators() -> TableDef {
    let column = |name: &str, kind, doc: &str| ColumnDef {
        name: name.to_owned(),
        kind,
        doc: doc.to_owned(),
    };
    TableDef {
        row_type: ROW_TYPE.to_owned(),
        columns: vec![
            column("name", ColumnKind::String, ""),
            column(
                "base_cost",
                ColumnKind::Growth,
                "What the next one costs, by how many are owned.",
            ),
            column("production", ColumnKind::Big, "Units per second of one."),
            column(
                "unlock_at",
                ColumnKind::Big,
                "Money that has to be owned before it shows up.",
            ),
        ],
        rows: GENERATORS
            .iter()
            .map(|&(id, name, cost, rate, production, unlock)| RowDef {
                id: id.to_owned(),
                cells: vec![
                    PropertyValue::String(name.to_owned()),
                    PropertyValue::Growth(Growth::Exponential {
                        base: Big::from(cost),
                        rate,
                    }),
                    PropertyValue::Big(Big::from(production)),
                    PropertyValue::Big(Big::from(unlock)),
                ],
            })
            .collect(),
    }
}

/// A mono wav file of 16 bit samples.
fn wav(samples: &[f32]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut file = Vec::with_capacity(44 + bytes as usize);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + bytes).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&RATE.to_le_bytes());
    file.extend_from_slice(&(RATE * 2).to_le_bytes());
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&bytes.to_le_bytes());
    for sample in samples {
        file.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32_000.0) as i16).to_le_bytes());
    }
    file
}

/// Two short rising notes.
fn purchase_sound() -> Vec<u8> {
    let length = (RATE as f32 * 0.18) as usize;
    let samples: Vec<f32> = (0..length)
        .map(|at| {
            let time = at as f32 / RATE as f32;
            let pitch = if time < 0.07 { 880.0 } else { 1320.0 };
            let fade = (1.0 - at as f32 / length as f32).powi(2);
            (time * pitch * TAU).sin() * fade * 0.5
        })
        .collect();
    wav(&samples)
}

/// A quiet chord progression that loops without a click.
fn music_sound() -> Vec<u8> {
    const CHORDS: [[f32; 3]; 4] = [
        [220.0, 277.18, 329.63],
        [174.61, 220.0, 261.63],
        [130.81, 164.81, 196.0],
        [196.0, 246.94, 293.66],
    ];
    const BAR: f32 = 2.0;
    let bar = (RATE as f32 * BAR) as usize;
    let mut samples = Vec::with_capacity(bar * CHORDS.len());
    for chord in CHORDS {
        for at in 0..bar {
            let time = at as f32 / RATE as f32;
            // every bar swells and fades, so the bars and the loop join silently
            let swell = (time / BAR * TAU / 2.0).sin().powi(2);
            let tone: f32 = chord.iter().map(|pitch| (time * pitch * TAU).sin()).sum();
            samples.push(tone / 3.0 * swell * 0.35);
        }
    }
    wav(&samples)
}

/// Writes a sound into the project unless a file of that name is there.
fn sound(root: &Path, path: &str, make: fn() -> Vec<u8>) -> Result<AssetRef> {
    let file = root.join(path);
    if !file.exists() {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&file, make())?;
    }
    Ok(AssetRef::new(path))
}

/// Adds what an incremental game needs and the project lacks. Nothing that is
/// there already is changed, texts only gain keys and translations.
pub fn add(project: &mut Project) -> Result<Added> {
    let mut added = Vec::new();
    if project.table(TABLE).is_none() {
        project.add_table_with(TABLE, generators())?;
        added.push(format!("table {TABLE}"));
    }
    for code in ["en", "de"] {
        if text_edit::add_language(project, code) {
            added.push(format!("language {code}"));
        }
    }
    let rows = text_edit::read_csv(CSV)?;
    match project.text(TEXTS) {
        None => {
            let mut def = TextDef::default();
            text_edit::import_csv(&mut def, &rows)?;
            project.add_text(TEXTS, def)?;
            added.push(format!("texts {TEXTS}"));
        }
        Some(at) => {
            let doc = &mut project.texts[at];
            let before = doc.def.clone();
            text_edit::import_csv(&mut doc.def, &rows)?;
            if doc.def != before {
                doc.touch();
                added.push(format!("texts {TEXTS} (updated)"));
            }
        }
    }
    for name in EFFECTS {
        if project.effect(name).is_none() {
            let def = starter(name).ok_or("a starter effect is missing")?;
            project.add_effect(name, def)?;
            added.push(format!("effect {name}"));
        }
    }
    let root = project.root.clone();
    if project.cue("music").is_none() {
        let file = sound(&root, "assets/audio/music.wav", music_sound)?;
        let at = project.add_cue("music", vec![file])?;
        let cue = &mut project.cues[at];
        cue.def.bus = AudioBus::Music;
        cue.def.volume = 0.6;
        cue.def.pitch_jitter = 0.0;
        cue.def.max_instances = 1;
        cue.dirty = true;
        added.push("cue music".to_owned());
    }
    if project.cue("purchase").is_none() {
        let file = sound(&root, "assets/audio/purchase.wav", purchase_sound)?;
        let at = project.add_cue("purchase", vec![file])?;
        let cue = &mut project.cues[at];
        cue.def.bus = AudioBus::Ui;
        cue.def.cooldown = 0.03;
        cue.dirty = true;
        added.push("cue purchase".to_owned());
    }
    project.save()?;
    Ok(Added(added))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::{self, Template};

    #[test]
    fn the_data_is_added_once() {
        let root = std::env::temp_dir().join(format!("mge_incremental_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        templates::create(Template::Blank3d, &root).unwrap();
        let mut project = Project::open(&root).unwrap();
        let added = add(&mut project).unwrap();
        assert!(
            added.0.contains(&"table generators".to_owned()),
            "{added:?}"
        );
        assert!(added.0.contains(&"language de".to_owned()), "{added:?}");
        assert!(added.0.contains(&"cue music".to_owned()), "{added:?}");

        // it survives a reload, and a second run finds nothing to do
        let mut project = Project::open(&root).unwrap();
        let table = &project.tables[project.table(TABLE).unwrap()].def;
        assert_eq!(table.row_type, ROW_TYPE);
        assert_eq!(table.rows.len(), GENERATORS.len());
        assert!(
            table
                .rows
                .iter()
                .all(|row| row.cells.len() == table.columns.len())
        );
        assert_eq!(project.world.languages, ["en", "de"]);
        let texts = &project.texts[project.text(TEXTS).unwrap()].def;
        let coins = texts
            .entries
            .iter()
            .find(|entry| entry.key == "hud.coins")
            .unwrap();
        assert!(coins.texts["de"].contains("Münzen"));
        let music = &project.cues[project.cue("music").unwrap()].def;
        assert_eq!(music.bus, AudioBus::Music);
        assert!(root.join(music.files[0].as_str()).is_file());
        for name in EFFECTS {
            assert!(project.effect(name).is_some(), "{name}");
        }
        assert_eq!(add(&mut project).unwrap(), Added::default());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sounds_are_wav_files() {
        let purchase = purchase_sound();
        assert_eq!(&purchase[..4], b"RIFF");
        assert_eq!(purchase.len(), 44 + (RATE as f32 * 0.18) as usize * 2);
        let music = music_sound();
        // the loop starts and ends in silence
        assert_eq!(&music[44..46], &[0, 0]);
    }
}
