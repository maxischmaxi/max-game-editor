//! What only an editor with a window can do: pictures, the camera, the selection, the panels
//! and the work that needs a model on its stage.

use std::{
    io::Cursor,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use bevy::{
    gizmos::transform_gizmo::{TransformGizmoMode, TransformGizmoSettings, TransformGizmoSpace},
    prelude::*,
    render::view::window::screenshot::{Screenshot, ScreenshotCaptured},
    window::PrimaryWindow,
};
use mge_format::{AssetRef, ColliderAssetDef, EntityId, LodAssetDef};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    camera::{OrbitCamera, ViewportCamera},
    state::Editor,
    ui::windows::{Extra, Kind},
    workspace::{self, Workspace},
};

use super::{
    Ctx, OpError, OpResult, OpSpec, Outcome, Png, Reply, doc_property, done, object, open_for_edit,
    parse,
};

/// How long a picture or a model on its stage may take.
const PATIENCE: Duration = Duration::from_secs(120);
/// How long a window may take to show up.
const WINDOW: Duration = Duration::from_secs(10);
/// Longest side of a picture when nothing else is asked for.
const SIDE: u32 = 1280;

const PANELS: [&str; 7] = [
    "messages",
    "settings",
    "game_settings",
    "output",
    "build",
    "profiler",
    "history",
];

macro_rules! live {
    ($name:literal, $group:literal, $verb:literal, $title:literal, $description:expr, $schema:expr, $read:literal, $run:expr) => {
        OpSpec {
            name: $name,
            group: $group,
            verb: $verb,
            title: $title,
            description: $description,
            input_schema: $schema,
            live_only: true,
            read_only: $read,
            destructive: false,
            run: $run,
        }
    };
}

