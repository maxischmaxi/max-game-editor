//! Work that takes its time, the settings of the editor and what the game declares.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use mge_format::{ComponentDef, EntityId};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    export::Snapshot,
    jobs::{self, Job, Priority},
    settings::Settings,
};

use super::{
    Ctx, OpError, OpResult, OpSpec, Outcome, Reply, doc_property, done,
    game::{log_mark, logged},
    object, open_for_edit, parse, patched,
};

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "jobs",
        group: "state",
        verb: "jobs",
        title: "List running work",
        description: "The work the editor does in the background: imports, bakes, exports, commands of the game. \
                      Each with its id, how far it is and whether it can be stopped.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(list),
    },
    OpSpec {
        name: "job_wait",
        group: "state",
        verb: "wait",
        title: "Wait for running work",
        description: "Waits until a piece of background work is through, or all of it without an id. A game \
                      that runs counts as work, so give an id while one runs. Answers after `seconds` with \
                      what still runs.",
        input_schema: || {
            object(
                json!({
                    "id": {"type": "integer", "description": "The id out of jobs. Default: all of them."},
                    "seconds": {"type": "number", "description": "Seconds to wait at most, default 60."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: wait,
    },
    OpSpec {
        name: "job_cancel",
        group: "state",
        verb: "cancel",
        title: "Stop running work",
        description: "Asks a piece of background work to stop. Only work that jobs lists as stoppable listens.",
        input_schema: || {
            object(
                json!({"id": {"type": "integer", "description": "The id out of jobs."}}),
                &["id"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(cancel),
    },
    OpSpec {
        name: "export",
        group: "project",
        verb: "export",
        title: "Export the world",
        description: "Writes the world the way a game ships it into a folder: binary documents, baked textures \
                      and only the files something uses. The project is exported as it is now, saved or not.",
        input_schema: || {
            object(
                json!({"path": {"type": "string", "description": "The folder to write, absolute or relative to the project. It is made when missing."}}),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: export,
    },
    OpSpec {
        name: "export_mod",
        group: "project",
        verb: "export-mod",
        title: "Export the project as a mod",
        description: "Writes the project as a mod of a game: exported like a build, then only the files that \
                      differ from the data of the game (or that it lacks) are kept, with a mod.ron that names the \
                      mod. Players put the folder into `mods` next to the data folder of the game, a game that \
                      takes mods lays it over its data.",
        input_schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "The folder of the mod, absolute or relative to the project. What is in it is replaced."},
                    "base": {"type": "string", "description": "The data folder of the game the mod is for, the `data` folder of a build. Without it every file is kept."},
                    "name": {"type": "string", "description": "Name of the mod, default: the name of its folder."},
                    "version": {"type": "string", "description": "Version of the mod, default 0.1.0."},
                    "description": {"type": "string"},
                    "order": {"type": "integer", "description": "Mods with a larger order lie over those with a smaller one."}
                }),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: export_mod,
    },
    OpSpec {
        name: "nav_bake",
        group: "map",
        verb: "bake-nav",
        title: "Bake the navigation",
        description: "Bakes the navigation mesh of a map from its world as it is now and notes it in the map. \
                      One step of undo.",
        input_schema: || object(json!({"doc": doc_property()}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run: nav_bake,
    },
    OpSpec {
        name: "terrain_generate",
        group: "terrain",
        verb: "generate",
        title: "Generate a landscape",
        description: "Fills the terrain of a map with a generated landscape, as the generator of the \
                      terrain panel does: hills, mountains, an island or flat land over tiles x tiles \
                      around the origin, optionally carved by water. Replaces the heights there, \
                      paint and objects stay. One step of undo. Works in the background, job_wait \
                      waits for it.",
        input_schema: || {
            object(
                json!({
                    "doc": doc_property(),
                    "landscape": {"type": "string", "enum": ["hills", "mountains", "island", "flat"], "description": "Default hills."},
                    "seed": {"type": "integer", "minimum": 0},
                    "height": {"type": "number", "description": "Of the highest peaks, default 24."},
                    "feature_size": {"type": "number", "description": "Size of the largest features, default 96."},
                    "tiles": {"type": "array", "items": {"type": "integer", "minimum": 1, "maximum": 64}, "minItems": 2, "maxItems": 2, "description": "Tiles along x and z, default [4, 4]."},
                    "erosion": {"type": "integer", "minimum": 0, "description": "Water droplets per tile that carve it, 0 for none, a few thousand look real."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: terrain_generate,
    },
    OpSpec {
        name: "nav_path",
        group: "map",
        verb: "nav-path",
        title: "Find a way on the navigation",
        description: "The way a walker takes from one point to another on the baked navigation mesh of a \
                      map: its corners and length, or that there is none. Both points may be a little off \
                      the mesh. Says when the world changed since the bake, nav_bake bakes anew.",
        input_schema: || {
            let point =
                json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
            object(
                json!({"doc": doc_property(), "from": point, "to": point}),
                &["from", "to"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(nav_path),
    },
    OpSpec {
        name: "light_rebake",
        group: "map",
        verb: "retake-light",
        title: "Take the light in anew",
        description: "Takes the pictures of the reflection probes and the light of the light volumes of the open \
                      map in anew, after what is around them changed, and waits until all are done. They do this \
                      by themselves when they are moved or changed, the time of day changes or a model is \
                      placed near them; walls and floors edited by hand need this. Needs an editor with a \
                      window, which draws them. Fails after 10 minutes.",
        input_schema: || object(json!({}), &[]),
        live_only: true,
        read_only: false,
        destructive: false,
        run: light_rebake,
    },
    OpSpec {
        name: "light_volume_fit",
        group: "map",
        verb: "fit-volume",
        title: "Fit a light volume to its room",
        description: "Casts rays from the middle of the light volume of an entity of the open map along its \
                      axes and makes the volume fill the room between the walls they hit, moving the entity to \
                      the middle of it. Sides where no wall is within 100 m are left 4 m open. Put the entity \
                      inside the room first. Needs an editor with a window, whose view casts the rays. One \
                      step of undo.",
        input_schema: || {
            object(
                json!({"id": {"type": "integer", "description": "The entity with the light volume."}}),
                &["id"],
            )
        },
        live_only: true,
        read_only: false,
        destructive: false,
        run: light_volume_fit,
    },
    OpSpec {
        name: "settings_get",
        group: "project",
        verb: "settings",
        title: "Read the editor settings",
        description: "The preferences of the editor on this computer: camera, snapping, graphics of the \
                      viewport, saving.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(settings_get),
    },
    OpSpec {
        name: "settings_set",
        group: "project",
        verb: "set-settings",
        title: "Change the editor settings",
        description: "Changes the preferences of the editor with a JSON merge patch on what settings_get \
                      answers, like {\"snap_translate\": 0.5}. Values are clamped to what the settings window \
                      allows. Whether agents may work in the editor is not changed from here.",
        input_schema: || {
            object(
                json!({"settings": {"type": "object", "description": "Merge patch on the settings."}}),
                &["settings"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(settings_set),
    },
    OpSpec {
        name: "schema_describe",
        group: "schema",
        verb: "describe",
        title: "Describe a type of the game",
        description: "One component or table row the game declares, with its fields, their types and defaults.",
        input_schema: || {
            object(
                json!({"type": {"type": "string", "description": "The short name of the type, as schema_components lists it."}}),
                &["type"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(schema_describe),
    },
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

fn listed() -> Vec<Value> {
    (jobs::running().into_iter())
        .map(|job| {
            json!({
                "id": job.id,
                "label": job.label,
                "progress": job.share,
                "queued": job.queued,
                "stoppable": job.stoppable,
            })
        })
        .collect()
}

fn list(_ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let jobs = listed();
    let text = match jobs.is_empty() {
        true => "nothing runs".to_owned(),
        false => (jobs.iter())
            .map(|job| {
                format!(
                    "{} {}",
                    job["id"],
                    job["label"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    Ok(Reply::said(text, json!({"jobs": jobs})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wait {
    id: Option<u64>,
    seconds: Option<f64>,
}

fn wait(_ctx: &mut Ctx, args: Value) -> Outcome {
    let args: Wait = match parse(args) {
        Ok(args) => args,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let patience = Duration::from_secs_f64(args.seconds.unwrap_or(60.0).clamp(0.0, 3600.0));
    let begun = Instant::now();
    Outcome::Pending(Box::new(move |_| {
        let left: Vec<Value> = (listed().into_iter())
            .filter(|job| args.id.is_none_or(|id| job["id"] == id))
            .collect();
        if left.is_empty() {
            return Some(Ok(Reply::said(
                "done",
                json!({"finished": true, "jobs": []}),
            )));
        }
        if begun.elapsed() < patience {
            return None;
        }
        Some(Ok(Reply::said(
            format!("{} still running", left.len()),
            json!({"finished": false, "jobs": left}),
        )))
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    id: u64,
}

fn cancel(_ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Cancel = parse(args)?;
    let Some(job) = jobs::running().into_iter().find(|job| job.id == args.id) else {
        return Err(OpError::not_found(format!(
            "no work with the id {} runs, jobs lists it",
            args.id
        )));
    };
    if !job.stoppable {
        return Err(OpError::failed(format!("{} cannot be stopped", job.label)));
    }
    jobs::stop(args.id);
    Ok(Reply::said(
        format!("asked {} to stop", job.label),
        json!({"id": args.id, "label": job.label}),
    ))
}

/// A path the caller gave, taken from the project when it is relative.
pub(super) fn anchored(root: &Path, path: &str) -> PathBuf {
    match Path::new(path).is_absolute() {
        true => PathBuf::from(path),
        false => root.join(path),
    }
}

/// A file an operation may write: inside the project, whatever the caller named.
/// Exports are for the project, a path that leaves it is refused, links included.
pub(super) fn inside(root: &Path, path: &str) -> Result<PathBuf, OpError> {
    let outside = || {
        OpError::invalid(format!(
            "{path:?} is not in the project, files are only written inside {}",
            root.display()
        ))
    };
    let file = anchored(root, path);
    if file
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(outside());
    }
    let root = root.canonicalize().map_err(|_| outside())?;
    // the nearest folder that exists says where a link leads
    let mut known = file.as_path();
    let real = loop {
        match known.canonicalize() {
            Ok(real) => break real,
            Err(_) => known = known.parent().ok_or_else(outside)?,
        }
    };
    match real.starts_with(&root) {
        true => Ok(file),
        false => Err(outside()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    path: String,
}

fn export(ctx: &mut Ctx, args: Value) -> Outcome {
    let args: Export = match parse(args) {
        Ok(args) => args,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let root = &ctx.editor.project.root;
    let target = anchored(root, &args.path);
    // an export into the project would export itself the next time
    if target == *root {
        return Outcome::Done(Err(OpError::invalid(
            "the export needs a folder of its own, not the project",
        )));
    }
    let snapshot = Snapshot::of(&ctx.editor.project);
    let folder = target.clone();
    let job = Job::pooled("Exporting", Priority::Background, move |context| {
        snapshot
            .run(&folder, context.progress())
            .map_err(|error| error.to_string())
    });
    Outcome::Pending(Box::new(move |_| {
        Some(match job.poll()? {
            Ok(report) => Ok(Reply::said(
                format!("{} to {}", report.summary(), target.display()),
                json!({
                    "path": target,
                    "documents": report.documents,
                    "files": report.files,
                    "missing": report.missing,
                }),
            )),
            Err(error) => Err(OpError::failed(format!("export failed: {error}"))),
        })
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportMod {
    path: String,
    base: Option<String>,
    name: Option<String>,
    version: Option<String>,
    description: Option<String>,
    order: Option<i32>,
}

fn export_mod(ctx: &mut Ctx, args: Value) -> Outcome {
    let args: ExportMod = match parse(args) {
        Ok(args) => args,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let root = &ctx.editor.project.root;
    let target = anchored(root, &args.path);
    if crate::project::same_file(&target, root) || root.starts_with(&target) {
        return Outcome::Done(Err(OpError::invalid(
            "the mod needs a folder of its own, not the project",
        )));
    }
    let base = args.base.as_deref().map(|base| anchored(root, base));
    if let Some(base) = base.as_ref().filter(|base| !base.is_dir()) {
        return Outcome::Done(Err(OpError::invalid(format!(
            "{} is no folder",
            base.display()
        ))));
    }
    let name = (args.name.clone())
        .or_else(|| (target.file_name()).map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let info = mge_runtime::mods::ModInfo {
        name,
        version: args.version.unwrap_or_else(|| "0.1.0".to_owned()),
        description: args.description.unwrap_or_default(),
        order: args.order.unwrap_or(0),
    };
    let snapshot = Snapshot::of(&ctx.editor.project);
    let folder = target.clone();
    let job = Job::pooled("Exporting the mod", Priority::Background, move |context| {
        crate::export::write_mod(
            snapshot,
            &folder,
            base.as_deref(),
            &info,
            context.progress(),
        )
    });
    Outcome::Pending(Box::new(move |_| {
        Some(match job.poll()? {
            Ok(report) => Ok(Reply::said(
                format!(
                    "{} files of the mod in {}, {} the same as the game",
                    report.kept.len(),
                    target.display(),
                    report.dropped
                ),
                json!({"path": target, "files": report.kept, "unchanged": report.dropped}),
            )),
            Err(error) => Err(OpError::failed(format!(
                "the mod could not be written: {error}"
            ))),
        })
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneDoc {
    doc: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Landscape {
    doc: Option<String>,
    landscape: Option<String>,
    seed: Option<u32>,
    height: Option<f32>,
    feature_size: Option<f32>,
    tiles: Option<[i32; 2]>,
    erosion: Option<u32>,
}

fn terrain_generate(ctx: &mut Ctx, args: Value) -> Outcome {
    use mge_runtime::terrain::generate::{self, GenerateSettings, Landscape as Kind};

    let begun = (|| {
        let args: Landscape = parse(args)?;
        let editor = &mut *ctx.editor;
        let (doc, terrain) = super::map::with_terrain(editor, args.doc.as_deref())?;
        let default = GenerateSettings::default();
        let landscape = match args.landscape.as_deref() {
            None | Some("hills") => Kind::Hills,
            Some("mountains") => Kind::Mountains,
            Some("island") => Kind::Island,
            Some("flat") => Kind::Flat,
            Some(other) => return Err(OpError::invalid(format!("there is no landscape {other}"))),
        };
        let settings = GenerateSettings {
            landscape,
            seed: args.seed.unwrap_or(default.seed),
            height: args.height.unwrap_or(default.height),
            feature_size: args.feature_size.unwrap_or(default.feature_size),
            tiles: args
                .tiles
                .map_or(default.tiles, |[x, z]| bevy::math::IVec2::new(x, z)),
            erosion: args.erosion.unwrap_or(0),
        };
        if !(settings.height.is_finite() && settings.feature_size > 0.0)
            || settings.tiles.min_element() < 1
            || settings.tiles.max_element() > 64
        {
            return Err(OpError::invalid(
                "feature_size is more than 0 and tiles between 1 and 64",
            ));
        }
        let cells = terrain.cells;
        let cell = terrain.tile_size / cells.max(1) as f32;
        let job = Job::pooled("Generating the terrain", Priority::Soon, move |context| {
            let progress = |share: f32| context.progress().set(share);
            Ok(generate::heights(
                &settings,
                cells,
                cell,
                &progress,
                context.cancel(),
            ))
        })
        .stoppable();
        Ok((doc, settings, job, editor.map().path.clone()))
    })();
    let (doc, settings, job, map) = match begun {
        Ok(begun) => begun,
        Err(error) => return Outcome::Done(Err(error)),
    };
    Outcome::Pending(Box::new(move |ctx| {
        let heights = match job.poll()? {
            Ok(Some(heights)) => heights,
            Ok(None) => {
                return Some(Err(OpError {
                    code: OpError::CANCELLED,
                    message: "stopped, the terrain was not generated".to_owned(),
                }));
            }
            Err(error) => return Some(Err(OpError::failed(error))),
        };
        let editor = &mut *ctx.editor;
        if editor.map().path != map {
            super::open_for_edit(editor, Some(&doc)).ok()?;
        }
        if editor.terrain().is_none() {
            return Some(Err(OpError::failed(
                "the terrain is gone, nothing was generated",
            )));
        }
        let mut fits = false;
        editor.edit_terrain(|field| fits = generate::apply(field, &settings, &heights));
        if !fits {
            return Some(Err(OpError::failed(
                "the terrain changed its size, nothing was generated",
            )));
        }
        editor.seal_history();
        let field = editor.field();
        let tiles = field.coords().len();
        Some(Ok(Reply::said(
            format!("generated the terrain of {doc}, {tiles} tiles"),
            json!({"doc": doc, "tiles": tiles}),
        )))
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NavWay {
    doc: Option<String>,
    from: [f32; 3],
    to: [f32; 3],
}

fn nav_path(ctx: &mut Ctx, args: Value) -> OpResult {
    use bevy::math::Vec3;
    use mge_format::{Document, NavMeshDef};
    use mge_runtime::nav::NavMesh;

    let args: NavWay = parse(args)?;
    let editor = &*ctx.editor;
    let addr = super::resolve(editor, args.doc.as_deref())?;
    let super::DocAddr::Map(_) = addr else {
        return Err(OpError::invalid("a prefab has no navigation, name a map"));
    };
    let map = super::doc_at(editor, addr);
    let Some(file) = map.def.nav.mesh.as_ref().map(|file| file.as_str()) else {
        return Err(OpError::failed(format!(
            "map {} has no navigation yet, nav_bake bakes it",
            map.name
        )));
    };
    let inside = std::path::Path::new(file)
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)));
    if !inside {
        return Err(OpError::invalid(format!(
            "{file} is not a file of the project"
        )));
    }
    let bytes = std::fs::read(editor.project.root.join(file))
        .map_err(|error| OpError::failed(format!("{file} cannot be read: {error}")))?;
    let def = NavMeshDef::decode(&bytes)
        .map_err(|error| OpError::failed(format!("{file} cannot be read: {error}")))?;
    if let Some(problem) = def.problem() {
        return Err(OpError::failed(format!("{file}: {problem}")));
    }
    let stale = crate::nav_bake::hash(&crate::nav_bake::collect(&editor.project, map))
        != map.def.nav.baked_from;
    let mesh = NavMesh::new(def);
    let round = |v: Vec3| [v.x, v.y, v.z].map(|n| (n * 1000.0).round() / 1000.0);
    let (from, to) = (Vec3::from_array(args.from), Vec3::from_array(args.to));
    let Some(way) = mesh.path(from, to) else {
        let off = [("from", from), ("to", to)]
            .into_iter()
            .filter(|(_, point)| mesh.snap(*point, mge_runtime::nav::SNAP).is_none())
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        let text = match off.is_empty() {
            true => "there is no way between the two".to_owned(),
            false => format!("{} is off the navigation mesh", off.join(" and ")),
        };
        return Ok(Reply::said(
            text,
            json!({"found": false, "off_mesh": off, "stale": stale}),
        ));
    };
    let mut text = format!("{:.1} m, {} corners", way.length, way.points.len());
    if stale {
        text.push_str(", the world changed since the bake");
    }
    Ok(Reply::said(
        text,
        json!({
            "found": true,
            "length": way.length,
            "points": way.points.iter().map(|point| round(*point)).collect::<Vec<_>>(),
            "stale": stale,
        }),
    ))
}

fn nav_bake(ctx: &mut Ctx, args: Value) -> Outcome {
    let begun = (|| {
        let args: OneDoc = parse(args)?;
        let editor = &mut *ctx.editor;
        let doc = open_for_edit(editor, args.doc.as_deref())?;
        if editor.active_prefab.is_some() {
            return Err(OpError::invalid("a prefab has no navigation, name a map"));
        }
        if editor.nav.baking() {
            return Err(OpError::failed(
                "a bake is still running, job_wait waits for it",
            ));
        }
        let mark = log_mark(editor);
        crate::nav::bake(editor);
        Ok((doc, mark))
    })();
    let (doc, mark) = match begun {
        Ok(begun) => begun,
        Err(error) => return Outcome::Done(Err(error)),
    };
    Outcome::Pending(Box::new(move |ctx| {
        let editor = &mut *ctx.editor;
        // a window does this once a frame as well, the second one finds nothing
        crate::nav::finish_bake(editor);
        if editor.nav.baking() {
            return None;
        }
        let (said, error) = logged(editor, mark);
        if error || !said.starts_with("navigation baked") {
            return Some(Err(OpError::failed(match said.is_empty() {
                true => "the navigation was not baked".to_owned(),
                false => said,
            })));
        }
        editor.seal_history();
        let nav = &editor.map().def.nav;
        Some(Ok(Reply::said(
            said,
            json!({"doc": doc, "mesh": nav.mesh, "enabled": nav.enabled}),
        )))
    }))
}

fn light_rebake(ctx: &mut Ctx, args: Value) -> Outcome {
    if let Err(error) = parse::<Nothing>(args) {
        return Outcome::Done(Err(error));
    }
    ctx.editor.rebake_requested = true;
    let begun = Instant::now();
    Outcome::Pending(Box::new(move |ctx| {
        let editor = &mut *ctx.editor;
        // the request is taken up by the preview once a frame
        if editor.rebake_requested || editor.light_baking > 0 {
            return (begun.elapsed() > Duration::from_secs(600)).then(|| {
                editor.rebake_requested = false;
                Err(OpError::failed(format!(
                    "{} probes and volumes did not take their light in within 10 minutes",
                    editor.light_baking
                )))
            });
        }
        Some(Ok(Reply::said(
            "the light was taken in anew",
            json!({"status": editor.status}),
        )))
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fit {
    id: u64,
}

fn light_volume_fit(ctx: &mut Ctx, args: Value) -> Outcome {
    let id = match parse::<Fit>(args) {
        Ok(fit) => EntityId(fit.id),
        Err(error) => return Outcome::Done(Err(error)),
    };
    let editor = &mut *ctx.editor;
    let volume = (editor.entity(id)).map(|entity| {
        (entity.components.iter())
            .any(|component| matches!(component, ComponentDef::LightVolume(_)))
    });
    match volume {
        None => {
            return Outcome::Done(Err(OpError::not_found(format!(
                "there is no entity {}",
                id.0
            ))));
        }
        Some(false) => {
            return Outcome::Done(Err(OpError::invalid(format!(
                "entity {} has no light volume",
                id.0
            ))));
        }
        Some(true) => {}
    }
    editor.fit_outcome = None;
    editor.fit_volume = Some(id);
    Outcome::Pending(Box::new(move |ctx| {
        let editor = &mut *ctx.editor;
        // the view casts the rays once a frame
        let outcome = editor.fit_outcome.take()?;
        let volume = (editor.entity(id))
            .map(|entity| (entity.transform.translation, entity.components.clone()));
        Some(match outcome {
            Ok(said) => Ok(Reply::said(
                said,
                json!({"id": id.0, "entity": volume.map(|(at, components)| json!({"translation": at, "components": components}))}),
            )),
            Err(error) => Err(OpError::failed(error)),
        })
    }))
}

fn settings_get(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let value = serde_json::to_value(&ctx.editor.settings)
        .map_err(|error| OpError::failed(error.to_string()))?;
    Ok(Reply::data(value))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsSet {
    settings: Value,
}

fn settings_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: SettingsSet = parse(args)?;
    // who may work in the editor is the user's to decide
    for locked in ["mcp_enabled", "mcp_port", "agent_dirs"] {
        if args.settings.get(locked).is_some() {
            return Err(OpError::invalid(format!(
                "{locked} is only changed in the settings window"
            )));
        }
    }
    let before = serde_json::to_value(&ctx.editor.settings).unwrap_or_default();
    if let Some(patch) = args.settings.as_object() {
        for key in patch.keys() {
            if before.get(key).is_none() {
                return Err(OpError::invalid(format!(
                    "there is no setting {key}, settings_get lists them"
                )));
            }
        }
    }
    let settings: Settings = patched(&ctx.editor.settings, &args.settings, "settings")?;
    let settings = settings.clamped();
    // the tests must not touch the settings of the user
    if !cfg!(test)
        && let Some(file) = Settings::file()
    {
        settings.write(&file).map_err(|error| {
            OpError::failed(format!("could not write {}: {error}", file.display()))
        })?;
    }
    ctx.editor.settings = settings;
    settings_get(ctx, json!({}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Describe {
    #[serde(rename = "type")]
    name: String,
}

fn schema_describe(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Describe = parse(args)?;
    let Some(schema) = &ctx.editor.project.schema else {
        return Err(OpError::not_found(
            "the game of this project declares nothing yet, game_refresh_schema reads its types",
        ));
    };
    let found = (schema.components.iter().map(|found| ("component", found)))
        .chain(schema.rows.iter().map(|found| ("row", found)))
        .find(|(_, found)| found.name == args.name || found.path == args.name);
    let Some((kind, found)) = found else {
        let known: Vec<&str> = (schema.components.iter().chain(&schema.rows))
            .map(|known| known.name.as_str())
            .collect();
        return Err(OpError::not_found(format!(
            "the game declares no {}, it has: {}",
            args.name,
            known.join(", ")
        )));
    };
    let mut about =
        serde_json::to_value(found).map_err(|error| OpError::failed(error.to_string()))?;
    about["kind"] = json!(kind);
    Ok(Reply::data(about))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn files_are_only_written_inside_the_project() {
        let root = std::env::temp_dir().join(format!("mge_inside_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("project")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        let project = root.join("project");
        assert!(inside(&project, "out/texts.csv").is_ok());
        assert!(inside(&project, project.join("a.csv").to_str().unwrap()).is_ok());
        assert!(inside(&project, "../other/a.csv").is_err());
        assert!(inside(&project, "out/../../other/a.csv").is_err());
        assert!(inside(&project, root.join("other/a.csv").to_str().unwrap()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("other"), project.join("link")).unwrap();
            assert!(inside(&project, "link/a.csv").is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_world_is_exported_into_a_folder() {
        let (mut editor, root) = editor("work_export");
        let target = root.with_extension("export");
        let done = run(&mut editor, "export", json!({"path": target}))
            .unwrap()
            .structured;
        assert!(done["documents"].as_u64().unwrap() > 0, "{done}");
        assert!(target.is_dir());
        let own = run(&mut editor, "export", json!({"path": root}));
        assert_eq!(own.err().unwrap().code, OpError::INVALID);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(target);
    }

    #[test]
    fn fitting_a_volume_waits_for_the_view() {
        let (mut editor, root) = editor("work_fit");
        let volume = ComponentDef::LightVolume(mge_format::LightVolumeDef::default());
        let id = editor.add_entity("room light", None, vec![volume]);
        let plain = editor.add_entity("plain", None, vec![]);
        let mut world = bevy::prelude::World::new();
        let mut ctx = Ctx {
            editor: &mut editor,
            world: &mut world,
            mode: super::super::Mode::Live,
            batch: false,
        };
        let Outcome::Done(Err(error)) =
            super::super::start(&mut ctx, "light_volume_fit", json!({"id": plain.0}))
        else {
            panic!("an entity without a volume is not fitted");
        };
        assert_eq!(error.code, OpError::INVALID);
        let Outcome::Pending(mut poll) =
            super::super::start(&mut ctx, "light_volume_fit", json!({"id": id.0}))
        else {
            panic!("fitting answers once the view cast its rays");
        };
        assert_eq!(ctx.editor.fit_volume, Some(id));
        assert!(poll(&mut ctx).is_none());
        ctx.editor.fit_volume = None;
        ctx.editor.fit_outcome = Some(Ok("the light volume fills 8.0 × 3.0 × 7.0 m".into()));
        let reply = poll(&mut ctx).unwrap().unwrap();
        assert_eq!(reply.text, "the light volume fills 8.0 × 3.0 × 7.0 m");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn retaking_the_light_waits_for_the_probes_and_volumes() {
        let (mut editor, root) = editor("work_light");
        let mut world = bevy::prelude::World::new();
        let mut ctx = Ctx {
            editor: &mut editor,
            world: &mut world,
            mode: super::super::Mode::Live,
            batch: false,
        };
        ctx.mode = super::super::Mode::Headless;
        let Outcome::Done(Err(error)) = super::super::start(&mut ctx, "light_rebake", json!({}))
        else {
            panic!("without a window nothing takes the light in");
        };
        assert_eq!(error.code, OpError::LIVE_ONLY);
        ctx.mode = super::super::Mode::Live;
        let Outcome::Pending(mut poll) = super::super::start(&mut ctx, "light_rebake", json!({}))
        else {
            panic!("retaking the light answers once it is done");
        };
        assert!(ctx.editor.rebake_requested);
        assert!(poll(&mut ctx).is_none());
        // the preview took the request up and two are still at it
        ctx.editor.rebake_requested = false;
        ctx.editor.light_baking = 2;
        assert!(poll(&mut ctx).is_none());
        ctx.editor.light_baking = 0;
        let reply = poll(&mut ctx).unwrap().unwrap();
        assert_eq!(reply.text, "the light was taken in anew");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_landscape_is_generated() {
        let (mut editor, root) = editor("work_generate");
        assert!(run(&mut editor, "terrain_generate", json!({})).is_err());
        run(&mut editor, "terrain_create", json!({"cells": 16})).unwrap();
        let made = run(
            &mut editor,
            "terrain_generate",
            json!({"landscape": "mountains", "tiles": [2, 2], "height": 40, "seed": 7}),
        )
        .unwrap()
        .structured;
        assert_eq!(made["tiles"], 4);
        let field = editor.field();
        let heights: Vec<f32> = (-10..10)
            .filter_map(|x| field.height_at(bevy::math::Vec2::new(x as f32, 3.0)))
            .collect();
        assert!(
            heights.iter().any(|height| height.abs() > 0.5),
            "{heights:?}"
        );
        run(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(
            editor.field().height_at(bevy::math::Vec2::new(1.0, 3.0)),
            Some(0.0)
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_way_is_found_on_the_navigation() {
        let (mut editor, root) = editor("work_nav_path");
        assert!(
            run(
                &mut editor,
                "nav_path",
                json!({"from": [0, 0, 0], "to": [1, 0, 1]})
            )
            .is_err()
        );
        run(&mut editor, "terrain_create", json!({"cells": 16})).unwrap();
        run(&mut editor, "nav_bake", json!({})).unwrap();
        let way = run(
            &mut editor,
            "nav_path",
            json!({"from": [2, 0, 2], "to": [12, 0, 12]}),
        )
        .unwrap()
        .structured;
        assert_eq!(way["found"], true, "{way}");
        assert_eq!(way["stale"], false);
        assert!(way["length"].as_f64().unwrap() > 14.0);
        let off = run(
            &mut editor,
            "nav_path",
            json!({"from": [2, 0, 2], "to": [80, 0, 80]}),
        )
        .unwrap()
        .structured;
        assert_eq!(off["off_mesh"], json!(["to"]));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_navigation_of_a_map_is_baked() {
        let (mut editor, root) = editor("work_nav");
        let ground = json!({"name": "ground", "components": [
            {"Collider": {"shape": {"Box": {"half_extents": [10.0, 0.5, 10.0]}}}},
        ]});
        // a map without anything to walk on still answers
        let _ = run(&mut editor, "entity_create", ground);
        let baked = run(&mut editor, "nav_bake", json!({}));
        match baked {
            Ok(reply) => {
                assert!(reply.text.starts_with("navigation baked"), "{}", reply.text);
                let mesh = reply.structured["mesh"].as_str().unwrap().to_owned();
                assert!(root.join(&mesh).is_file());
                // the note in the map is one step
                run(&mut editor, "undo", json!({})).unwrap();
                assert!(editor.map().def.nav.mesh.is_none());
            }
            Err(error) => assert_eq!(error.code, OpError::FAILED, "{}", error.message),
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_are_patched_and_clamped() {
        let (mut editor, root) = editor("work_settings");
        let before = run(&mut editor, "settings_get", json!({}))
            .unwrap()
            .structured;
        assert!(before["snap_translate"].is_number());
        let patch = json!({"settings": {"snap_translate": 0.25, "live_save": true}});
        let after = run(&mut editor, "settings_set", patch).unwrap().structured;
        assert_eq!(after["snap_translate"], 0.25);
        assert_eq!(editor.settings.snap_translate, 0.25);
        assert!(editor.settings.live_save);
        assert_eq!(after["fly_speed"], before["fly_speed"]);

        let locked = run(
            &mut editor,
            "settings_set",
            json!({"settings": {"mcp_enabled": true}}),
        );
        assert_eq!(locked.err().unwrap().code, OpError::INVALID);
        let unknown = run(
            &mut editor,
            "settings_set",
            json!({"settings": {"nope": 1}}),
        );
        assert_eq!(unknown.err().unwrap().code, OpError::INVALID);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn work_is_listed_waited_for_and_stopped() {
        let (mut editor, root) = editor("work_jobs");
        let job = Job::start("Counting sheep", |context| {
            while !context.cancel().load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(())
        })
        .stoppable();
        let jobs = run(&mut editor, "jobs", json!({})).unwrap().structured;
        let mine = (jobs["jobs"].as_array().unwrap().iter())
            .find(|job| job["label"] == "Counting sheep")
            .expect("the job is listed")
            .clone();
        assert_eq!(mine["stoppable"], true);

        let waited = run(
            &mut editor,
            "job_wait",
            json!({"id": mine["id"], "seconds": 0.05}),
        )
        .unwrap();
        assert_eq!(waited.structured["finished"], false);
        run(&mut editor, "job_cancel", json!({"id": mine["id"]})).unwrap();
        let waited = run(
            &mut editor,
            "job_wait",
            json!({"id": mine["id"], "seconds": 20}),
        )
        .unwrap();
        assert_eq!(waited.structured["finished"], true);
        assert!(job.wait().is_ok());
        let gone = run(&mut editor, "job_cancel", json!({"id": mine["id"]}));
        assert_eq!(gone.err().unwrap().code, OpError::NOT_FOUND);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_type_of_the_game_is_described() {
        let (mut editor, root) = editor("work_schema");
        let none = run(&mut editor, "schema_describe", json!({"type": "Coin"}));
        assert_eq!(none.err().unwrap().code, OpError::NOT_FOUND);
        editor.project.schema = Some(mge_format::SchemaDef {
            components: vec![mge_format::ComponentSchema {
                name: "Coin".to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let coin = run(&mut editor, "schema_describe", json!({"type": "Coin"}))
            .unwrap()
            .structured;
        assert_eq!(coin["kind"], "component");
        let other = run(&mut editor, "schema_describe", json!({"type": "Gem"}))
            .err()
            .unwrap();
        assert!(other.message.contains("Coin"), "{}", other.message);
        let _ = std::fs::remove_dir_all(root);
    }
}
