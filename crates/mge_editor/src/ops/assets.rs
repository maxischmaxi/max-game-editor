//! The files of a project: what is there, bringing more in, renaming and deleting them.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    import_plan::{self, Step},
    project::{self, Project, Usage},
    state::{Rename, RenameTarget},
};

use super::{Ctx, OpError, OpResult, OpSpec, Outcome, Reply, doc_edit, done, object, parse};

/// Files one answer lists at most.
const ROWS: usize = 500;

pub const OPS: &[OpSpec] = &[
    OpSpec {
        name: "asset_list",
        group: "asset",
        verb: "list",
        title: "List the files",
        description: "The files of the project: imported ones below assets and the documents that are files \
                      (materials, prefabs, interfaces, …). Each with its kind, size and how often maps, prefabs and \
                      materials name it.",
        input_schema: || {
            object(
                json!({
                    "kind": {"type": "string", "description": "Only this kind: model, texture, sound, shader, animation, material, prefab, interface, cue, effect, sheet, table, text, other."},
                    "folder": {"type": "string", "description": "Only files below this folder of the project, like assets/models."},
                    "filter": {"type": "string", "description": "Only paths that contain this text, case does not matter."},
                    "unused": {"type": "boolean", "description": "Only files nothing names."},
                    "limit": {"type": "integer", "description": "How many at most, default and most 500."},
                }),
                &[],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(list),
    },
    OpSpec {
        name: "asset_info",
        group: "asset",
        verb: "info",
        title: "Describe a file",
        description: "Kind, size, uses and, for a picture, its size in pixels. For a model also \
                      its scenes, meshes with their morph targets, skins with their bones and \
                      animations with how long they play: what a rig, an animator or \
                      anim_retarget names.",
        input_schema: || {
            object(
                json!({"path": {"type": "string", "description": "Path inside the project."}}),
                &["path"],
            )
        },
        live_only: false,
        read_only: true,
        destructive: false,
        run: done!(info),
    },
    OpSpec {
        name: "asset_import",
        group: "asset",
        verb: "import",
        title: "Import files",
        description: "Brings files or folders from this computer into the project, the way the import window does: \
                      models are copied or converted to glTF, texture sets become materials, DirectX normal maps are \
                      flipped. With dry_run nothing is written and the answer is what would happen.",
        input_schema: || {
            object(
                json!({
                    "paths": {"type": "array", "items": {"type": "string"}, "description": "Files and folders, absolute or relative to the project."},
                    "dry_run": {"type": "boolean", "description": "Only say what would be imported."},
                    "materials": {"type": "boolean", "description": "Make materials from texture sets, default true."},
                }),
                &["paths"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: import,
    },
    OpSpec {
        name: "asset_reimport",
        group: "asset",
        verb: "reimport",
        title: "Import a file again",
        description: "Reads a file of the project again from the file it was imported from, the way it came in \
                      then. It keeps its path, so what names it stays as it is. Only files an import brought in \
                      know their source, asset_info shows it.",
        input_schema: || {
            object(
                json!({"path": {"type": "string", "description": "Path inside the project."}}),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: reimport,
    },
    OpSpec {
        name: "asset_settings",
        group: "asset",
        verb: "settings",
        title: "Set how a file is read",
        description: "Import settings of a file. filter is how a picture is drawn larger or smaller than it is: \
                      linear blends its pixels, nearest keeps them sharp for pixel art. An export carries the \
                      setting along.",
        input_schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "Path inside the project."},
                    "filter": {"type": "string", "enum": ["linear", "nearest"]},
                }),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(settings),
    },
    OpSpec {
        name: "asset_rename",
        group: "asset",
        verb: "rename",
        title: "Rename a file",
        description: "Gives a file another name, folder and ending stay. What names the file follows. The answer \
                      has the new path.",
        input_schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "Path inside the project."},
                    "name": {"type": "string", "description": "The new name, without folder and ending."},
                }),
                &["path", "name"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(rename),
    },
    OpSpec {
        name: "asset_duplicate",
        group: "asset",
        verb: "duplicate",
        title: "Copy a file",
        description: "Makes a copy next to a file, under a free name. A material is copied as a material.",
        input_schema: || {
            object(
                json!({"path": {"type": "string", "description": "Path inside the project."}}),
                &["path"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(duplicate),
    },
    OpSpec {
        name: "asset_delete",
        group: "asset",
        verb: "delete",
        title: "Delete files",
        description: "Deletes files of the project. A file that is still named by a map, prefab or material stays, \
                      the answer says which and why. The files go into the trash of the project, undo brings them back.",
        input_schema: || {
            object(
                json!({"paths": {"type": "array", "items": {"type": "string"}, "description": "Paths inside the project."}}),
                &["paths"],
            )
        },
        live_only: false,
        read_only: false,
        destructive: true,
        run: done!(delete),
    },
    OpSpec {
        name: "asset_rescan",
        group: "asset",
        verb: "rescan",
        title: "Look for files again",
        description: "Reads the folders of the project again, for files something else wrote there.",
        input_schema: || object(json!({}), &[]),
        live_only: false,
        read_only: false,
        destructive: false,
        run: done!(rescan),
    },
];

/// What a file is, by its path.
pub(super) fn kind_of(project: &Project, path: &str) -> &'static str {
    let paths = |refs: Vec<&str>| refs.contains(&path);
    if paths(
        project
            .materials
            .iter()
            .map(|doc| doc.path.as_str())
            .collect(),
    ) {
        return "material";
    }
    if paths(
        project
            .prefabs
            .iter()
            .map(|doc| doc.path.as_str())
            .collect(),
    ) {
        return "prefab";
    }
    if project::is_ui(path) {
        "interface"
    } else if project::is_cue(path) {
        "cue"
    } else if project::is_effect(path) {
        "effect"
    } else if project::is_sheet(path) {
        "sheet"
    } else if project::is_table(path) {
        "table"
    } else if project::is_text(path) {
        "text"
    } else if project::is_animator(path) || project::is_clip(path) {
        "animation"
    } else if project::is_behavior(path) {
        "behavior"
    } else if project::is_model(path) {
        "model"
    } else if project::is_sound(path) {
        "sound"
    } else if project.kinds.images.iter().any(|file| file == path) {
        "texture"
    } else if project.kinds.shaders.iter().any(|file| file == path) {
        "shader"
    } else {
        "other"
    }
}

/// Every file of the project the tools know: the imported ones and the documents.
fn files(project: &Project) -> Vec<String> {
    let mut all: Vec<String> = project.assets.clone();
    let docs = (project.materials.iter().map(|doc| doc.path.as_str()))
        .chain(project.prefabs.iter().map(|doc| doc.path.as_str()))
        .chain(project.interfaces.iter().map(|doc| doc.path.as_str()))
        .chain(project.cues.iter().map(|doc| doc.path.as_str()))
        .chain(project.effects.iter().map(|doc| doc.path.as_str()))
        .chain(project.sheets.iter().map(|doc| doc.path.as_str()))
        .chain(project.tables.iter().map(|doc| doc.path.as_str()))
        .chain(project.texts.iter().map(|doc| doc.path.as_str()));
    for path in docs {
        if !all.iter().any(|known| known == path) {
            all.push(path.to_owned());
        }
    }
    all.sort();
    all
}

fn row(project: &Project, path: &str, uses: u32) -> Value {
    let size = std::fs::metadata(project.root.join(path))
        .map(|about| about.len())
        .ok();
    json!({"path": path, "kind": kind_of(project, path), "size": size, "uses": uses})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    kind: Option<String>,
    folder: Option<String>,
    filter: Option<String>,
    unused: Option<bool>,
    limit: Option<usize>,
}

fn list(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: List = parse(args)?;
    let project = &ctx.editor.project;
    let uses = project.usage_with(&mut Usage::default());
    let folder = args
        .folder
        .as_deref()
        .map(|folder| format!("{}/", folder.trim_matches('/')));
    let filter = args.filter.as_deref().map(str::to_lowercase);
    let limit = args.limit.unwrap_or(ROWS).min(ROWS);
    let mut rows = Vec::new();
    let mut total = 0;
    for path in files(project) {
        let count = uses.get(&path).copied().unwrap_or(0);
        let fits = args
            .kind
            .as_deref()
            .is_none_or(|kind| kind == kind_of(project, &path))
            && folder
                .as_deref()
                .is_none_or(|folder| path.starts_with(folder))
            && filter
                .as_deref()
                .is_none_or(|filter| path.to_lowercase().contains(filter))
            && !(args.unused == Some(true) && count > 0);
        if !fits {
            continue;
        }
        total += 1;
        if rows.len() < limit {
            rows.push(row(project, &path, count));
        }
    }
    let truncated = total > rows.len();
    Ok(Reply::data(
        json!({"files": rows, "total": total, "truncated": truncated}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnePath {
    path: String,
}

/// The path as the project writes it, when it has such a file.
pub(super) fn known(project: &Project, path: &str) -> Result<String, OpError> {
    let path = path.trim_start_matches("./").replace('\\', "/");
    match files(project).into_iter().find(|file| *file == path) {
        Some(file) => Ok(file),
        None => Err(OpError::not_found(format!(
            "the project has no file {path}, asset_list shows them"
        ))),
    }
}

fn info(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OnePath = parse(args)?;
    let project = &ctx.editor.project;
    let path = known(project, &args.path)?;
    let uses = project.usage_with(&mut Usage::default());
    let mut about = row(project, &path, uses.get(&path).copied().unwrap_or(0));
    let file = project.root.join(&path);
    if about["kind"] == "texture"
        && let Ok((width, height)) = image::image_dimensions(&file)
    {
        about["pixels"] = json!([width, height]);
    }
    if about["kind"] == "model" {
        match crate::gltf_anim::about(&file) {
            Ok(model) => about["model"] = model,
            Err(error) => about["unreadable"] = json!(error.to_string()),
        }
    }
    let modified = std::fs::metadata(&file)
        .and_then(|about| about.modified())
        .ok();
    let since = modified.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    about["modified"] = json!(since.map(|since| since.as_secs()));
    if let Some(import) = project.world.imports.get(&mge_format::AssetRef::new(&path)) {
        about["source"] = json!(import.source);
        about["filter"] = json!(filter_name(import.filter));
    }
    Ok(Reply::data(about))
}

fn filter_name(filter: mge_format::TextureFilter) -> &'static str {
    match filter {
        mge_format::TextureFilter::Linear => "linear",
        mge_format::TextureFilter::Nearest => "nearest",
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    path: String,
    filter: Option<String>,
}

fn settings(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Settings = parse(args)?;
    let project = &mut ctx.editor.project;
    let path = known(project, &args.path)?;
    if let Some(filter) = &args.filter {
        let filter = match filter.as_str() {
            "linear" => mge_format::TextureFilter::Linear,
            "nearest" => mge_format::TextureFilter::Nearest,
            other => {
                return Err(OpError::invalid(format!(
                    "filter is linear or nearest, not {other}"
                )));
            }
        };
        project.set_filter(&path, filter);
    }
    let filter = project.world.filter(&mge_format::AssetRef::new(&path));
    Ok(Reply::said(
        format!("{path} is drawn {}", filter_name(filter)),
        json!({"path": path, "filter": filter_name(filter)}),
    ))
}

fn reimport(ctx: &mut Ctx, args: Value) -> Outcome {
    let path = match parse::<OnePath>(args).and_then(|args| known(&ctx.editor.project, &args.path))
    {
        Ok(path) => path,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let editor = &mut *ctx.editor;
    if editor.conversion.is_some() {
        return Outcome::Done(Err(OpError::failed("an import is still running")));
    }
    if let Err(error) = crate::import::reimport(editor, &path) {
        return Outcome::Done(Err(OpError::failed(error)));
    }
    Outcome::Pending(Box::new(move |ctx| {
        let editor = &mut *ctx.editor;
        crate::import::follow_conversion(editor);
        if editor.conversion.is_some() {
            return None;
        }
        editor.project.scan_assets();
        let report = editor.status.clone();
        Some(match report.starts_with("could not") {
            true => Err(OpError::failed(report)),
            false => Ok(Reply::said(report, json!({"path": path}))),
        })
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    paths: Vec<String>,
    dry_run: Option<bool>,
    materials: Option<bool>,
}

fn step_name(step: &Step) -> &'static str {
    match step {
        Step::Copy => "copy",
        Step::CopyModel => "copy with its files",
        Step::ConvertModel => "convert to gltf",
        Step::FlipGreen => "flip the normal map",
        Step::Pack => "pack roughness and metalness",
        Step::WithModel => "comes with its model",
    }
}

fn import(ctx: &mut Ctx, args: Value) -> Outcome {
    let args: Import = match parse(args) {
        Ok(args) => args,
        Err(error) => return Outcome::Done(Err(error)),
    };
    let editor = &mut *ctx.editor;
    let root = editor.project.root.clone();
    let mut picked: Vec<PathBuf> = Vec::new();
    for path in &args.paths {
        let path = match Path::new(path).is_absolute() {
            true => PathBuf::from(path),
            false => root.join(path),
        };
        if !path.exists() {
            return Outcome::Done(Err(OpError::not_found(format!(
                "there is no {}",
                path.display()
            ))));
        }
        picked.push(path);
    }
    if picked.is_empty() {
        return Outcome::Done(Err(OpError::invalid("paths is empty")));
    }
    if editor.conversion.is_some() {
        return Outcome::Done(Err(OpError::failed("an import is still running")));
    }
    let mut plan = import_plan::plan_with(&picked, import_plan::material_names(&editor.project));
    if args.materials == Some(false) {
        for set in &mut plan.sets {
            set.create_material = false;
        }
    }
    let items: Vec<Value> = (plan.items.iter())
        .map(|item| {
            json!({
                "source": item.source,
                "target": item.target,
                "step": step_name(&item.step),
                "imported": item.enabled,
                "reason": item.reason,
            })
        })
        .collect();
    let materials: Vec<&str> = (plan.sets.iter())
        .filter(|set| set.create_material)
        .map(|set| set.material.as_str())
        .collect();
    let about = json!({"items": items, "materials": materials, "truncated": plan.truncated});
    if plan.enabled() == 0 && materials.is_empty() {
        return Outcome::Done(Err(OpError::failed("nothing in there can be imported")));
    }
    if args.dry_run == Some(true) {
        return Outcome::Done(Ok(Reply::data(about)));
    }
    crate::import::run(editor, &plan);
    Outcome::Pending(Box::new(move |ctx| {
        let editor = &mut *ctx.editor;
        // a window does this once a frame as well, twice does no harm
        crate::import::follow_conversion(editor);
        if editor.conversion.is_some() {
            return None;
        }
        editor.project.scan_assets();
        let report = editor.status.clone();
        let mut about = about.clone();
        about["report"] = json!(report);
        Some(match report.starts_with("could not") {
            true => Err(OpError::failed(report)),
            false => Ok(Reply::said(report, about)),
        })
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameArgs {
    path: String,
    name: String,
}

/// The document a path stands for, when it is one that has a name of its own.
fn document(project: &Project, path: &str) -> Option<(&'static str, String)> {
    let named = |kind, name: &String| Some((kind, name.clone()));
    if let Some(doc) = project
        .materials
        .iter()
        .find(|doc| doc.path.as_str() == path)
    {
        return named("material", &doc.name);
    }
    if let Some(doc) = project.prefabs.iter().find(|doc| doc.path.as_str() == path) {
        return named("prefab", &doc.name);
    }
    if let Some(doc) = project
        .interfaces
        .iter()
        .find(|doc| doc.path.as_str() == path)
    {
        return named("interface", &doc.name);
    }
    if let Some(doc) = project.cues.iter().find(|doc| doc.path.as_str() == path) {
        return named("cue", &doc.name);
    }
    if let Some(doc) = project.effects.iter().find(|doc| doc.path.as_str() == path) {
        return named("effect", &doc.name);
    }
    if let Some(doc) = project.sheets.iter().find(|doc| doc.path.as_str() == path) {
        return named("sheet", &doc.name);
    }
    if let Some(doc) = project.tables.iter().find(|doc| doc.path.as_str() == path) {
        return named("table", &doc.name);
    }
    if let Some(doc) = project.texts.iter().find(|doc| doc.path.as_str() == path) {
        return named("text", &doc.name);
    }
    None
}

fn rename(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: RenameArgs = parse(args)?;
    let editor = &mut *ctx.editor;
    let path = known(&editor.project, &args.path)?;
    let name = args.name.trim();
    if name.is_empty() {
        return Err(OpError::invalid("the new name is empty"));
    }
    if let Some((kind, was)) = document(&editor.project, &path) {
        return Err(OpError::invalid(format!(
            "{path} is the {kind} {was:?}, doc_rename renames it"
        )));
    }
    let before = editor.project.assets.clone();
    doc_edit::reported(editor, |editor| {
        editor.rename = Some(Rename {
            target: RenameTarget::File(path.clone()),
            text: name.to_owned(),
            fresh: false,
        });
        editor.finish_rename(true);
    })?;
    editor.project.scan_assets();
    let new = editor
        .project
        .assets
        .iter()
        .find(|file| !before.contains(file))
        .cloned();
    let Some(new) = new else {
        return Ok(Reply::said(
            format!("{path} already has this name"),
            json!({"path": path, "was": path}),
        ));
    };
    Ok(Reply::said(
        format!("renamed {path} to {new}"),
        json!({"path": new, "was": path}),
    ))
}

fn duplicate(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OnePath = parse(args)?;
    let editor = &mut *ctx.editor;
    let path = known(&editor.project, &args.path)?;
    if let Some(index) = editor
        .project
        .materials
        .iter()
        .position(|doc| doc.path.as_str() == path)
    {
        let before = editor.project.materials.len();
        doc_edit::reported(editor, |editor| editor.duplicate_material(index))?;
        let Some(copy) = editor.project.materials.get(before) else {
            return Err(OpError::failed("no copy was made"));
        };
        let (name, copy) = (copy.name.clone(), copy.path.as_str().to_owned());
        return Ok(Reply::said(
            format!("copied {path} to {copy}"),
            json!({"path": copy, "kind": "material", "name": name}),
        ));
    }
    if let Some((kind, name)) = document(&editor.project, &path) {
        return Err(OpError::invalid(format!(
            "{path} is the {kind} {name:?}: read it with doc_get and make another with doc_create"
        )));
    }
    let (folder, base) = path.rsplit_once('/').unwrap_or(("", &path));
    let (stem, extension) = project::split_file_name(base);
    let target = (2..)
        .map(|n| match extension.is_empty() {
            true => format!("{folder}/{stem}_{n}"),
            false => format!("{folder}/{stem}_{n}.{extension}"),
        })
        .find(|target| !editor.project.root.join(target).exists())
        .expect("a free name always exists");
    let (from, to) = (
        editor.project.root.join(&path),
        editor.project.root.join(&target),
    );
    std::fs::copy(&from, &to)
        .map_err(|error| OpError::failed(format!("could not copy {path}: {error}")))?;
    editor.project.scan_assets();
    Ok(Reply::said(
        format!("copied {path} to {target}"),
        json!({"path": target, "kind": kind_of(&editor.project, &target)}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Paths {
    paths: Vec<String>,
}

fn delete(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Paths = parse(args)?;
    let editor = &mut *ctx.editor;
    if args.paths.is_empty() {
        return Err(OpError::invalid("paths is empty"));
    }
    let (mut deleted, mut kept) = (Vec::new(), Vec::new());
    for path in &args.paths {
        let path = path.trim_start_matches("./").replace('\\', "/");
        // looked up again every time, deleting moves the documents after it
        let Some(doomed) = editor.doomed_at(&path) else {
            kept.push(json!({"path": path, "why": "the project has no such file, or it is not deleted as a file"}));
            continue;
        };
        match doc_edit::reported(editor, |editor| editor.delete_doomed(doomed)) {
            Ok(_) => deleted.push(path),
            Err(error) => kept.push(json!({"path": path, "why": error.message})),
        }
    }
    editor.project.scan_assets();
    let about = json!({"deleted": deleted, "kept": kept});
    if deleted.is_empty() {
        let why: Vec<String> = kept
            .iter()
            .map(|kept| format!("{}: {}", kept["path"], kept["why"]))
            .collect();
        return Err(OpError::failed(format!(
            "nothing was deleted\n{}",
            why.join("\n")
        )));
    }
    Ok(Reply::said(
        format!("deleted {} file(s), {} stayed", deleted.len(), kept.len()),
        about,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

fn rescan(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    let editor = &mut *ctx.editor;
    let before = files(&editor.project);
    editor.project.scan_assets();
    let after = files(&editor.project);
    let added: Vec<&String> = after.iter().filter(|file| !before.contains(file)).collect();
    let gone: Vec<&String> = before.iter().filter(|file| !after.contains(file)).collect();
    Ok(Reply::said(
        format!(
            "{} file(s), {} new, {} gone",
            after.len(),
            added.len(),
            gone.len()
        ),
        json!({"files": after.len(), "added": added, "gone": gone}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    /// A small picture below the folder of the test.
    fn picture(folder: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(folder).unwrap();
        let file = folder.join(name);
        image::RgbImage::from_pixel(4, 2, image::Rgb([200, 100, 50]))
            .save(&file)
            .unwrap();
        file
    }

    #[test]
    fn files_are_imported_listed_copied_renamed_and_deleted() {
        let (mut editor, root) = editor("assets");
        let outside = root.with_extension("outside");
        let source = picture(&outside, "bark.png");

        let args = json!({"paths": [source], "dry_run": true});
        let plan = run(&mut editor, "asset_import", args).unwrap().structured;
        let target = plan["items"][0]["target"].as_str().unwrap().to_owned();
        assert!(!root.join(&target).exists());

        let done = run(
            &mut editor,
            "asset_import",
            json!({"paths": [source], "materials": false}),
        );
        assert_eq!(done.unwrap().structured["items"][0]["target"], target);
        assert!(root.join(&target).exists());

        let listed = run(&mut editor, "asset_list", json!({"kind": "texture"}))
            .unwrap()
            .structured;
        assert_eq!(
            listed["files"],
            json!([{"path": target, "kind": "texture", "size": listed["files"][0]["size"], "uses": 0}])
        );
        let about = run(&mut editor, "asset_info", json!({"path": target}))
            .unwrap()
            .structured;
        assert_eq!(about["pixels"], json!([4, 2]));

        let copy = run(&mut editor, "asset_duplicate", json!({"path": target}))
            .unwrap()
            .structured;
        let copy = copy["path"].as_str().unwrap().to_owned();
        assert!(root.join(&copy).exists() && copy != target);

        let renamed = run(
            &mut editor,
            "asset_rename",
            json!({"path": copy, "name": "moss"}),
        )
        .unwrap()
        .structured;
        let moss = renamed["path"].as_str().unwrap().to_owned();
        assert!(moss.ends_with("/moss.png"), "{moss}");
        assert!(root.join(&moss).exists() && !root.join(&copy).exists());

        // something another program wrote
        let stray = picture(&root.join("assets/textures"), "stray.png");
        let found = run(&mut editor, "asset_rescan", json!({}))
            .unwrap()
            .structured;
        assert_eq!(found["added"], json!(["assets/textures/stray.png"]));

        let gone = run(
            &mut editor,
            "asset_delete",
            json!({"paths": [moss, "assets/nope.png"]}),
        )
        .unwrap()
        .structured;
        assert_eq!(gone["deleted"], json!([moss]));
        assert_eq!(gone["kept"][0]["path"], "assets/nope.png");
        assert!(!root.join(&moss).exists() && stray.exists());
        let none = run(
            &mut editor,
            "asset_delete",
            json!({"paths": ["assets/nope.png"]}),
        );
        assert_eq!(none.err().unwrap().code, OpError::FAILED);

        let missing = run(
            &mut editor,
            "asset_import",
            json!({"paths": ["/nowhere/at/all.png"]}),
        );
        assert_eq!(missing.err().unwrap().code, OpError::NOT_FOUND);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn documents_are_files_too() {
        let (mut editor, root) = editor("assets_docs");
        run(
            &mut editor,
            "doc_create",
            json!({"kind": "material", "name": "stone"}),
        )
        .unwrap();
        let listed = run(&mut editor, "asset_list", json!({"kind": "material"}))
            .unwrap()
            .structured;
        let path = listed["files"][0]["path"].as_str().unwrap().to_owned();
        assert_eq!(path, "materials/stone.mat.ron");

        let renamed = run(
            &mut editor,
            "asset_rename",
            json!({"path": path, "name": "rock"}),
        );
        assert_eq!(renamed.err().unwrap().code, OpError::INVALID);
        let copy = run(&mut editor, "asset_duplicate", json!({"path": path}))
            .unwrap()
            .structured;
        assert_eq!(copy["kind"], "material");
        let names = run(&mut editor, "doc_list", json!({"kind": "material"}))
            .unwrap()
            .structured;
        assert_eq!(names["material"].as_array().unwrap().len(), 2);

        run(&mut editor, "asset_delete", json!({"paths": [path]})).unwrap();
        let names = run(&mut editor, "doc_list", json!({"kind": "material"}))
            .unwrap()
            .structured;
        assert_eq!(names["material"], json!([copy["name"]]));
        let _ = std::fs::remove_dir_all(root);
    }
}