pub const OPS: &[OpSpec] = &[
    live!(
        "screenshot",
        "view",
        "screenshot",
        "Take a picture of the editor",
        "A picture of what the editor shows: the viewport alone, the whole window with its panels, \
         or a window of its own like the profiler. Use it to check how a scene looks. With `view` \
         the camera looks from above, the front, the side or at an angle for the picture and \
         goes back afterwards; `ids` frames these entities, `focus` and `distance` place it.",
        || {
            object(
                json!({
                    "target": {"type": "string", "enum": ["viewport", "window"], "description": "Default viewport."},
                    "max_size": {"type": "integer", "description": "Longest side in pixels, default 1280."},
                    "panel": {"type": "string", "enum": PANELS, "description": "Takes this window of its own instead, it has to be shown."},
                    "view": {"type": "string", "enum": ["top", "front", "side", "iso"], "description": "Looks from there, default the camera as it is."},
                    "ids": {"type": "array", "items": {"type": "integer"}, "description": "Entities of the open document the picture frames."},
                    "focus": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                    "distance": {"type": "number", "exclusiveMinimum": 0},
                }),
                &[],
            )
        },
        true,
        screenshot
    ),
    live!(
        "camera_get",
        "view",
        "camera",
        "Read the viewport camera",
        "Where the camera of the viewport looks: its focus, the angles in degrees and the distance to the focus.",
        || object(json!({}), &[]),
        true,
        done!(camera_get)
    ),
    live!(
        "camera_set",
        "view",
        "set-camera",
        "Move the viewport camera",
        "Sets what is named of focus [x,y,z], yaw and pitch in degrees and the distance to the focus. \
         A pitch below zero looks down.",
        || {
            object(
                json!({
                    "focus": {"type": "array", "items": {"type": "number"}},
                    "yaw": {"type": "number"},
                    "pitch": {"type": "number"},
                    "distance": {"type": "number"},
                }),
                &[],
            )
        },
        true,
        done!(camera_set)
    ),
    live!(
        "camera_focus",
        "view",
        "focus",
        "Frame the selection",
        "Moves the camera so that the selection fills the viewport. With `ids` these entities are selected first.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "ids": {"type": "array", "items": {"type": "integer"}},
                }),
                &[],
            )
        },
        true,
        camera_focus
    ),
    live!(
        "selection_get",
        "view",
        "selection",
        "Read the selection",
        "The entities that are selected in the open document, the first one is the one the inspector shows.",
        || object(json!({}), &[]),
        true,
        done!(selection_get)
    ),
    live!(
        "selection_set",
        "view",
        "select",
        "Select entities",
        "Selects these entities, the first one is shown in the inspector. An empty list selects nothing.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "ids": {"type": "array", "items": {"type": "integer"}},
                }),
                &["ids"],
            )
        },
        true,
        done!(selection_set)
    ),
    live!(
        "workspace_set",
        "view",
        "workspace",
        "Switch the workspace",
        "Shows another workspace of the editor: scene, terraform, collider, lod, animation, data, ui, vfx, sprites or ai.",
        || object(json!({"workspace": {"type": "string"}}), &["workspace"]),
        true,
        done!(workspace_set)
    ),
    live!(
        "gizmo_set",
        "view",
        "gizmo",
        "Set the gizmo",
        "What the handles on the selection do: mode move, rotate or scale, whether they follow the \
         entity (`local`) or the world, and whether they snap.",
        || {
            object(
                json!({
                    "mode": {"type": "string", "enum": ["move", "rotate", "scale"]},
                    "local": {"type": "boolean"},
                    "snap": {"type": "boolean"},
                }),
                &[],
            )
        },
        true,
        done!(gizmo_set)
    ),
    live!(
        "overlay_set",
        "view",
        "overlay",
        "Set what the viewport shows",
        "What the viewport draws besides the scene: stream `cells`, `colliders`, detail levels \
         tinted (`lod`), playing `effects`, moving `paths`, the depth of field of the selected \
         camera (`dof`), fog and bloom of the sky (`sky_effects`) and the other maps `beside` \
         the open one (by name, replaces the list, only looked at). `hide` and `lock` keep \
         entities out of view or from being picked, `show` and `unlock` undo it, none of it is \
         saved. `hour`, `day` and `clock` set the time the sky shows at. Answers with all of it.",
        || {
            let ids = json!({"type": "array", "items": {"type": "integer"}});
            object(
                json!({
                    "cells": {"type": "boolean"},
                    "colliders": {"type": "boolean"},
                    "lod": {"type": "boolean"},
                    "effects": {"type": "boolean"},
                    "paths": {"type": "boolean"},
                    "dof": {"type": "boolean"},
                    "sky_effects": {"type": "boolean"},
                    "beside": {"type": "array", "items": {"type": "string"}},
                    "hide": ids, "show": ids, "lock": ids, "unlock": ids,
                    "hour": {"type": "number", "minimum": 0, "maximum": 24, "description": "Hour of the day the sky shows."},
                    "day": {"type": "integer", "minimum": 0, "description": "Day of the year, moves the moons."},
                    "clock": {"type": "boolean", "description": "Lets the time of the sky run."},
                }),
                &[],
            )
        },
        true,
        done!(overlay_set)
    ),
    live!(
        "panel_show",
        "view",
        "panel",
        "Show or hide a window",
        "Opens or closes a window of the editor: messages, settings, game_settings, output or build.",
        || {
            object(
                json!({
                    "panel": {"type": "string", "enum": PANELS},
                    "shown": {"type": "boolean", "description": "Default true."},
                    "search": {"type": "string", "description": "Settings only: shows the settings this finds, like the search field."},
                }),
                &["panel"],
            )
        },
        true,
        done!(panel_show)
    ),
    live!(
        "window_open_project",
        "view",
        "open-project",
        "Open another project in the window",
        "Opens another project in the window of the editor, as its menu does: unsaved changes are \
         asked about first, the project loads in the background behind a progress bar and takes \
         over the window once it is drawn. This editor and its connection end then. For a \
         connection that follows the project use project_switch instead.",
        || {
            object(
                json!({"path": {"type": "string", "description": "Folder of the project."}}),
                &["path"],
            )
        },
        false,
        done!(open_project)
    ),
    live!(
        "sound_preview",
        "view",
        "sound",
        "Play a sound in the editor",
        "Plays a sound file or a cue of the project for the person at the editor, by its path or the \
         name of the cue. Without a path, or with `stop`, what plays is stopped.",
        || {
            object(
                json!({
                    "path": {"type": "string"},
                    "stop": {"type": "boolean"},
                }),
                &[],
            )
        },
        true,
        done!(sound_preview)
    ),
    live!(
        "collider_generate",
        "project",
        "generate-collider",
        "Generate collision shapes",
        "Generates the shapes of a collider file again from its model and its rules. Give the `path` \
         of the file, doc_list with kind collider knows them, or a `model` to make its file. The \
         file is shown in the collider workspace for it.",
        of_file,
        false,
        collider_generate
    ),
    live!(
        "lod_generate",
        "project",
        "generate-lod",
        "Generate levels of detail",
        "Generates the geometry of a detail level file again from its model. Give the `path` of the \
         file, doc_list with kind lod knows them, or a `model` to make its file. The file is shown \
         in the lod workspace for it.",
        of_file,
        false,
        lod_generate
    ),
    live!(
        "impostor_bake",
        "project",
        "bake-impostor",
        "Bake an impostor",
        "Bakes the pictures that stand in for the model of a detail level file far away and adds \
         them as its last level. Give the `path` of the file or a `model` to make its file. The file \
         is shown in the lod workspace for it.",
        of_file,
        false,
        impostor_bake
    ),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

