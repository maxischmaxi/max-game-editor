//! The tools of single workspaces: texts, sprite sheets, the build for players and clips for
//! another model.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bevy::math::UVec2;
use mge_format::{AssetRef, GridDef};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    build::{self, BuildPlan, Event, Level},
    export::Snapshot,
    game_config,
    jobs::Job,
    sheet_edit::{self, Slice},
    text_edit,
    workspace::Workspace,
};

use super::{
    Ctx, OpError, OpResult, OpSpec, Outcome, Reply, done,
    game::{log_mark, logged},
    object, parse,
    work::{anchored, inside},
};

/// How long a model may take to stand on its stage.
const PATIENCE: Duration = Duration::from_secs(120);
/// Lines of a build an answer carries.
const LINES: usize = 60;

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "texts_check",
        group: "texts",
        verb: "check",
        title: "Check the texts",
        description: "What is wrong with the texts of the project: keys that are shown but exist nowhere, keys \
                      without a translation by language, keys in more than one document, translations that \
                      take other values than their source, and keys nothing shows.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(texts_check),
    },
    OpSpec {
        name: "texts_csv_export",
        group: "texts",
        verb: "export-csv",
        title: "Write texts as a table",
        description: "Writes a text document as a csv file for a translator: key, note and one column for every \
                      language of the project. The path lies in the project, a file there is overwritten. Without a path the csv comes back as text.",
        input_schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "The text document, doc_list with kind text knows them."},
                    "path": {"type": "string", "description": "File to write, relative paths start at the project."},
                }),
                &["name"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(texts_csv_export),
    },
    OpSpec {
        name: "texts_csv_import",
        group: "texts",
        verb: "import-csv",
        title: "Read texts from a table",
        description: "Takes the texts of a csv file, or of csv given as `csv`, into a text document. Its first \
                      line names the columns: key, note and the language codes. Languages the project does not \
                      have yet are added, keys the document does not have yet as well.",
        input_schema: || {
            object(
                json!({
                    "name": {"type": "string"},
                    "path": {"type": "string", "description": "File to read, relative paths start at the project."},
                    "csv": {"type": "string", "description": "The table itself, instead of a path."},
                }),
                &["name"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(texts_csv_import),
    },
    OpSpec {
        name: "sheet_reslice",
        group: "sheet",
        verb: "reslice",
        title: "Cut a sprite sheet by a grid",
        description: "Cuts the image of a sprite sheet into frames by a grid in pixels. Frames that stay where \
                      they were keep their name and their place in animations.",
        input_schema: || {
            let pair = json!({"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2});
            object(
                json!({
                    "name": {"type": "string", "description": "The sprite sheet, doc_list with kind sheet knows them."},
                    "cell": pair,
                    "padding": pair,
                    "offset": pair,
                    "skip_empty": {"type": "boolean", "description": "Cells without a visible pixel make no frame, default true."},
                }),
                &["name", "cell"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(sheet_reslice),
    },
    OpSpec {
        name: "release_build",
        group: "game",
        verb: "release",
        title: "Build the game for players",
        description: "Saves the project, exports it, compiles the game for every enabled target of its build \
                      settings and puts both together into a folder per target. Takes minutes. game_config_get \
                      shows the targets under `package`.",
        input_schema: || {
            object(
                json!({
                    "targets": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Build only the targets with these names.",
                    },
                }),
                &[],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: release_build,
    },
    OpSpec {
        name: "anim_retarget",
        group: "anim",
        verb: "retarget",
        title: "Bring a clip to another model",
        description: "Makes a clip that was made for one model move another one, as a new clip of its own. Both \
                      models need their body parts named in their rig.",
        input_schema: || {
            object(
                json!({
                    "clip": {"type": "string", "description": "Path of the clip, doc_list with kind clip knows them."},
                    "model": {"type": "string", "description": "Path of the model that is to move."},
                }),
                &["clip", "model"],
            )
        },
        live_only: true,
        read_only: false,
        destructive: false,
        run: anim_retarget,
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

fn texts_check(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let report = text_edit::check_texts(&ctx.editor.project);
    let unknown: Vec<Value> = (report.unknown.iter())
        .map(|(key, at)| json!({"key": key, "where": at}))
        .collect();
    let mismatched: Vec<Value> = (report.mismatched.iter())
        .map(|(key, language, what)| json!({"key": key, "language": language, "what": what}))
        .collect();
    Ok(Reply::data(json!({
        "clean": report.is_clean(),
        "unknown": unknown,
        "missing": report.missing,
        "duplicate": report.duplicate,
        "mismatched": mismatched,
        "unused": report.unused,
    })))
}

fn no_texts(name: &str) -> OpError {
    OpError::not_found(format!(
        "no text document {name:?}, doc_list with kind text knows them"
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CsvOut {
    name: String,
    path: Option<String>,
}

fn texts_csv_export(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: CsvOut = parse(args)?;
    let project = &ctx.editor.project;
    let doc = project
        .texts
        .iter()
        .find(|doc| doc.name == args.name)
        .ok_or_else(|| no_texts(&args.name))?;
    let csv = text_edit::write_csv(&doc.def, &project.world.languages);
    let Some(path) = args.path else {
        return Ok(Reply::said(
            csv.clone(),
            json!({"name": args.name, "keys": doc.def.entries.len(), "csv": csv}),
        ));
    };
    let file = inside(&project.root, &path)?;
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    std::fs::write(&file, csv)
        .map_err(|error| OpError::failed(format!("could not write {}: {error}", file.display())))?;
    Ok(Reply::said(
        format!("wrote {} keys to {}", doc.def.entries.len(), file.display()),
        json!({"name": args.name, "keys": doc.def.entries.len(), "path": file}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CsvIn {
    name: String,
    path: Option<String>,
    csv: Option<String>,
}

fn texts_csv_import(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: CsvIn = parse(args)?;
    let project = &mut ctx.editor.project;
    let index = project
        .texts
        .iter()
        .position(|doc| doc.name == args.name)
        .ok_or_else(|| no_texts(&args.name))?;
    let text = match (args.csv, args.path) {
        (Some(_), Some(_)) => return Err(OpError::invalid("give a path or the csv, not both")),
        (Some(csv), None) => csv,
        (None, Some(path)) => {
            let file = anchored(&project.root, &path);
            std::fs::read_to_string(&file).map_err(|error| {
                OpError::failed(format!("could not read {}: {error}", file.display()))
            })?
        }
        (None, None) => return Err(OpError::invalid("the import needs a path or the csv")),
    };
    let rows = text_edit::read_csv(&text).map_err(OpError::invalid)?;
    let languages = text_edit::csv_languages(&rows).map_err(OpError::invalid)?;
    let mut def = project.texts[index].def.clone();
    let imported = text_edit::import_csv(&mut def, &rows).map_err(OpError::invalid)?;
    let added: Vec<String> = languages
        .into_iter()
        .filter(|code| text_edit::add_language(project, code))
        .collect();
    let doc = &mut project.texts[index];
    if doc.def != def {
        doc.checkpoint(false);
        doc.def = def;
        doc.touch();
    }
    Ok(Reply::said(
        format!("{}: {}", args.name, imported.told()),
        json!({
            "name": args.name,
            "updated": imported.updated,
            "added": imported.added,
            "unchanged": imported.unchanged,
            "new_languages": added,
        }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reslice {
    name: String,
    cell: [u32; 2],
    padding: Option<[u32; 2]>,
    offset: Option<[u32; 2]>,
    skip_empty: Option<bool>,
}

fn sheet_reslice(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Reslice = parse(args)?;
    if args.cell.contains(&0) {
        return Err(OpError::invalid(
            "a cell is at least one pixel wide and high",
        ));
    }
    let project = &mut ctx.editor.project;
    let root = project.root.clone();
    let Some(doc) = project.sheets.iter_mut().find(|doc| doc.name == args.name) else {
        return Err(OpError::not_found(format!(
            "no sprite sheet {:?}, doc_list with kind sheet knows them",
            args.name
        )));
    };
    if doc.def.image.as_str().is_empty() {
        return Err(OpError::failed(
            "the sprite sheet has no image yet, doc_update sets it",
        ));
    }
    let file = root.join(doc.def.image.as_str());
    let pixels = image::open(&file)
        .map_err(|error| OpError::failed(format!("could not read {}: {error}", file.display())))?
        .into_rgba8();
    let size = UVec2::new(pixels.width(), pixels.height());
    let grid = GridDef {
        cell: UVec2::from_array(args.cell),
        padding: UVec2::from_array(args.padding.unwrap_or_default()),
        offset: UVec2::from_array(args.offset.unwrap_or_default()),
    };
    let slice = Slice {
        grid,
        skip_empty: args.skip_empty.unwrap_or(true),
    };
    let rects = sheet_edit::sliced(size, Some(pixels.as_raw()), slice);
    if rects.is_empty() {
        return Err(OpError::failed("this grid cuts no frame out of the image"));
    }
    let mut def = doc.def.clone();
    def.image_size = size;
    sheet_edit::reslice(&mut def, &rects, grid);
    let frames = def.frames.len();
    if doc.def != def {
        doc.checkpoint(false);
        doc.def = def;
        doc.touch();
    }
    Ok(Reply::said(
        format!("{} has {frames} frames now", args.name),
        json!({"name": args.name, "frames": frames, "image_size": size.to_array()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    targets: Option<Vec<String>>,
}

fn release_build(ctx: &mut Ctx, args: Value) -> Outcome {
    let start = (|| {
        let args: Release = parse(args)?;
        let editor = &mut *ctx.editor;
        let Some(config) = game_config::of(&editor.project.root) else {
            return Err(OpError::failed(
                "the project has no game yet, game_config_set names its folder",
            ));
        };
        let mut package = config.package.clone();
        if let Some(wanted) = &args.targets {
            if let Some(unknown) = wanted
                .iter()
                .find(|name| !package.targets.iter().any(|target| target.name == **name))
            {
                let known: Vec<&str> = package
                    .targets
                    .iter()
                    .map(|target| target.name.as_str())
                    .collect();
                return Err(OpError::invalid(format!(
                    "no target {unknown:?}, there is: {}",
                    known.join(", ")
                )));
            }
            for target in &mut package.targets {
                target.enabled = wanted.contains(&target.name);
            }
        }
        if !package.targets.iter().any(|target| target.enabled) {
            return Err(OpError::failed(
                "no target is enabled, game_config_set changes them under package",
            ));
        }
        editor.save_now();
        if editor.project.is_dirty() {
            return Err(OpError::failed(
                "the build needs the project saved, and saving failed",
            ));
        }
        let mut warnings: Vec<String> = Vec::new();
        for check in build::text_checks(&editor.project)
            .into_iter()
            .chain(build::nav_checks(&editor.project))
        {
            if !matches!(check.level, Level::Ok) {
                warnings.push(check.text);
            }
        }
        let plan = BuildPlan {
            snapshot: Snapshot::of(&editor.project),
            crate_folder: config.folder.clone(),
            config: package,
        };
        Ok((plan, warnings))
    })();
    let (plan, warnings) = match start {
        Ok(start) => start,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let told = lines.clone();
    let job = Job::start("Building the game", move |context| {
        plan.run(context.progress(), context.cancel(), |event| {
            let mut lines = told.lock().unwrap();
            match event {
                Event::Stage(stage, Some(target)) => {
                    lines.push(format!("== {} ({target})", stage.label()))
                }
                Event::Stage(stage, None) => lines.push(format!("== {}", stage.label())),
                // what compiles fine is of no use afterwards
                Event::Line(line) if line.error => lines.push(line.text),
                Event::Line(_) => {}
            }
        })
    })
    .stoppable();
    Outcome::Pending(Box::new(move |_| {
        let result = job.poll()?;
        let lines = lines.lock().unwrap();
        let tail: Vec<&String> = lines
            .iter()
            .skip(lines.len().saturating_sub(LINES))
            .collect();
        Some(match result {
            Ok(reports) => {
                let built: Vec<Value> = (reports.iter())
                    .map(|report| {
                        json!({
                            "target": report.target,
                            "folder": report.folder,
                            "zip": report.zip,
                            "bytes": report.bytes,
                            "warnings": report.warnings,
                            "error": report.error,
                        })
                    })
                    .collect();
                let about = json!({"builds": built, "warnings": warnings, "output": tail});
                match reports.iter().all(|report| report.error.is_some()) {
                    // nothing came out of it, that is no success
                    true => {
                        let why: Vec<String> = (reports.iter())
                            .map(|report| {
                                format!(
                                    "{}: {}",
                                    report.target,
                                    report.error.clone().unwrap_or_default()
                                )
                            })
                            .collect();
                        Err(OpError::failed(format!(
                            "the build failed: {}",
                            why.join("; ")
                        )))
                    }
                    false => Ok(Reply::said(build::summary(&reports), about)),
                }
            }
            Err(error) => Err(OpError::failed(format!("the build failed: {error}"))),
        })
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Retarget {
    clip: String,
    model: String,
}

fn anim_retarget(ctx: &mut Ctx, args: Value) -> Outcome {
    let start = (|| {
        let args: Retarget = parse(args)?;
        let editor = &mut *ctx.editor;
        let clip = AssetRef::new(&args.clip);
        if editor.project.clip(&clip).is_err() {
            return Err(OpError::not_found(format!(
                "no clip {:?}, doc_list with kind clip knows them",
                args.clip
            )));
        }
        if !crate::project::is_model(&args.model)
            || !editor.project.root.join(&args.model).is_file()
        {
            return Err(OpError::not_found(format!(
                "no model {:?} in the project",
                args.model
            )));
        }
        if editor.anim.work.is_some() {
            return Err(OpError::failed(
                "the animation workspace still works on a clip",
            ));
        }
        editor.workspace = Workspace::Animation;
        editor.animate_model(&AssetRef::new(&args.model));
        Ok(clip)
    })();
    let clip = match start {
        Ok(clip) => clip,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let since = Instant::now();
    let mut mark = None;
    Outcome::Pending(Box::new(move |ctx| {
        let editor = &mut *ctx.editor;
        let Some(from) = mark else {
            if editor.anim.load_failed {
                return Some(Err(OpError::failed("the model could not be loaded")));
            }
            if editor.anim.bones.is_empty() {
                return (since.elapsed() > PATIENCE).then(|| {
                    Err(OpError::failed(
                        "the model did not show its skeleton in time, it may have none",
                    ))
                });
            }
            mark = Some(log_mark(editor));
            editor.retarget_clip(&clip);
            return None;
        };
        if editor.anim.work.is_some() {
            return None;
        }
        let (text, error) = logged(editor, from);
        Some(
            match error || text.starts_with("could not") || text.is_empty() {
                true if text.is_empty() => Err(OpError::failed("the clip was not brought over")),
                true => Err(OpError::failed(text)),
                false => {
                    // the new clip is the one the workspace shows now
                    let made = editor.clip_doc().map(|doc| doc.path.as_str().to_owned());
                    Ok(Reply::said(
                        text.clone(),
                        json!({"said": text, "from": clip.as_str(), "clip": made}),
                    ))
                }
            },
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn texts_go_out_and_come_back_as_a_table() {
        let (mut editor, root) = editor("special_texts");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "text", "name": "menu"}),
        )
        .unwrap();
        let csv = "key,note,en,xx\nmenu.start,the first button,Start,Los\nmenu.quit,,Quit,\n";
        let reply = run(
            &mut editor,
            "texts_csv_import",
            json!({"name": "menu", "csv": csv}),
        )
        .unwrap();
        assert_eq!(reply.structured["added"], 2, "{}", reply.structured);
        assert!(
            editor
                .project
                .world
                .languages
                .iter()
                .any(|code| code == "xx")
        );

        let reply = run(
            &mut editor,
            "texts_csv_export",
            json!({"name": "menu", "path": "out/menu.csv"}),
        )
        .unwrap();
        assert_eq!(reply.structured["keys"], 2);
        let written = std::fs::read_to_string(root.join("out/menu.csv")).unwrap();
        assert!(
            written.contains("menu.start") && written.contains("Los"),
            "{written}"
        );

        // the same table again changes nothing
        let reply = run(
            &mut editor,
            "texts_csv_import",
            json!({"name": "menu", "path": "out/menu.csv"}),
        )
        .unwrap();
        assert_eq!(reply.structured["unchanged"], 2, "{}", reply.structured);

        let report = run(&mut editor, "texts_check", json!({}))
            .unwrap()
            .structured;
        assert!(
            report["missing"]["xx"]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|key| key == "menu.quit")),
            "{report}"
        );

        let error = run(
            &mut editor,
            "texts_csv_import",
            json!({"name": "nope", "csv": csv}),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, OpError::NOT_FOUND);
        let error = run(&mut editor, "texts_csv_import", json!({"name": "menu"}))
            .err()
            .unwrap();
        assert_eq!(error.code, OpError::INVALID);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_sheet_is_cut_by_a_grid() {
        let (mut editor, root) = editor("special_sheet");
        // two cells of four have a pixel
        let mut picture = image::RgbaImage::new(32, 32);
        picture.put_pixel(3, 3, image::Rgba([255, 0, 0, 255]));
        picture.put_pixel(20, 20, image::Rgba([0, 255, 0, 255]));
        picture.save(root.join("cells.png")).unwrap();
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "sheet", "name": "cells"}),
        )
        .unwrap();
        run(
            &mut editor,
            "doc_update",
            json!({"kind": "sheet", "name": "cells", "patch": {"image": "cells.png"}}),
        )
        .unwrap();

        let reply = run(
            &mut editor,
            "sheet_reslice",
            json!({"name": "cells", "cell": [16, 16]}),
        )
        .unwrap();
        assert_eq!(reply.structured["frames"], 2, "{}", reply.structured);
        let all = json!({"name": "cells", "cell": [16, 16], "skip_empty": false});
        assert_eq!(
            run(&mut editor, "sheet_reslice", all).unwrap().structured["frames"],
            4
        );

        let error = run(
            &mut editor,
            "sheet_reslice",
            json!({"name": "cells", "cell": [0, 16]}),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, OpError::INVALID);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_build_needs_a_game() {
        let (mut editor, root) = editor("special_build");
        let error = run(&mut editor, "release_build", json!({})).err().unwrap();
        assert_eq!(error.code, OpError::FAILED);
        let _ = std::fs::remove_dir_all(root);
    }
}