/// Runs the first part of an operation that goes on afterwards.
fn begun<T>(result: Result<T, OpError>, then: impl FnOnce(T) -> Outcome) -> Outcome {
    match result {
        Ok(value) => then(value),
        Err(error) => Outcome::Done(Err(error)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    target: Option<String>,
    max_size: Option<u32>,
    panel: Option<String>,
    view: Option<String>,
    #[serde(default)]
    ids: Vec<u64>,
    focus: Option<[f32; 3]>,
    distance: Option<f32>,
}

/// Frames a picture is put off by after the camera moved for it.
const SETTLE: u8 = 3;

/// Where the camera looks for a picture, from the arguments of a screenshot.
fn pose(ctx: &mut Ctx, args: &Shot) -> Result<Option<OrbitCamera>, OpError> {
    if args.view.is_none() && args.ids.is_empty() && args.focus.is_none() && args.distance.is_none()
    {
        return Ok(None);
    }
    if args.panel.is_some() || args.target.as_deref() == Some("window") && args.view.is_some() {
        return Err(OpError::invalid(
            "view, ids, focus and distance are for the viewport",
        ));
    }
    let mut orbit = orbit(ctx, |orbit| orbit.clone())?;
    if let Some(view) = &args.view {
        if orbit.flat {
            return Err(OpError::invalid("a map in 2d is only seen from the front"));
        }
        let (yaw, pitch) = match view.as_str() {
            "top" => (0.0, -89.9),
            "front" => (0.0, -5.0),
            "side" => (90.0, -5.0),
            "iso" => (45.0, -35.0),
            other => {
                return Err(OpError::invalid(format!(
                    "no view {other:?}, there is top, front, side and iso"
                )));
            }
        };
        (orbit.yaw, orbit.pitch) = (f32::to_radians(yaw), f32::to_radians(pitch));
    }
    if !args.ids.is_empty() {
        let ids = known(ctx.editor, &args.ids)?;
        let index = (ctx.world)
            .get_resource::<crate::preview::LiveIndex>()
            .map(|index| index.0.clone())
            .unwrap_or_default();
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for id in ids {
            let drawn =
                (index.get(&id).copied()).and_then(|live| super::entity::mesh_box(ctx.world, live));
            let (from, to) = drawn.unwrap_or_else(|| {
                let at: Vec3 = super::entity::world_of(ctx.editor.map(), id)
                    .unwrap_or_default()
                    .translation
                    .into();
                (at - Vec3::ONE, at + Vec3::ONE)
            });
            (low, high) = (low.min(from), high.max(to));
        }
        orbit.focus = (low + high) / 2.0;
        let reach = (high - low).length().max(1.0);
        orbit.distance = if orbit.flat { reach * 1.1 } else { reach * 1.2 };
    }
    if let Some(focus) = args.focus {
        orbit.focus = Vec3::from_array(focus);
    }
    if let Some(distance) = args.distance {
        orbit.distance = distance;
    }
    Ok(Some(orbit))
}

/// The window of its own a panel of [`PANELS`] is shown in.
fn panel_kind(panel: &str) -> Option<Kind> {
    Some(match panel {
        "messages" => Kind::Messages,
        "settings" => Kind::Settings,
        "game_settings" => Kind::GameSettings,
        "output" => Kind::Output,
        "build" => Kind::Build,
        "profiler" => Kind::Profiler,
        "history" => Kind::History,
        _ => return None,
    })
}

/// The part of the window the viewport takes, in pixels of the picture.
fn viewport_pixels(editor: &Editor, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    let rect = editor.viewport?;
    let scale = editor.viewport_scale.max(0.01);
    let left = ((rect.min.x * scale).floor().max(0.0) as u32).min(width);
    let top = ((rect.min.y * scale).floor().max(0.0) as u32).min(height);
    let right = ((rect.max.x * scale).ceil().max(0.0) as u32).min(width);
    let bottom = ((rect.max.y * scale).ceil().max(0.0) as u32).min(height);
    (right > left && bottom > top).then(|| (left, top, right - left, bottom - top))
}

fn screenshot(ctx: &mut Ctx, args: Value) -> Outcome {
    let start = (|| {
        let args: Shot = parse(args)?;
        let side = args.max_size.unwrap_or(SIDE).clamp(16, 8192);
        let posed = pose(ctx, &args)?;
        if let Some(panel) = &args.panel {
            let kind = panel_kind(panel).ok_or_else(|| {
                OpError::invalid(format!(
                    "no panel {panel:?}, there is: {}",
                    PANELS.join(", ")
                ))
            })?;
            return Ok((Some(kind), true, side, posed));
        }
        let whole = match args.target.as_deref() {
            None | Some("viewport") => false,
            Some("window") => true,
            Some(other) => {
                return Err(OpError::invalid(format!(
                    "no target {other:?}, there is viewport and window"
                )));
            }
        };
        if !whole && ctx.editor.viewport.is_none() {
            return Err(OpError::failed(
                "this workspace has no viewport, the target window shows it",
            ));
        }
        Ok((None, whole, side, posed))
    })();
    begun(start, |(panel, whole, side, posed)| {
        let taken: Arc<Mutex<Option<image::DynamicImage>>> = Arc::default();
        let failed = Arc::new(Mutex::new(false));
        let since = Instant::now();
        let mut asked = false;
        // the camera as it was, while it looks elsewhere for the picture
        let mut before: Option<OrbitCamera> = None;
        let mut settle = 0;
        let mut posed = posed;
        let mut shoot = move |ctx: &mut Ctx| {
            if !asked {
                // an editor that just started swaps its window for the one of the project
                let window = match panel {
                    None => {
                        let mut windows = ctx.world.query_filtered::<Entity, With<PrimaryWindow>>();
                        windows.iter(ctx.world).next()
                    }
                    Some(kind) => {
                        let mut windows = ctx.world.query::<(Entity, &Extra)>();
                        (windows.iter(ctx.world))
                            .find(|(_, extra)| extra.0 == kind)
                            .map(|(window, _)| window)
                    }
                };
                let Some(window) = window else {
                    let error = match panel {
                        None => "the editor has no window",
                        Some(_) => "that panel is not shown, view panel shows it",
                    };
                    return (since.elapsed() > WINDOW).then(|| Err(OpError::failed(error)));
                };
                let (slot, broken) = (taken.clone(), failed.clone());
                ctx.world.spawn(Screenshot::window(window)).observe(
                    move |shot: On<ScreenshotCaptured>| match shot.image.clone().try_into_dynamic()
                    {
                        Ok(picture) => *slot.lock().unwrap() = Some(picture),
                        Err(_) => *broken.lock().unwrap() = true,
                    },
                );
                asked = true;
                return None;
            }
            if *failed.lock().unwrap() {
                return Some(Err(OpError::failed(
                    "the picture of the window could not be read",
                )));
            }
            let Some(picture) = taken.lock().unwrap().take() else {
                return (since.elapsed() > PATIENCE).then(|| {
                    Err(OpError::failed(
                        "the window gave no picture, it may be hidden or minimized",
                    ))
                });
            };
            let mut picture = image::DynamicImage::ImageRgba8(picture.into_rgba8());
            if !whole {
                match viewport_pixels(ctx.editor, picture.width(), picture.height()) {
                    Some((x, y, width, height)) => picture = picture.crop_imm(x, y, width, height),
                    None => return Some(Err(OpError::failed("the viewport is not shown anymore"))),
                }
            }
            if picture.width().max(picture.height()) > side {
                picture = picture.resize(side, side, image::imageops::FilterType::Triangle);
            }
            let mut bytes = Vec::new();
            if let Err(error) =
                picture.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            {
                return Some(Err(OpError::failed(format!(
                    "the picture could not be written: {error}"
                ))));
            }
            let about = json!({
                "target": if whole { "window" } else { "viewport" },
                "width": picture.width(),
                "height": picture.height(),
            });
            let text = format!("{} × {} pixels", picture.width(), picture.height());
            Some(Ok(Reply {
                structured: about,
                text,
                images: vec![Png(bytes)],
            }))
        };
        Outcome::Pending(Box::new(move |ctx| {
            if let Some(wanted) = posed.take() {
                match orbit(ctx, |orbit| std::mem::replace(orbit, wanted)) {
                    Ok(old) => before = Some(old),
                    Err(error) => return Some(Err(error)),
                }
                settle = SETTLE;
            }
            if settle > 0 {
                settle -= 1;
                return None;
            }
            let result = shoot(ctx);
            if result.is_some()
                && let Some(old) = before.take()
            {
                let _ = orbit(ctx, |orbit| *orbit = old);
            }
            result
        }))
    })
}

fn orbit<T>(ctx: &mut Ctx, with: impl FnOnce(&mut OrbitCamera) -> T) -> Result<T, OpError> {
    let mut cameras = ctx
        .world
        .query_filtered::<&mut OrbitCamera, With<ViewportCamera>>();
    match cameras.iter_mut(ctx.world).next() {
        Some(mut orbit) => Ok(with(&mut orbit)),
        None => Err(OpError::failed("the editor has no viewport camera yet")),
    }
}

fn camera_value(orbit: &OrbitCamera) -> Value {
    let rotation = Quat::from_euler(EulerRot::YXZ, orbit.yaw, orbit.pitch, 0.0);
    let position = orbit.focus + rotation * Vec3::Z * orbit.distance;
    json!({
        "focus": orbit.focus.to_array(),
        "yaw": orbit.yaw.to_degrees(),
        "pitch": orbit.pitch.to_degrees(),
        "distance": orbit.distance,
        "position": position.to_array(),
        "flat": orbit.flat,
    })
}

fn camera_get(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    Ok(Reply::data(orbit(ctx, |orbit| camera_value(orbit))?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraSet {
    focus: Option<[f32; 3]>,
    yaw: Option<f32>,
    pitch: Option<f32>,
    distance: Option<f32>,
}

fn camera_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: CameraSet = parse(args)?;
    if args.distance.is_some_and(|distance| distance <= 0.0) {
        return Err(OpError::invalid("the distance is above zero"));
    }
    let about = orbit(ctx, |orbit| {
        if let Some(focus) = args.focus {
            orbit.focus = Vec3::from_array(focus);
        }
        // a flat camera looks straight at its map
        if !orbit.flat {
            if let Some(yaw) = args.yaw {
                orbit.yaw = yaw.to_radians();
            }
            if let Some(pitch) = args.pitch {
                orbit.pitch = pitch.clamp(-89.9, 89.9).to_radians();
            }
        }
        if let Some(distance) = args.distance {
            orbit.distance = distance;
        }
        camera_value(orbit)
    })?;
    Ok(Reply::data(about))
}

/// The entities with these ids in the open document.
fn known(editor: &Editor, ids: &[u64]) -> Result<Vec<EntityId>, OpError> {
    ids.iter()
        .map(|&id| match editor.entity(EntityId(id)) {
            Some(entity) => Ok(entity.id),
            None => Err(OpError::not_found(format!(
                "no entity {id} in the open document"
            ))),
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ids {
    doc: Option<String>,
    ids: Option<Vec<u64>>,
}

fn select(ctx: &mut Ctx, args: &Ids) -> Result<(), OpError> {
    if args.doc.is_some() || args.ids.is_some() {
        open_for_edit(ctx.editor, args.doc.as_deref())?;
    }
    if let Some(ids) = &args.ids {
        let ids = known(ctx.editor, ids)?;
        match ids.first().copied() {
            Some(main) => ctx.editor.select_all(ids, Some(main)),
            None => ctx.editor.select(None),
        }
    }
    Ok(())
}

fn selection_value(editor: &Editor) -> Value {
    let mut ids = editor.chosen();
    // the one the inspector shows comes first
    if let Some(main) = editor.selection
        && let Some(at) = ids.iter().position(|id| *id == main)
    {
        ids.swap(0, at);
    }
    let entities: Vec<Value> = (ids.iter().filter_map(|id| editor.entity(*id)))
        .map(|entity| json!({"id": entity.id, "name": entity.name}))
        .collect();
    json!({"doc": editor.map().name, "ids": ids, "entities": entities})
}

fn camera_focus(ctx: &mut Ctx, args: Value) -> Outcome {
    let start = (|| {
        let args: Ids = parse(args)?;
        select(ctx, &args)?;
        if ctx.editor.viewport.is_none() {
            return Err(OpError::failed("this workspace has no viewport"));
        }
        ctx.editor.focus_requested = true;
        Ok(())
    })();
    begun(start, |()| {
        let since = Instant::now();
        Outcome::Pending(Box::new(move |ctx| {
            if ctx.editor.focus_requested && since.elapsed() < Duration::from_secs(5) {
                return None;
            }
            Some(orbit(ctx, |orbit| camera_value(orbit)).map(Reply::data))
        }))
    })
}

fn selection_get(ctx: &mut Ctx, args: Value) -> OpResult {
    let Nothing {} = parse(args)?;
    Ok(Reply::data(selection_value(ctx.editor)))
}

fn selection_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Ids = parse(args)?;
    select(ctx, &args)?;
    Ok(Reply::data(selection_value(ctx.editor)))
}

fn workspace_named(name: &str) -> Result<Workspace, OpError> {
    let key = name.trim().to_lowercase();
    (Workspace::ALL
        .into_iter()
        .find(|workspace| workspace.label().to_lowercase() == key))
    .ok_or_else(|| {
        let known: Vec<String> = Workspace::ALL
            .iter()
            .map(|workspace| workspace.label().to_lowercase())
            .collect();
        OpError::invalid(format!(
            "no workspace {name:?}, there is: {}",
            known.join(", ")
        ))
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceSet {
    workspace: String,
}

fn workspace_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: WorkspaceSet = parse(args)?;
    let wanted = workspace_named(&args.workspace)?;
    ctx.editor.workspace = wanted;
    workspace::remember(&ctx.editor.project.root, wanted);
    Ok(Reply::data(
        json!({"workspace": wanted.label().to_lowercase()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlaySet {
    cells: Option<bool>,
    colliders: Option<bool>,
    lod: Option<bool>,
    effects: Option<bool>,
    paths: Option<bool>,
    dof: Option<bool>,
    sky_effects: Option<bool>,
    beside: Option<Vec<String>>,
    #[serde(default)]
    hide: Vec<u64>,
    #[serde(default)]
    show: Vec<u64>,
    #[serde(default)]
    lock: Vec<u64>,
    #[serde(default)]
    unlock: Vec<u64>,
    hour: Option<f32>,
    day: Option<u32>,
    clock: Option<bool>,
}

fn overlay_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OverlaySet = parse(args)?;
    let editor = &mut *ctx.editor;
    if let Some(names) = args.beside {
        let mut shown = std::collections::BTreeSet::new();
        for name in &names {
            let maps = &editor.project.maps;
            let Some(index) = maps.iter().position(|map| &map.name == name) else {
                return Err(OpError::invalid(format!("no map {name:?}")));
            };
            if !editor.fits_beside(index) {
                return Err(OpError::invalid(format!(
                    "{name:?} is the open map or of another kind"
                )));
            }
            shown.insert(index);
        }
        editor.shown_maps = shown;
    }
    let (hide, show) = (known(editor, &args.hide)?, known(editor, &args.show)?);
    let (lock, unlock) = (known(editor, &args.lock)?, known(editor, &args.unlock)?);
    editor.set_hidden(&hide, true);
    editor.set_hidden(&show, false);
    editor.set_locked(&lock, true);
    editor.set_locked(&unlock, false);
    for (wanted, flag) in [
        (args.cells, &mut editor.show_cells),
        (args.colliders, &mut editor.show_colliders),
        (args.lod, &mut editor.show_lod),
        (args.effects, &mut editor.show_effects),
        (args.paths, &mut editor.animate_paths),
        (args.dof, &mut editor.preview_dof),
        (args.sky_effects, &mut editor.sky_effects),
    ] {
        if let Some(wanted) = wanted {
            *flag = wanted;
        }
    }
    if let Some(hour) = args.hour {
        editor.sky_hour = hour.rem_euclid(24.0);
        editor.sky_playing = false;
    }
    if let Some(day) = args.day {
        editor.sky_day = day;
    }
    if let Some(clock) = args.clock {
        editor.sky_playing = clock;
    }
    let maps = &editor.project.maps;
    let beside: Vec<&str> = (editor.maps_beside().into_iter())
        .map(|index| maps[index].name.as_str())
        .collect();
    let sorted = |set: &std::collections::HashSet<EntityId>| {
        let mut ids: Vec<u64> = set.iter().map(|id| id.0).collect();
        ids.sort_unstable();
        ids
    };
    Ok(Reply::data(json!({
        "cells": editor.show_cells,
        "colliders": editor.show_colliders,
        "lod": editor.show_lod,
        "effects": editor.show_effects,
        "paths": editor.animate_paths,
        "dof": editor.preview_dof,
        "sky_effects": editor.sky_effects,
        "beside": beside,
        "hidden": sorted(&editor.outline.hidden),
        "locked": sorted(&editor.outline.locked),
        "hour": editor.sky_hour,
        "day": editor.sky_day,
        "clock": editor.sky_playing,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GizmoSet {
    mode: Option<String>,
    local: Option<bool>,
    snap: Option<bool>,
}

fn gizmo_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: GizmoSet = parse(args)?;
    let mode = match args.mode.as_deref() {
        None => None,
        Some("move") => Some(TransformGizmoMode::Translate),
        Some("rotate") => Some(TransformGizmoMode::Rotate),
        Some("scale") => Some(TransformGizmoMode::Scale),
        Some(other) => {
            return Err(OpError::invalid(format!(
                "no mode {other:?}, there is move, rotate and scale"
            )));
        }
    };
    let settings = ctx.editor.settings.clone();
    let Some(mut gizmo) = ctx.world.get_resource_mut::<TransformGizmoSettings>() else {
        return Err(OpError::failed("the editor has no gizmo"));
    };
    if let Some(mode) = mode {
        gizmo.mode = mode;
    }
    if let Some(local) = args.local {
        gizmo.space = match local {
            true => TransformGizmoSpace::Local,
            false => TransformGizmoSpace::World,
        };
    }
    if let Some(snap) = args.snap {
        crate::ui::set_snap(&mut gizmo, &settings, snap);
    }
    let mode = match gizmo.mode {
        TransformGizmoMode::Translate => "move",
        TransformGizmoMode::Rotate => "rotate",
        TransformGizmoMode::Scale => "scale",
    };
    Ok(Reply::data(
        json!({"mode": mode, "local": gizmo.space == TransformGizmoSpace::Local}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelShow {
    panel: String,
    shown: Option<bool>,
    search: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenProject {
    path: std::path::PathBuf,
}

fn open_project(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OpenProject = parse(args)?;
    let path = std::path::absolute(&args.path)
        .map_err(|error| OpError::invalid(format!("{}: {error}", args.path.display())))?;
    if !crate::project::Project::is_project(&path) {
        return Err(OpError::invalid(format!(
            "{} is not a project",
            path.display()
        )));
    }
    if path == ctx.editor.project.root {
        return Err(OpError::invalid("that project is open already"));
    }
    ctx.editor.leave = Some(crate::state::Leave::Open(path.clone()));
    Ok(Reply::said(
        format!(
            "opening {}, the window changes once it is loaded",
            path.display()
        ),
        json!({"path": path}),
    ))
}

fn panel_show(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: PanelShow = parse(args)?;
    let shown = args.shown.unwrap_or(true);
    let editor = &mut *ctx.editor;
    let flag = match args.panel.as_str() {
        "messages" => &mut editor.show_messages,
        "settings" => &mut editor.show_settings,
        "game_settings" => &mut editor.show_game_settings,
        "output" => &mut editor.show_output,
        "build" => &mut editor.show_build,
        "profiler" => &mut editor.show_profiler,
        "history" => &mut editor.show_history,
        other => {
            return Err(OpError::invalid(format!(
                "no panel {other:?}, there is: {}",
                PANELS.join(", ")
            )));
        }
    };
    *flag = shown;
    if let Some(search) = args.search {
        editor.settings_view.query = search;
        editor.settings_view.category = None;
    }
    Ok(Reply::data(json!({"panel": args.panel, "shown": shown})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SoundPreview {
    path: Option<String>,
    stop: Option<bool>,
}

fn sound_preview(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: SoundPreview = parse(args)?;
    let editor = &mut *ctx.editor;
    let playing = editor.sound.playing().map(str::to_owned);
    let Some(path) = args.path.filter(|_| args.stop != Some(true)) else {
        // asking for what plays again stops it
        if let Some(playing) = &playing {
            editor.sound.toggle_file(playing);
        }
        return Ok(Reply::data(json!({"playing": null, "stopped": playing})));
    };
    if playing.as_deref() == Some(path.as_str()) {
        return Ok(Reply::data(json!({"playing": path})));
    }
    let cue = (editor.project.cues.iter())
        .find(|cue| cue.name == path || cue.path.0 == path)
        .map(|cue| (cue.path.0.clone(), cue.def.clone()));
    match cue {
        Some((cue, def)) => {
            editor.sound.toggle_cue(&cue, &def);
            Ok(Reply::data(json!({"playing": cue, "kind": "cue"})))
        }
        None if crate::project::is_sound(&path) && editor.project.root.join(&path).is_file() => {
            editor.sound.toggle_file(&path);
            Ok(Reply::data(json!({"playing": path, "kind": "sound"})))
        }
        None => Err(OpError::not_found(format!(
            "no sound file and no cue {path:?}"
        ))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfFile {
    path: Option<String>,
    model: Option<String>,
    scene: Option<u32>,
}

fn of_file() -> Value {
    object(
        json!({
            "path": {"type": "string", "description": "The file, when there is one already."},
            "model": {"type": "string", "description": "Path of a model, its file is made when it has none."},
            "scene": {"type": "integer", "description": "Which scene of the model, default 0."},
        }),
        &[],
    )
}

/// The model a new file is for.
fn model_of(editor: &Editor, args: &OfFile) -> Result<AssetRef, OpError> {
    let Some(model) = &args.model else {
        return Err(OpError::invalid(
            "give the path of the file or the model it is for",
        ));
    };
    if !crate::project::is_model(model) || !editor.project.root.join(model).is_file() {
        return Err(OpError::not_found(format!(
            "no model {model:?} in the project"
        )));
    }
    Ok(AssetRef::new(model))
}

/// Waits for `ready`, gives `ask` its turn and waits until `busy` is over.
fn staged(
    what: &'static str,
    ready: fn(&Editor) -> Result<bool, OpError>,
    ask: fn(&mut Editor),
    busy: fn(&Editor) -> bool,
    answer: fn(&Editor) -> OpResult,
) -> Outcome {
    let since = Instant::now();
    let mut asked = false;
    Outcome::Pending(Box::new(move |ctx| {
        if !asked {
            match ready(ctx.editor) {
                Ok(true) => {
                    ask(ctx.editor);
                    asked = true;
                }
                Ok(false) if since.elapsed() > PATIENCE => {
                    return Some(Err(OpError::failed(format!(
                        "the model of the {what} did not load in time"
                    ))));
                }
                Ok(false) => {}
                Err(error) => return Some(Err(error)),
            }
            return None;
        }
        match busy(ctx.editor) {
            true => None,
            false => Some(answer(ctx.editor)),
        }
    }))
}

fn collider_generate(ctx: &mut Ctx, args: Value) -> Outcome {
    let start = (|| {
        let args: OfFile = parse(args)?;
        let editor = &mut *ctx.editor;
        let index = match &args.path {
            Some(path) => {
                let found = editor
                    .project
                    .colliders
                    .iter()
                    .position(|doc| doc.path.0 == *path);
                found.ok_or_else(|| OpError::not_found(format!("no collider file {path:?}")))?
            }
            None => {
                let model = model_of(editor, &args)?;
                let path = ColliderAssetDef::path_for(&model);
                editor
                    .project
                    .collider(&path, &model, args.scene.unwrap_or(0))
            }
        };
        ctx.editor.show_collider(index);
        ctx.editor.workspace = Workspace::Collider;
        Ok(())
    })();
    begun(start, |()| {
        staged(
            "collider",
            |editor| match editor.collider.load_failed {
                true => Err(OpError::failed(
                    "the model of the collider could not be loaded",
                )),
                false => Ok(editor.collider.loaded() && !editor.collider.baking()),
            },
            |editor| editor.bake_collider(),
            |editor| {
                editor.collider.bake_requested
                    || editor.collider.baking()
                    || editor.collider_doc().is_some_and(|doc| doc.stale.is_some())
            },
            |editor| match editor.collider_doc() {
                Some(doc) => Ok(Reply::said(
                    format!("generated {} shapes for {}", doc.wires.len(), doc.path.0),
                    json!({"path": doc.path.0, "shapes": doc.wires.len()}),
                )),
                None => Err(OpError::failed("the collider file was closed meanwhile")),
            },
        )
    })
}

fn open_lod(ctx: &mut Ctx, args: Value) -> Result<(), OpError> {
    let args: OfFile = parse(args)?;
    let editor = &mut *ctx.editor;
    let index = match &args.path {
        Some(path) => {
            let found = editor
                .project
                .lods
                .iter()
                .position(|doc| doc.path.0 == *path);
            found.ok_or_else(|| OpError::not_found(format!("no detail level file {path:?}")))?
        }
        None => {
            let model = model_of(editor, &args)?;
            let path = LodAssetDef::path_for(&model);
            editor.project.lod(&path, &model, args.scene.unwrap_or(0))
        }
    };
    ctx.editor.show_lod_doc(index);
    ctx.editor.workspace = Workspace::Lod;
    Ok(())
}

fn lod_ready(editor: &Editor) -> Result<bool, OpError> {
    match editor.lod.load_failed {
        true => Err(OpError::failed(
            "the model of the detail levels could not be loaded",
        )),
        false => Ok(editor.lod.loaded() && !editor.lod.generating() && !editor.lod.impostor_baking),
    }
}

fn lod_generate(ctx: &mut Ctx, args: Value) -> Outcome {
    begun(open_lod(ctx, args), |()| {
        staged(
            "detail levels",
            lod_ready,
            |editor| editor.lod.generate_requested = true,
            |editor| {
                editor.lod.generate_requested
                    || editor.lod.generating()
                    || editor.lod_doc().is_some_and(|doc| doc.stale.is_some())
            },
            |editor| match editor.lod_doc() {
                Some(doc) => Ok(Reply::said(
                    format!("generated the detail levels of {}", doc.path.0),
                    json!({"path": doc.path.0, "levels": doc.def.levels.len()}),
                )),
                None => Err(OpError::failed(
                    "the detail level file was closed meanwhile",
                )),
            },
        )
    })
}

fn impostor_bake(ctx: &mut Ctx, args: Value) -> Outcome {
    begun(open_lod(ctx, args), |()| {
        staged(
            "detail levels",
            lod_ready,
            |editor| {
                editor.lod.impostor_requested = true;
                editor.lod.impostor_error = None;
            },
            |editor| editor.lod.impostor_requested || crate::impostor::busy(editor),
            |editor| match (&editor.lod.impostor_error, editor.lod_doc()) {
                (Some(error), _) => Err(OpError::failed(error.clone())),
                (None, Some(doc)) => Ok(Reply::said(
                    format!("baked the impostor of {}", doc.path.0),
                    json!({"path": doc.path.0, "levels": doc.def.levels.len()}),
                )),
                (None, None) => Err(OpError::failed(
                    "the detail level file was closed meanwhile",
                )),
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::{editor, run};

    #[test]
    fn nothing_of_it_runs_without_a_window() {
        let (mut editor, root) = editor("live");
        for spec in OPS {
            assert!(spec.live_only, "{}", spec.name);
            let error = run(&mut editor, spec.name, json!({})).err().unwrap();
            assert_eq!(error.code, OpError::LIVE_ONLY, "{}", spec.name);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_workspace_is_found_by_its_name() {
        assert!(workspace_named("LOD") == Ok(Workspace::Lod));
        assert!(workspace_named(" scene ") == Ok(Workspace::Scene));
        assert!(workspace_named("kitchen").is_err());
    }
}
