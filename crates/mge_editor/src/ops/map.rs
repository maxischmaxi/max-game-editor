//! Prefabs in a map, what a map is set to, its terrain and its tiles.

use bevy::math::Vec3Swizzles;
use std::path::PathBuf;

use bevy::math::{IVec2, Vec2, Vec3};
use mge_format::{
    BodyLight, CloudPreset, CloudsDef, ComponentDef, EntityId, GroundCoverDef, MapKind,
    NavSettingsDef, SeaDef, SkyDef, SkyPreset, TerrainDef, TerrainLayerDef,
};
use mge_runtime::terrain::{
    brush::{self, Brush, BrushEdit},
    noise::Rng,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Ctx, OpError, OpResult, OpSpec, Reply, doc_edit, doc_property, done, object, open_for_edit,
    parse, patched,
};
use crate::{
    history::Edit,
    state::Editor,
    terraform::{Heightmap, apply_heightmap, to_heightmap},
};

/// Seconds of a stroke one step of a brush stands for, as in the viewport.
const BRUSH_STEP: f32 = 1.0 / 30.0;
/// Most steps of a brush one call takes.
const MOST_STEPS: usize = 20_000;
/// Most tiles one call paints.
const MOST_CELLS: usize = 100_000;

const fn op(
    name: &'static str,
    group: &'static str,
    verb: &'static str,
    title: &'static str,
    description: &'static str,
    input_schema: fn() -> Value,
    destructive: bool,
    run: fn(&mut Ctx, Value) -> super::Outcome,
) -> OpSpec {
    OpSpec {
        name,
        group,
        verb,
        title,
        description,
        input_schema,
        live_only: false,
        read_only: false,
        destructive,
        run,
    }
}

pub const OPS: &[OpSpec] = &[
    op(
        "prefab_place",
        "prefab",
        "place",
        "Place a prefab",
        "Adds an instance of a prefab to a map or to another prefab. Answers with the id of \
         the new entity.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "prefab": {"type": "string", "description": "Name of the prefab."},
                    "name": {"type": "string", "description": "Name of the entity, default: the name of the prefab."},
                    "parent": {"type": ["integer", "null"], "description": "Id of the entity it hangs under."},
                    "translation": {
                        "type": "array",
                        "items": {"type": "number"},
                        "minItems": 3,
                        "maxItems": 3,
                        "description": "Where it stands, x,y,z.",
                    },
                }),
                &["prefab"],
            )
        },
        false,
        done!(prefab_place),
    ),
    op(
        "prefab_make",
        "prefab",
        "make",
        "Turn an entity into a prefab",
        "Moves an entity with everything below it into a new prefab and leaves an instance \
         of it in its place.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer", "description": "Id of the entity."},
                }),
                &["id"],
            )
        },
        false,
        done!(prefab_make),
    ),
    op(
        "map_create",
        "map",
        "create",
        "Create a map",
        "Adds a map to the project. The same as doc_create with kind map.",
        || {
            object(
                json!({
                    "name": {"type": "string", "description": "Name of the map, default: map_N."},
                    "map_kind": {"type": "string", "enum": ["D3", "D2"], "description": "Default: D3."},
                }),
                &[],
            )
        },
        false,
        done!(map_create),
    ),
    op(
        "map_delete",
        "map",
        "delete",
        "Delete a map",
        "Deletes a map with its file. The last map of a project stays.",
        || {
            object(
                json!({"name": {"type": "string", "description": "Name of the map."}}),
                &["name"],
            )
        },
        true,
        done!(map_delete),
    ),
    op(
        "map_settings_set",
        "map",
        "set",
        "Change the settings of a map",
        "Changes the settings, the sea, the navigation settings or the sky of a map. Each \
         argument is a json merge patch on what doc_get shows under that name, so only what \
         it names changes. null for sea or sky takes them away, a patch on a missing sea or \
         sky starts from the default one. sky_preset and clouds_preset start the sky or its \
         clouds from a ready made one, the sky patch then changes that. One step of undo.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "settings": {"type": "object", "description": "clear_color, ambient_color, ambient_brightness, gravity, streaming, origin_distance, look (auto_exposure, grading, volumetric_fog; maps in 3d only)."},
                    "sea": {"type": ["object", "null"], "description": "The sea, null removes it."},
                    "nav": {"type": "object", "description": "How the navigation mesh is baked."},
                    "sky": {"type": ["object", "null"], "description": "The sky, null removes it. Maps in 3d only."},
                    "sky_preset": {"type": "string", "enum": sky_presets(), "description": "A ready made sky to start from, placed lights stay linked."},
                    "clouds_preset": {"type": "string", "enum": cloud_presets(), "description": "Ready made clouds, clear takes them away."},
                }),
                &[],
            )
        },
        false,
        done!(map_settings_set),
    ),
    op(
        "terrain_create",
        "terrain",
        "create",
        "Give a map a terrain",
        "Adds a flat terrain of four tiles around the origin to a map in 3d that has none.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "tile_size": {"type": "number", "description": "Edge of a tile in world units, default 64."},
                    "cells": {"type": "integer", "description": "Cells along one edge of a tile, default 64."},
                }),
                &[],
            )
        },
        false,
        done!(terrain_create),
    ),
    op(
        "terrain_remove",
        "terrain",
        "remove",
        "Take the terrain away",
        "Removes the terrain of a map with its tiles. Undo brings it back.",
        || object(json!({"doc": doc_property()}), &[]),
        true,
        done!(terrain_remove),
    ),
    op(
        "terrain_layer",
        "terrain",
        "layer",
        "Add, change or remove a material layer",
        "The layers the terrain is painted with. add appends one, update changes the one at \
         index, remove takes it away together with what was painted with it.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "action": {"type": "string", "enum": ["add", "update", "remove"]},
                    "index": {"type": "integer", "description": "Place of the layer, for update and remove."},
                    "name": {"type": "string"},
                    "material": {"type": ["string", "null"], "description": "Path of a material file, as doc_list shows it."},
                    "size": {"type": "number", "description": "World units one repeat of the textures covers."},
                }),
                &["action"],
            )
        },
        false,
        done!(terrain_layer),
    ),
    op(
        "terrain_scatter",
        "terrain",
        "scatter",
        "Add, change or remove an object kind",
        "The objects terrain_edit with the scatter tool strews over the terrain, rocks, trees \
         and bushes, each a prefab or a model. They are part of the terrain and light to draw; \
         entity_scatter places entities instead. add appends a kind, update changes the one at \
         index, remove takes it away with all objects of it.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "action": {"type": "string", "enum": ["add", "update", "remove"]},
                    "index": {"type": "integer", "description": "Place of the kind, for update and remove."},
                    "name": {"type": "string"},
                    "source": {"type": "string", "description": "Path of a prefab or model."},
                    "scale": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "Smallest and largest scale."},
                    "random_yaw": {"type": "boolean"},
                    "align": {"type": "number", "description": "0 keeps them upright, 1 tilts them onto the slope."},
                    "cull_distance": {"type": "number", "description": "Not drawn further away, 0 draws them always."},
                    "sway": {"type": "number", "description": "How much the wind moves them, 0 leaves them stiff."},
                }),
                &["action"],
            )
        },
        false,
        done!(terrain_scatter),
    ),
    op(
        "terrain_cover",
        "terrain",
        "cover",
        "Add, change or remove ground cover",
        "Grass, flowers or stones that grow by themselves where a layer is painted, near the \
         camera, nothing of it is stored. Without a model it grows as blades of grass coloured \
         from base_color at the foot to tip_color at the tip. add appends one, update changes \
         the one at index, remove takes it away.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "action": {"type": "string", "enum": ["add", "update", "remove"]},
                    "index": {"type": "integer", "description": "Place of the cover, for update and remove."},
                    "name": {"type": "string"},
                    "layer": {"type": "integer", "description": "Index of the layer it grows on."},
                    "density": {"type": "number", "description": "Blades or objects per square unit where the layer is fully painted, up to 200."},
                    "min_weight": {"type": "number", "description": "How thickly the layer has to be painted for it to grow, 0 to 1."},
                    "height": {"type": "number", "description": "Height of a blade."},
                    "width": {"type": "number", "description": "Width of a blade at its foot."},
                    "size_spread": {"type": "number", "description": "How much sizes differ, 0 to 0.9."},
                    "base_color": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Linear RGB at the foot of a blade."},
                    "tip_color": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Linear RGB at the tip of a blade."},
                    "color_spread": {"type": "number", "description": "How much blades differ in color, 0 to 1."},
                    "model": {"type": ["string", "null"], "description": "Path of a model grown instead of blades, as doc_list shows it. null for blades."},
                    "distance": {"type": "number", "description": "How far from the camera it grows, up to 300."},
                    "sway": {"type": "number", "description": "How much the wind moves it, 0 for not at all."},
                    "max_slope": {"type": "number", "description": "Degrees, steeper ground stays bare."},
                }),
                &["action"],
            )
        },
        false,
        done!(terrain_cover),
    ),
    op(
        "terrain_edit",
        "terrain",
        "edit",
        "Work on the terrain with a brush",
        "Holds a brush on each of the points in turn, as a stroke in the viewport would. \
         One step of undo. raise and lower move the surface by about strength * seconds * \
         30 units in the middle of the brush, flatten pulls it to height, smooth, noise and \
         erode shape it, paint and erase work on a material layer, hole cuts cells out and \
         fill closes them, ramp blends a straight slope from the first point to the second \
         (points as x,y,z there), scatter places objects of a kind of terrain_scatter about \
         the points, density many per 100 square units, unscatter takes them away again. Raising, flattening, noise and ramps grow the terrain \
         where there is none yet.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "tool": {
                        "type": "string",
                        "enum": ["raise", "lower", "smooth", "flatten", "noise", "erode", "paint", "erase", "hole", "fill", "ramp", "scatter", "unscatter"],
                    },
                    "points": {
                        "type": "array",
                        "minItems": 1,
                        "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 3},
                        "description": "Centers of the brush as [x, z], for a ramp two points as [x, y, z].",
                    },
                    "radius": {"type": "number", "description": "Default 8."},
                    "strength": {"type": "number", "description": "0 to 1, default 0.5."},
                    "hardness": {"type": "number", "description": "Part of the radius with full strength, default 0.3."},
                    "seconds": {"type": "number", "description": "How long the brush stays on each point, default 1."},
                    "height": {"type": "number", "description": "For flatten."},
                    "layer": {"type": "integer", "description": "For paint and erase: place of the layer."},
                    "scale": {"type": "number", "description": "For noise: size of its features, default 16."},
                    "seed": {"type": "integer", "description": "For noise."},
                    "talus": {"type": "number", "description": "For erode: slopes steeper than this slide, in radians, default 0.6."},
                    "kind": {"type": "integer", "description": "For scatter and unscatter: place of the object kind, unscatter without it takes all."},
                    "density": {"type": "number", "description": "For scatter: objects per 100 square units, default 4."},
                }),
                &["tool", "points"],
            )
        },
        false,
        done!(terrain_edit),
    ),
    op(
        "heightmap_import",
        "terrain",
        "import",
        "Read the heights from a picture",
        "Stretches a heightmap (png, r16 or raw) over the tiles the terrain has. Black \
         becomes the height low, white the height high. One step of undo.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "path": {"type": "string", "description": "The file, absolute or from the project folder."},
                    "low": {"type": "number", "description": "Default 0."},
                    "high": {"type": "number", "description": "Default 100."},
                }),
                &["path"],
            )
        },
        false,
        done!(heightmap_import),
    ),
    OpSpec {
        read_only: false,
        ..op(
            "heightmap_export",
            "terrain",
            "export",
            "Write the heights as a picture",
            "Writes the heights of the terrain as a heightmap (png, r16 or raw by the \
             ending, png without one) and answers with the heights black and white stand \
             for. The path lies in the project, a file there is overwritten.",
            || {
                object(
                    json!({
                        "doc": doc_property(),
                        "path": {"type": "string", "description": "The file, absolute or from the project folder."},
                    }),
                    &["path"],
                )
            },
            false,
            done!(heightmap_export),
        )
    },
    OpSpec {
        read_only: true,
        ..op(
            "terrain_sample",
            "terrain",
            "sample",
            "Heights and layers at points",
            "Height, normal, slope in degrees, whether it is a hole and how much each layer \
             is painted, at points [x, z] of the terrain. With `ray` [ox, oy, oz, dx, dy, dz] \
             it answers where that ray hits the ground instead. Use it to put things on the \
             ground: y of a point is its height.",
            || {
                object(
                    json!({
                        "doc": doc_property(),
                        "points": {
                            "type": "array",
                            "maxItems": 10000,
                            "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
                            "description": "Each as [x, z].",
                        },
                        "ray": {
                            "type": "array",
                            "items": {"type": "number"},
                            "minItems": 6,
                            "maxItems": 6,
                            "description": "Origin and direction: [ox, oy, oz, dx, dy, dz].",
                        },
                        "distance": {"type": "number", "description": "How far the ray looks, default 10000."},
                    }),
                    &[],
                )
            },
            false,
            done!(terrain_sample),
        )
    },
    op(
        "tiles_paint",
        "tiles",
        "paint",
        "Set tiles of a tilemap layer",
        "Sets cells of the tilemap layer an entity carries. One step of undo. Tile 65535 \
         clears a cell. With autotile the cells take the tiles of that autotile set of the \
         layer, chosen by their neighbours, and the tile numbers given are not used.",
        || {
            object(
                json!({
                    "doc": doc_property(),
                    "id": {"type": "integer", "description": "Id of the entity with the tilemap layer."},
                    "cells": {
                        "type": "array",
                        "minItems": 1,
                        "items": {"type": "array", "items": {"type": "integer"}, "minItems": 3, "maxItems": 3},
                        "description": "Each as [x, y, tile].",
                    },
                    "rect": {
                        "type": "array",
                        "items": {"type": "integer"},
                        "minItems": 5,
                        "maxItems": 5,
                        "description": "Fills a rectangle: [x, y, width, height, tile].",
                    },
                    "fill": {
                        "type": "array",
                        "items": {"type": "integer"},
                        "minItems": 3,
                        "maxItems": 3,
                        "description": "Fills the area of one tile joined to a cell: [x, y, tile]. Open space is only filled when walls close it in.",
                    },
                    "autotile": {"type": "integer", "minimum": 0, "description": "Index of an autotile set of the layer."},
                }),
                &["id"],
            )
        },
        false,
        done!(tiles_paint),
    ),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    doc: Option<String>,
    prefab: String,
    name: Option<String>,
    parent: Option<u64>,
    translation: Option<[f32; 3]>,
}

fn prefab_place(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Place = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = open_for_edit(editor, args.doc.as_deref())?;
    let prefab = editor
        .project
        .prefabs
        .iter()
        .find(|prefab| prefab.name == args.prefab);
    let Some(prefab) = prefab else {
        return Err(OpError::not_found(format!(
            "there is no prefab called {}",
            args.prefab
        )));
    };
    if doc == format!("prefab:{}", args.prefab) {
        return Err(OpError::invalid("a prefab cannot hold itself"));
    }
    let instance = ComponentDef::PrefabInstance(mge_format::PrefabInstanceDef {
        prefab: prefab.path.clone(),
        overrides: Vec::new(),
    });
    let parent = args.parent.map(EntityId);
    if let Some(parent) = parent
        && editor.entity(parent).is_none()
    {
        return Err(OpError::not_found(format!(
            "{doc} has no entity {}",
            parent.0
        )));
    }
    let name = args.name.unwrap_or_else(|| args.prefab.clone());
    let id = ctx.grouped(|editor| {
        let id = editor.add_entity(&name, parent, vec![instance]);
        if let Some(translation) = args.translation
            && let Some(mut entity) = editor.entity(id).cloned()
        {
            entity.transform.translation = Vec3::from(translation);
            editor.set_entity(entity, false);
        }
        id
    });
    Ok(Reply::said(
        format!("placed {} in {doc} as entity {}", args.prefab, id.0),
        json!({"doc": doc, "id": id.0}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneEntity {
    doc: Option<String>,
    id: u64,
}

fn prefab_make(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OneEntity = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = open_for_edit(editor, args.doc.as_deref())?;
    let id = EntityId(args.id);
    if editor.entity(id).is_none() {
        return Err(OpError::not_found(format!("{doc} has no entity {}", id.0)));
    }
    let before = editor.project.prefabs.len();
    doc_edit::reported(editor, |editor| editor.make_prefab(id))?;
    if editor.project.prefabs.len() == before {
        return Err(OpError::failed("no prefab was made"));
    }
    let prefab = editor
        .project
        .prefabs
        .last()
        .map(|prefab| prefab.name.clone())
        .unwrap_or_default();
    Ok(Reply::said(
        format!("made prefab {prefab} from entity {} of {doc}", id.0),
        json!({"doc": doc, "prefab": prefab, "instance": editor.selection.map(|id| id.0)}),
    ))
}

fn map_create(ctx: &mut Ctx, args: Value) -> OpResult {
    let mut args = match args {
        Value::Object(fields) => fields,
        Value::Null => serde_json::Map::new(),
        _ => return Err(OpError::invalid("the arguments are an object")),
    };
    if args
        .keys()
        .any(|key| !matches!(key.as_str(), "name" | "map_kind"))
    {
        return Err(OpError::invalid("a map takes a name and a map_kind"));
    }
    args.insert("kind".to_owned(), json!("map"));
    doc_edit::create(ctx, Value::Object(args))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
}

fn map_delete(ctx: &mut Ctx, args: Value) -> OpResult {
    let Named { name } = parse(args)?;
    doc_edit::delete(ctx, json!({"kind": "map", "name": name}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MapSet {
    doc: Option<String>,
    settings: Option<Value>,
    // null takes it away, so "not given" and null have to stay apart
    #[serde(default, deserialize_with = "given")]
    sea: Option<Value>,
    nav: Option<Value>,
    #[serde(default, deserialize_with = "given")]
    sky: Option<Value>,
    sky_preset: Option<String>,
    clouds_preset: Option<String>,
}

/// A name in snake case, as presets are given.
fn snake(name: &str) -> String {
    name.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("_")
}

fn sky_presets() -> Vec<String> {
    SkyPreset::ALL
        .iter()
        .map(|preset| snake(preset.name()))
        .collect()
}

fn cloud_presets() -> Vec<String> {
    CloudPreset::ALL
        .iter()
        .map(|preset| snake(preset.name()))
        .collect()
}

/// Keeps a null that was written apart from a field that was left out.
fn given<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

fn map_settings_set(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: MapSet = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = open_for_edit(editor, args.doc.as_deref())?;
    let skyward = args.sky.is_some() || args.sky_preset.is_some() || args.clouds_preset.is_some();
    if args.settings.is_none() && args.sea.is_none() && args.nav.is_none() && !skyward {
        return Err(OpError::invalid("name settings, sea, nav or sky"));
    }
    // everything is checked before anything changes
    let def = &editor.map().def;
    let settings = match &args.settings {
        Some(patch) => Some(patched(&def.settings, patch, "the settings")?),
        None => None,
    };
    let sea: Option<Option<SeaDef>> = match &args.sea {
        Some(Value::Null) => Some(None),
        Some(patch) => {
            let base = def.sea.clone().unwrap_or_default();
            Some(Some(patched(&base, patch, "the sea")?))
        }
        None => None,
    };
    let nav: Option<NavSettingsDef> = match &args.nav {
        Some(patch) => Some(patched(&def.nav, patch, "the navigation settings")?),
        None => None,
    };
    let sky_preset = match &args.sky_preset {
        Some(name) => Some(
            (SkyPreset::ALL
                .into_iter()
                .find(|preset| snake(preset.name()) == *name))
            .ok_or_else(|| OpError::invalid(format!("there is no sky preset {name}")))?,
        ),
        None => None,
    };
    let clouds_preset = match &args.clouds_preset {
        Some(name) => Some(
            (CloudPreset::ALL
                .into_iter()
                .find(|preset| snake(preset.name()) == *name))
            .ok_or_else(|| OpError::invalid(format!("there are no clouds {name}")))?,
        ),
        None => None,
    };
    let sky: Option<Option<SkyDef>> = match &args.sky {
        Some(Value::Null) if sky_preset.is_some() || clouds_preset.is_some() => {
            return Err(OpError::invalid("a sky of null takes no preset"));
        }
        Some(Value::Null) => Some(None),
        patch if skyward => {
            if !editor.sky_allowed() {
                return Err(OpError::invalid("only a map in 3d has a sky"));
            }
            let before = editor.sky().cloned();
            let mut base = match sky_preset {
                Some(preset) => {
                    let mut sky = SkyDef::preset(preset);
                    // placed lights stay with the bodies they belonged to
                    let old = before.iter().flat_map(|before| &before.bodies);
                    for (body, old) in sky.bodies.iter_mut().zip(old) {
                        if body.kind() == old.kind()
                            && matches!(old.light, BodyLight::Linked { .. })
                        {
                            body.light = old.light;
                        }
                    }
                    sky
                }
                None => before.unwrap_or_default(),
            };
            if let Some(preset) = clouds_preset {
                base.clouds = (preset != CloudPreset::Clear).then(|| CloudsDef::preset(preset));
            }
            Some(Some(match patch {
                Some(patch) => patched(&base, patch, "the sky")?,
                None => base,
            }))
        }
        _ => None,
    };
    let mut changed = Vec::new();
    ctx.grouped(|editor| {
        let revision = |editor: &Editor| editor.map().revision();
        let mut step =
            |editor: &mut Editor, what: &'static str, run: &mut dyn FnMut(&mut Editor)| {
                let before = revision(editor);
                run(editor);
                if revision(editor) != before {
                    changed.push(what);
                }
            };
        if let Some(settings) = settings {
            step(editor, "settings", &mut |editor| {
                editor.set_settings(settings)
            });
        }
        if let Some(sea) = sea {
            let mut sea = Some(sea);
            step(editor, "sea", &mut |editor| {
                editor.set_sea(sea.take().flatten(), false)
            });
        }
        if let Some(nav) = nav {
            let mut nav = Some(nav);
            step(editor, "nav", &mut |editor| {
                if let Some(nav) = nav.take() {
                    editor.set_nav(nav);
                }
            });
        }
        if let Some(sky) = sky {
            let mut sky = Some(sky);
            step(editor, "sky", &mut |editor| match sky.take().flatten() {
                // a new sky takes over a sun that is already placed
                Some(sky) if editor.sky().is_none() => editor.create_sky(sky),
                after => editor.set_sky(after, false),
            });
        }
    });
    let text = match changed.is_empty() {
        true => format!("{doc} already was like that"),
        false => format!("changed {} of {doc}", changed.join(", ")),
    };
    Ok(Reply::said(text, json!({"doc": doc, "changed": changed})))
}

/// The open map has to be one a terrain fits in.
fn terrain_map(editor: &mut Editor, doc: Option<&str>) -> Result<String, OpError> {
    let doc = open_for_edit(editor, doc)?;
    if !editor.terrain_allowed() {
        let why = match editor.map().def.kind {
            MapKind::D2 => "a map in 2d has no terrain",
            MapKind::D3 => "a prefab has no terrain",
        };
        return Err(OpError::invalid(why));
    }
    Ok(doc)
}

/// The open map has to have a terrain.
pub(super) fn with_terrain(
    editor: &mut Editor,
    doc: Option<&str>,
) -> Result<(String, TerrainDef), OpError> {
    let doc = terrain_map(editor, doc)?;
    match editor.terrain().cloned() {
        Some(terrain) => Ok((doc, terrain)),
        None => Err(OpError::not_found(format!(
            "{doc} has no terrain, terrain_create makes one"
        ))),
    }
}

fn about(editor: &Editor, doc: &str) -> Value {
    let field = editor.field();
    let terrain = editor.terrain();
    json!({
        "doc": doc,
        "tiles": field.coords().iter().map(|coord| [coord.x, coord.y]).collect::<Vec<_>>(),
        "tile_size": terrain.map(|terrain| terrain.tile_size),
        "cells": terrain.map(|terrain| terrain.cells),
        "layers": terrain.map(|terrain| terrain.layers.iter().map(|layer| layer.name.clone()).collect::<Vec<_>>()),
        "scatter": terrain.map(|terrain| terrain.scatter.iter().map(|kind| json!({
            "name": kind.name,
            "source": kind.source.as_ref().map(|source| source.as_str()),
        })).collect::<Vec<_>>()),
        "scattered": field.tiles().map(|(_, tile)| tile.instances.len()).sum::<usize>(),
        "cover": terrain.map(|terrain| terrain.cover.iter().map(|cover| json!({
            "name": cover.name,
            "layer": cover.layer,
            "density": cover.density,
            "model": cover.source.as_ref().map(|model| model.as_str()),
        })).collect::<Vec<_>>()),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTerrain {
    doc: Option<String>,
    tile_size: Option<f32>,
    cells: Option<u32>,
}

fn terrain_create(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: NewTerrain = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = terrain_map(editor, args.doc.as_deref())?;
    if editor.terrain().is_some() {
        return Err(OpError::failed(format!("{doc} already has a terrain")));
    }
    let mut def = TerrainDef::default();
    if let Some(tile_size) = args.tile_size {
        if !(1.0..=4096.0).contains(&tile_size) {
            return Err(OpError::invalid("tile_size is between 1 and 4096"));
        }
        def.tile_size = tile_size;
    }
    if let Some(cells) = args.cells {
        if !(2..=512).contains(&cells) {
            return Err(OpError::invalid("cells is between 2 and 512"));
        }
        def.cells = cells;
    }
    editor.create_terrain(def);
    if editor.terrain().is_none() {
        return Err(OpError::failed("the terrain could not be made"));
    }
    Ok(Reply::said(
        format!("{doc} has a terrain now"),
        about(editor, &doc),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnlyDoc {
    doc: Option<String>,
}

fn terrain_remove(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: OnlyDoc = parse(args)?;
    let editor = &mut *ctx.editor;
    let (doc, _) = with_terrain(editor, args.doc.as_deref())?;
    editor.remove_terrain();
    Ok(Reply::said(
        format!("took the terrain of {doc} away"),
        json!({"doc": doc}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    doc: Option<String>,
    action: String,
    index: Option<usize>,
    name: Option<String>,
    #[serde(default, deserialize_with = "given")]
    material: Option<Value>,
    size: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScatterKind {
    doc: Option<String>,
    action: String,
    index: Option<usize>,
    name: Option<String>,
    source: Option<String>,
    scale: Option<[f32; 2]>,
    random_yaw: Option<bool>,
    align: Option<f32>,
    cull_distance: Option<f32>,
    sway: Option<f32>,
}

fn terrain_scatter(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: ScatterKind = parse(args)?;
    let editor = &mut *ctx.editor;
    let (doc, mut terrain) = with_terrain(editor, args.doc.as_deref())?;
    if let Some(source) = &args.source {
        let project = &editor.project;
        let known = project
            .prefabs
            .iter()
            .any(|prefab| prefab.path.as_str() == source)
            || (crate::project::is_model(source)
                && project.assets.iter().any(|file| file == source));
        if !known {
            return Err(OpError::not_found(format!(
                "there is no prefab or model at {source}"
            )));
        }
    }
    if let Some([low, high]) = args.scale
        && !(low > 0.0 && high >= low)
    {
        return Err(OpError::invalid(
            "scale is [smallest, largest], both more than 0",
        ));
    }
    let place = |count: usize| match args.index {
        Some(index) if index < count => Ok(index),
        Some(index) => Err(OpError::not_found(format!(
            "the terrain has {count} object kinds, none at {index}"
        ))),
        None => Err(OpError::invalid("index says which kind")),
    };
    let fill = |kind: &mut mge_format::ScatterKindDef| {
        if let Some(name) = &args.name {
            kind.name = name.clone();
        }
        if let Some(source) = &args.source {
            kind.source = Some(mge_format::AssetRef::new(source.clone()));
        }
        if let Some([low, high]) = args.scale {
            (kind.scale_min, kind.scale_max) = (low, high);
        }
        if let Some(random_yaw) = args.random_yaw {
            kind.random_yaw = random_yaw;
        }
        if let Some(align) = args.align {
            kind.align_to_normal = align.clamp(0.0, 1.0);
        }
        if let Some(cull) = args.cull_distance {
            kind.cull_distance = cull.max(0.0);
        }
        if let Some(sway) = args.sway {
            kind.sway = sway.max(0.0);
        }
    };
    let index = match args.action.as_str() {
        "add" => {
            if args.source.is_none() {
                return Err(OpError::invalid("source says what is scattered"));
            }
            if terrain.scatter.len() >= usize::from(u16::MAX) {
                return Err(OpError::failed("the terrain has as many kinds as it can"));
            }
            let mut kind = mge_format::ScatterKindDef {
                name: format!("objects_{}", terrain.scatter.len() + 1),
                ..Default::default()
            };
            fill(&mut kind);
            terrain.scatter.push(kind);
            editor.set_terrain(terrain, false);
            editor
                .terrain()
                .map_or(0, |terrain| terrain.scatter.len() - 1)
        }
        "update" => {
            let index = place(terrain.scatter.len())?;
            fill(&mut terrain.scatter[index]);
            editor.set_terrain(terrain, false);
            index
        }
        "remove" => {
            let index = place(terrain.scatter.len())?;
            editor.remove_scatter_kind(index);
            index
        }
        other => {
            return Err(OpError::invalid(format!(
                "{other:?} is no action, there is add, update and remove"
            )));
        }
    };
    let mut answer = about(editor, &doc);
    answer["index"] = json!(index);
    Ok(Reply::said(
        format!(
            "{} object kind {index} of the terrain of {doc}",
            match args.action.as_str() {
                "add" => "added",
                "update" => "changed",
                _ => "removed",
            }
        ),
        answer,
    ))
}

fn terrain_layer(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Layer = parse(args)?;
    let editor = &mut *ctx.editor;
    let (doc, mut terrain) = with_terrain(editor, args.doc.as_deref())?;
    let material = match &args.material {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(path)) => {
            if !editor
                .project
                .materials
                .iter()
                .any(|material| material.path.as_str() == path)
            {
                return Err(OpError::not_found(format!(
                    "there is no material at {path}"
                )));
            }
            Some(Some(mge_format::AssetRef::new(path.clone())))
        }
        Some(_) => {
            return Err(OpError::invalid(
                "material is the path of a material or null",
            ));
        }
    };
    if let Some(size) = args.size
        && size <= 0.0
    {
        return Err(OpError::invalid("size is more than 0"));
    }
    let place = |count: usize| match args.index {
        Some(index) if index < count => Ok(index),
        Some(index) => Err(OpError::not_found(format!(
            "the terrain has {count} layers, none at {index}"
        ))),
        None => Err(OpError::invalid("index says which layer")),
    };
    let fill = |layer: &mut TerrainLayerDef| {
        if let Some(name) = &args.name {
            layer.name = name.clone();
        }
        if let Some(material) = &material {
            layer.material = material.clone();
        }
        if let Some(size) = args.size {
            layer.size = size;
        }
    };
    let index = match args.action.as_str() {
        "add" => {
            if terrain.layers.len() >= mge_format::MAX_TERRAIN_LAYERS {
                return Err(OpError::failed(format!(
                    "a terrain has at most {} layers",
                    mge_format::MAX_TERRAIN_LAYERS
                )));
            }
            let mut layer = TerrainLayerDef {
                name: format!("layer_{}", terrain.layers.len() + 1),
                ..Default::default()
            };
            fill(&mut layer);
            terrain.layers.push(layer);
            editor.set_terrain(terrain, false);
            editor
                .terrain()
                .map_or(0, |terrain| terrain.layers.len() - 1)
        }
        "update" => {
            let index = place(terrain.layers.len())?;
            fill(&mut terrain.layers[index]);
            editor.set_terrain(terrain, false);
            index
        }
        "remove" => {
            let index = place(terrain.layers.len())?;
            editor.remove_terrain_layer(index);
            index
        }
        other => {
            return Err(OpError::invalid(format!(
                "{other:?} is no action, there is add, update and remove"
            )));
        }
    };
    let mut answer = about(editor, &doc);
    answer["index"] = json!(index);
    Ok(Reply::said(
        format!(
            "{} layer {index} of the terrain of {doc}",
            match args.action.as_str() {
                "add" => "added",
                "update" => "changed",
                _ => "removed",
            }
        ),
        answer,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cover {
    doc: Option<String>,
    action: String,
    index: Option<usize>,
    name: Option<String>,
    layer: Option<u8>,
    density: Option<f32>,
    min_weight: Option<f32>,
    height: Option<f32>,
    width: Option<f32>,
    size_spread: Option<f32>,
    base_color: Option<[f32; 3]>,
    tip_color: Option<[f32; 3]>,
    color_spread: Option<f32>,
    #[serde(default, deserialize_with = "given")]
    model: Option<Value>,
    distance: Option<f32>,
    sway: Option<f32>,
    max_slope: Option<f32>,
}

fn terrain_cover(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Cover = parse(args)?;
    let editor = &mut *ctx.editor;
    let (doc, mut terrain) = with_terrain(editor, args.doc.as_deref())?;
    let model = match &args.model {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(path)) => {
            if !editor
                .project
                .kinds
                .models
                .iter()
                .any(|model| model == path)
            {
                return Err(OpError::not_found(format!("there is no model at {path}")));
            }
            Some(Some(mge_format::AssetRef::new(path.clone())))
        }
        Some(_) => return Err(OpError::invalid("model is the path of a model or null")),
    };
    if let Some(layer) = args.layer
        && usize::from(layer) >= terrain.layers.len()
    {
        return Err(OpError::not_found(format!(
            "the terrain has {} layers, none at {layer}",
            terrain.layers.len()
        )));
    }
    let place = |count: usize| match args.index {
        Some(index) if index < count => Ok(index),
        Some(index) => Err(OpError::not_found(format!(
            "the terrain has {count} kinds of ground cover, none at {index}"
        ))),
        None => Err(OpError::invalid("index says which ground cover")),
    };
    let fill = |cover: &mut GroundCoverDef| {
        let set = |to: &mut f32, value: Option<f32>| {
            if let Some(value) = value {
                *to = value;
            }
        };
        if let Some(name) = &args.name {
            cover.name = name.clone();
        }
        if let Some(layer) = args.layer {
            cover.layer = layer;
        }
        set(&mut cover.density, args.density);
        set(&mut cover.min_weight, args.min_weight);
        set(&mut cover.height, args.height);
        set(&mut cover.width, args.width);
        set(&mut cover.size_spread, args.size_spread);
        set(&mut cover.color_spread, args.color_spread);
        set(&mut cover.distance, args.distance);
        set(&mut cover.sway, args.sway);
        set(&mut cover.max_slope, args.max_slope);
        if let Some(color) = args.base_color {
            cover.base_color = color;
        }
        if let Some(color) = args.tip_color {
            cover.tip_color = color;
        }
        if let Some(model) = &model {
            cover.source = model.clone();
        }
        *cover = cover.clamped();
    };
    let index = match args.action.as_str() {
        "add" => {
            if terrain.cover.len() >= mge_format::MAX_GROUND_COVER {
                return Err(OpError::failed(format!(
                    "a terrain has at most {} kinds of ground cover",
                    mge_format::MAX_GROUND_COVER
                )));
            }
            let mut cover = GroundCoverDef {
                name: format!("cover_{}", terrain.cover.len() + 1),
                ..Default::default()
            };
            fill(&mut cover);
            terrain.cover.push(cover);
            terrain.cover.len() - 1
        }
        "update" => {
            let index = place(terrain.cover.len())?;
            fill(&mut terrain.cover[index]);
            index
        }
        "remove" => {
            let index = place(terrain.cover.len())?;
            terrain.cover.remove(index);
            index
        }
        other => {
            return Err(OpError::invalid(format!(
                "{other:?} is no action, there is add, update and remove"
            )));
        }
    };
    editor.set_terrain(terrain, false);
    let mut answer = about(editor, &doc);
    answer["index"] = json!(index);
    Ok(Reply::said(
        format!(
            "{} ground cover {index} of the terrain of {doc}",
            match args.action.as_str() {
                "add" => "added",
                "update" => "changed",
                _ => "removed",
            }
        ),
        answer,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stroke {
    doc: Option<String>,
    tool: String,
    points: Vec<Vec<f32>>,
    radius: Option<f32>,
    strength: Option<f32>,
    hardness: Option<f32>,
    seconds: Option<f32>,
    height: Option<f32>,
    layer: Option<u8>,
    scale: Option<f32>,
    seed: Option<u32>,
    talus: Option<f32>,
    kind: Option<u16>,
    density: Option<f32>,
}

fn terrain_edit(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Stroke = parse(args)?;
    // a number past f32 arrives as infinity, it would end up in the heights
    let numbers = [
        args.radius,
        args.strength,
        args.hardness,
        args.seconds,
        args.height,
        args.scale,
        args.talus,
        args.density,
    ];
    let points = args.points.iter().flatten().copied();
    if !numbers
        .into_iter()
        .flatten()
        .chain(points)
        .all(f32::is_finite)
    {
        return Err(OpError::invalid("the numbers of a stroke are finite"));
    }
    let editor = &mut *ctx.editor;
    let (doc, terrain) = with_terrain(editor, args.doc.as_deref())?;
    let default = Brush::default();
    let brush = Brush {
        radius: args.radius.unwrap_or(default.radius),
        strength: args.strength.unwrap_or(default.strength),
        hardness: args.hardness.unwrap_or(default.hardness),
    };
    if !(0.01..=2000.0).contains(&brush.radius) {
        return Err(OpError::invalid("radius is between 0.01 and 2000"));
    }
    if !(0.0..=1.0).contains(&brush.strength) || !(0.0..=1.0).contains(&brush.hardness) {
        return Err(OpError::invalid(
            "strength and hardness are between 0 and 1",
        ));
    }
    let seconds = args.seconds.unwrap_or(1.0);
    if !(0.0..=600.0).contains(&seconds) {
        return Err(OpError::invalid("seconds is between 0 and 600"));
    }
    let layer = || match args.layer {
        Some(layer) if usize::from(layer) < terrain.layers.len() => Ok(layer),
        Some(layer) => Err(OpError::not_found(format!(
            "the terrain has {} layers, none at {layer}",
            terrain.layers.len()
        ))),
        None => Err(OpError::invalid("layer says which one")),
    };
    let tool = args.tool.as_str();
    if tool == "ramp" {
        let [from, to] = args.points.as_slice() else {
            return Err(OpError::invalid("a ramp has two points"));
        };
        let (&[fx, fy, fz], &[tx, ty, tz]) = (from.as_slice(), to.as_slice()) else {
            return Err(OpError::invalid("the points of a ramp are [x, y, z]"));
        };
        let (from, to) = (Vec3::new(fx, fy, fz), Vec3::new(tx, ty, tz));
        editor.edit_terrain(|field| {
            field.ensure_under(from.xz(), brush.radius);
            field.ensure_under(to.xz(), brush.radius);
            brush::ramp(field, brush, from, to);
        });
        return Ok(Reply::said(
            format!("blended a ramp into the terrain of {doc}"),
            about(editor, &doc),
        ));
    }
    let (edit, grows) = match tool {
        "raise" => (BrushEdit::Raise { direction: 1.0 }, true),
        "lower" => (BrushEdit::Raise { direction: -1.0 }, true),
        "smooth" => (BrushEdit::Smooth, false),
        "flatten" => {
            let height = args
                .height
                .ok_or_else(|| OpError::invalid("flatten needs a height"))?;
            (BrushEdit::Flatten { height }, true)
        }
        "noise" => {
            let scale = args.scale.unwrap_or(16.0);
            if scale <= 0.0 {
                return Err(OpError::invalid("scale is more than 0"));
            }
            (
                BrushEdit::Noise {
                    scale,
                    seed: args.seed.unwrap_or(1),
                },
                true,
            )
        }
        "erode" => (
            BrushEdit::Erode {
                talus: args.talus.unwrap_or(0.6),
            },
            false,
        ),
        "paint" => (
            BrushEdit::Paint {
                layer: layer()?,
                erase: false,
            },
            false,
        ),
        "erase" => (
            BrushEdit::Paint {
                layer: layer()?,
                erase: true,
            },
            false,
        ),
        "hole" => (BrushEdit::Hole { open: true }, false),
        "fill" => (BrushEdit::Hole { open: false }, false),
        "scatter" => {
            let count = terrain.scatter.len();
            let kind = match args.kind {
                Some(kind) if usize::from(kind) < count => &terrain.scatter[usize::from(kind)],
                Some(kind) => {
                    return Err(OpError::not_found(format!(
                        "the terrain has {count} object kinds, none at {kind}, terrain_scatter adds one"
                    )));
                }
                None => return Err(OpError::invalid("kind says which objects")),
            };
            let density = args.density.unwrap_or(4.0);
            if !(0.0..=1000.0).contains(&density) {
                return Err(OpError::invalid("density is between 0 and 1000"));
            }
            (
                BrushEdit::Scatter {
                    kind: args.kind.unwrap_or_default(),
                    density,
                    scale: (kind.scale_min, kind.scale_max),
                    random_yaw: kind.random_yaw,
                },
                false,
            )
        }
        "unscatter" => (BrushEdit::Unscatter { kind: args.kind }, false),
        other => {
            return Err(OpError::invalid(format!(
                "{other:?} is no tool of the terrain"
            )));
        }
    };
    let mut centers = Vec::with_capacity(args.points.len());
    for point in &args.points {
        match *point.as_slice() {
            [x, z] => centers.push(Vec2::new(x, z)),
            // the height of a point does not matter to a brush
            [x, _, z] => centers.push(Vec2::new(x, z)),
            _ => return Err(OpError::invalid("a point is [x, z]")),
        }
    }
    let steps = ((seconds / BRUSH_STEP).ceil() as usize).max(1);
    if steps * centers.len() > MOST_STEPS {
        return Err(OpError::invalid(format!(
            "that is {} steps of the brush, one call takes {MOST_STEPS}: fewer points or seconds",
            steps * centers.len()
        )));
    }
    let dt = seconds / steps as f32;
    let mut rng = Rng(u64::from(args.seed.unwrap_or(1)).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    editor.edit_terrain(|field| {
        for center in &centers {
            if grows {
                field.ensure_under(*center, brush.radius);
            }
            for _ in 0..steps {
                brush::apply(field, edit, brush, *center, dt, &mut rng);
            }
        }
    });
    let heights: Vec<Value> = centers
        .iter()
        .take(64)
        .map(|center| json!(editor.field().height_at(*center)))
        .collect();
    let mut answer = about(editor, &doc);
    answer["heights"] = json!(heights);
    Ok(Reply::said(
        format!("{tool} on {} points of the terrain of {doc}", centers.len()),
        answer,
    ))
}

/// A file an agent names, from the project folder unless it is absolute.
pub fn file(editor: &Editor, path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    match path.is_absolute() {
        true => path,
        false => editor.project.root.join(path),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeightsIn {
    doc: Option<String>,
    path: String,
    low: Option<f32>,
    high: Option<f32>,
}

fn heightmap_import(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: HeightsIn = parse(args)?;
    let editor = &mut *ctx.editor;
    let (doc, _) = with_terrain(editor, args.doc.as_deref())?;
    if editor.field().is_empty() {
        return Err(OpError::failed("the terrain has no tiles"));
    }
    let (low, high) = (args.low.unwrap_or(0.0), args.high.unwrap_or(100.0));
    let path = file(editor, &args.path);
    let map = Heightmap::read(&path)
        .map_err(|error| OpError::failed(format!("{}: {error}", path.display())))?;
    editor.edit_terrain(|field| apply_heightmap(field, &map, low, high));
    Ok(Reply::said(
        format!("read the heights of {doc} from {}", path.display()),
        json!({"doc": doc, "low": low, "high": high}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    doc: Option<String>,
    #[serde(default)]
    points: Vec<[f32; 2]>,
    ray: Option<[f32; 6]>,
    distance: Option<f32>,
}

fn terrain_sample(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Sample = parse(args)?;
    let numbers = args
        .points
        .iter()
        .flatten()
        .chain(args.ray.iter().flatten());
    if !numbers
        .chain(&args.distance)
        .all(|number| number.is_finite())
    {
        return Err(OpError::invalid("the numbers are finite"));
    }
    if args.points.is_empty() == args.ray.is_none() {
        return Err(OpError::invalid("give points or a ray"));
    }
    let editor = &mut *ctx.editor;
    let (doc, terrain) = with_terrain(editor, args.doc.as_deref())?;
    let field = editor.field();
    if let Some([ox, oy, oz, dx, dy, dz]) = args.ray {
        let distance = args.distance.unwrap_or(10_000.0).clamp(0.0, 1_000_000.0);
        let hit = field.raycast(Vec3::new(ox, oy, oz), Vec3::new(dx, dy, dz), distance);
        let normal = hit.and_then(|hit| field.normal_at(hit.xz()));
        let text = match hit {
            Some(hit) => format!("the ray hits the ground at {hit}"),
            None => "the ray hits no ground".to_owned(),
        };
        return Ok(Reply::said(
            text,
            json!({"doc": doc, "hit": hit.map(|hit| hit.to_array()), "normal": normal.map(|normal| normal.to_array())}),
        ));
    }
    let cell = field.cell_size();
    let points: Vec<Value> = (args.points.iter())
        .map(|&[x, z]| {
            let at = Vec2::new(x, z);
            let Some(height) = field.height_at(at) else {
                return json!({"at": [x, z], "height": null});
            };
            let normal = field.normal_at(at).unwrap_or(Vec3::Y);
            let slope = normal.angle_between(Vec3::Y).to_degrees();
            let weights = field.weights((at / cell).round().as_ivec2());
            let layers: serde_json::Map<String, Value> = (terrain.layers.iter().enumerate())
                .filter_map(|(index, layer)| {
                    let weight = weights?[index];
                    (weight > 0).then(|| (layer.name.clone(), json!(f32::from(weight) / 255.0)))
                })
                .collect();
            json!({
                "at": [x, z],
                "height": height,
                "normal": normal.to_array(),
                "slope": slope,
                "hole": field.is_hole_at(at),
                "layers": layers,
            })
        })
        .collect();
    let off = points
        .iter()
        .filter(|point| point["height"].is_null())
        .count();
    let text = match off {
        0 => format!("{} points on the terrain of {doc}", points.len()),
        off => format!(
            "{} points, {off} of them off the terrain of {doc}",
            points.len()
        ),
    };
    Ok(Reply::said(text, json!({"doc": doc, "points": points})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeightsOut {
    doc: Option<String>,
    path: String,
}

fn heightmap_export(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: HeightsOut = parse(args)?;
    let editor = &mut *ctx.editor;
    let (doc, _) = with_terrain(editor, args.doc.as_deref())?;
    let mut path = super::work::inside(&editor.project.root, &args.path)?;
    if path.extension().is_none() {
        // without an ending the kind of picture is unknown
        path.set_extension("png");
    }
    let Some((map, low, high)) = to_heightmap(editor.field()) else {
        return Err(OpError::failed("the terrain has no tiles"));
    };
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    map.write(&path)
        .map_err(|error| OpError::failed(format!("{}: {error}", path.display())))?;
    Ok(Reply::said(
        format!(
            "wrote the heights of {doc} to {}, black is {low} and white {high}",
            path.display()
        ),
        json!({"doc": doc, "path": path, "low": low, "high": high}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tiles {
    doc: Option<String>,
    id: u64,
    #[serde(default)]
    cells: Vec<[i64; 3]>,
    rect: Option<[i64; 5]>,
    fill: Option<[i64; 3]>,
    autotile: Option<usize>,
}

fn tiles_paint(ctx: &mut Ctx, args: Value) -> OpResult {
    let args: Tiles = parse(args)?;
    let editor = &mut *ctx.editor;
    let doc = open_for_edit(editor, args.doc.as_deref())?;
    let id = EntityId(args.id);
    let Some(entity) = editor.entity(id) else {
        return Err(OpError::not_found(format!("{doc} has no entity {}", id.0)));
    };
    let layer = entity
        .components
        .iter()
        .find_map(|component| match component {
            ComponentDef::TilemapLayer(layer) => Some(layer),
            _ => None,
        });
    let Some(layer) = layer.filter(|layer| layer.chunk_size > 0) else {
        return Err(OpError::invalid(format!(
            "entity {} carries no tilemap layer",
            id.0
        )));
    };
    let mut wanted = args.cells.clone();
    if let Some([x, y, width, height, tile]) = args.rect {
        if width < 0 || height < 0 || width.saturating_mul(height) > MOST_CELLS as i64 {
            return Err(OpError::invalid(format!(
                "a rectangle has up to {MOST_CELLS} cells"
            )));
        }
        for row in 0..height {
            for column in 0..width {
                wanted.push([x + column, y + row, tile]);
            }
        }
    }
    if let Some([x, y, tile]) = args.fill {
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return Err(OpError::invalid("the fill starts at no cell"));
        };
        let area = mge_format::flood(layer, IVec2::new(x, y));
        if area.is_empty() {
            return Err(OpError::invalid(format!(
                "the area at [{x}, {y}] is open or larger than {} cells",
                mge_format::FILL_LIMIT
            )));
        }
        wanted.extend(
            area.iter()
                .map(|cell| [i64::from(cell.x), i64::from(cell.y), tile]),
        );
    }
    if wanted.is_empty() {
        return Err(OpError::invalid("name cells, a rect or a fill"));
    }
    if let Some(set) = args.autotile
        && set >= layer.autotiles.len()
    {
        return Err(OpError::invalid(format!(
            "the layer has {} autotile sets",
            layer.autotiles.len()
        )));
    }
    if wanted.len() > MOST_CELLS {
        return Err(OpError::invalid(format!(
            "one call paints up to {MOST_CELLS} cells"
        )));
    }
    // the last word on a cell counts, and only cells that change are kept
    let mut last = std::collections::BTreeMap::new();
    for [x, y, tile] in wanted {
        let (Ok(x), Ok(y), Ok(tile)) = (i32::try_from(x), i32::try_from(y), u16::try_from(tile))
        else {
            return Err(OpError::invalid(format!(
                "[{x}, {y}, {tile}] is no cell and tile"
            )));
        };
        last.insert((x, y), tile);
    }
    let cells: Vec<(IVec2, u16, u16)> = match args.autotile {
        Some(set) => {
            let cells: Vec<IVec2> = last.keys().map(|(x, y)| IVec2::new(*x, *y)).collect();
            layer.ink(&cells, mge_format::TileInk::Autotile(set))
        }
        None => last
            .into_iter()
            .filter_map(|((x, y), tile)| {
                let cell = IVec2::new(x, y);
                let before = layer.tile(cell);
                (before != tile).then_some((cell, before, tile))
            })
            .collect(),
    };
    let count = cells.len();
    if count > 0 {
        editor.apply(Edit::Tiles { entity: id, cells }, false);
    }
    Ok(Reply::said(
        format!("set {count} tiles of entity {} in {doc}", id.0),
        json!({"doc": doc, "id": id.0, "changed": count}),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::ops::{
        OpError,
        tests::{editor, run},
    };

    #[test]
    fn tiles_fill_and_join_up() {
        let (mut editor, root) = editor("tiles_fill");
        let layer = json!({"TilemapLayer": {
            "tileset": "tiles.png", "tile_size": [16, 16], "world_tile_size": [1.0, 1.0],
            "chunk_size": 8, "autotiles": [{"name": "ground", "tiles": (100..116).collect::<Vec<u16>>()}],
        }});
        let id = run(
            &mut editor,
            "entity_create",
            json!({"name": "tiles", "components": [layer]}),
        )
        .unwrap()
        .structured["id"]
            .as_u64()
            .unwrap();
        // a box of walls, then the inside filled
        let walls = run(
            &mut editor,
            "tiles_paint",
            json!({"id": id, "rect": [0, 0, 5, 5, 1]}),
        );
        assert_eq!(walls.unwrap().structured["changed"], 25);
        run(
            &mut editor,
            "tiles_paint",
            json!({"id": id, "rect": [1, 1, 3, 3, 65535]}),
        )
        .unwrap();
        let fill = run(
            &mut editor,
            "tiles_paint",
            json!({"id": id, "fill": [2, 2, 7]}),
        );
        assert_eq!(fill.unwrap().structured["changed"], 9);
        let open = run(
            &mut editor,
            "tiles_paint",
            json!({"id": id, "fill": [-4, 0, 7]}),
        );
        assert_eq!(open.err().unwrap().code, OpError::INVALID);

        let ground = run(
            &mut editor,
            "tiles_paint",
            json!({"id": id, "rect": [10, 0, 3, 1, 0], "autotile": 0}),
        );
        assert_eq!(ground.unwrap().structured["changed"], 3);
        let layer = editor.layer_of(mge_format::EntityId(id)).unwrap();
        assert_eq!(layer.tile(bevy::math::IVec2::new(11, 0)), 100 + 2 + 8);
        let wrong = run(
            &mut editor,
            "tiles_paint",
            json!({"id": id, "cells": [[0, 0, 0]], "autotile": 3}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::INVALID);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_map_is_set_with_patches() {
        let (mut editor, root) = editor("map_set");
        let main = editor.project.maps[0].name.clone();
        let before = run(
            &mut editor,
            "doc_get",
            json!({"kind": "map", "name": main, "pointer": "/settings"}),
        );
        let before = before.unwrap().structured;
        let changed = run(
            &mut editor,
            "map_settings_set",
            json!({"settings": {"ambient_brightness": 321.0}, "sea": {"level": 2.5}}),
        );
        assert_eq!(
            changed.unwrap().structured["changed"],
            json!(["settings", "sea"])
        );
        let map = run(&mut editor, "doc_get", json!({"kind": "map", "name": main}))
            .unwrap()
            .structured;
        assert_eq!(map["settings"]["ambient_brightness"], 321.0);
        assert_eq!(map["settings"]["gravity"], before["gravity"]);
        assert_eq!(map["sea"]["level"], 2.5);

        // one step for both, and null takes the sea away
        run(&mut editor, "undo", json!({})).unwrap();
        let map = run(&mut editor, "doc_get", json!({"kind": "map", "name": main}))
            .unwrap()
            .structured;
        assert_eq!(map["settings"], before);
        assert!(map["sea"].is_null());
        run(&mut editor, "redo", json!({})).unwrap();
        run(&mut editor, "map_settings_set", json!({"sea": null})).unwrap();
        let map = run(&mut editor, "doc_get", json!({"kind": "map", "name": main}))
            .unwrap()
            .structured;
        assert!(map["sea"].is_null());

        let wrong = run(
            &mut editor,
            "map_settings_set",
            json!({"settings": {"gravity": "down"}, "sea": {}}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::INVALID);
        let map = run(&mut editor, "doc_get", json!({"kind": "map", "name": main}))
            .unwrap()
            .structured;
        assert!(map["sea"].is_null());
        assert_eq!(
            run(&mut editor, "map_settings_set", json!({}))
                .err()
                .unwrap()
                .code,
            OpError::INVALID
        );

        // a ready made sky, its clouds changed and one value on top
        let set = json!({"sky_preset": "golden_hour", "clouds_preset": "overcast", "sky": {"cycle": {"start_hour": 7.5}}});
        run(&mut editor, "map_settings_set", set).unwrap();
        let sky = editor.sky().unwrap();
        assert_eq!(sky.cycle.start_hour, 7.5);
        assert_eq!(
            sky.clouds,
            Some(mge_format::CloudsDef::preset(
                mge_format::CloudPreset::Overcast
            ))
        );
        run(
            &mut editor,
            "map_settings_set",
            json!({"clouds_preset": "clear"}),
        )
        .unwrap();
        assert!(editor.sky().unwrap().clouds.is_none());
        let wrong = run(
            &mut editor,
            "map_settings_set",
            json!({"sky_preset": "mars"}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::INVALID);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_terrain_is_made_shaped_and_written() {
        let (mut editor, root) = editor("map_terrain");
        let none = run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "raise", "points": [[0, 0]]}),
        );
        assert_eq!(none.err().unwrap().code, OpError::NOT_FOUND);
        let made = run(&mut editor, "terrain_create", json!({"cells": 16}))
            .unwrap()
            .structured;
        assert_eq!(made["tiles"].as_array().unwrap().len(), 4);
        assert!(run(&mut editor, "terrain_create", json!({})).is_err());

        let raised = run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "raise", "points": [[4, 4]], "radius": 6, "strength": 1, "seconds": 0.5}),
        );
        let height = raised.unwrap().structured["heights"][0].as_f64().unwrap();
        assert!((height - 15.0).abs() < 0.5, "{height}");
        let flat = run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "flatten", "points": [[4, 4]], "height": 3, "strength": 1, "seconds": 2}),
        );
        let height = flat.unwrap().structured["heights"][0].as_f64().unwrap();
        assert!((height - 3.0).abs() < 0.05, "{height}");
        // far out the terrain grows
        let far = run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "raise", "points": [[300, 300]]}),
        );
        assert!(far.unwrap().structured["tiles"].as_array().unwrap().len() > 4);
        run(&mut editor, "undo", json!({"count": 2})).unwrap();
        assert!(
            (editor
                .field()
                .height_at(bevy::math::Vec2::new(4.0, 4.0))
                .unwrap()
                - 15.0)
                .abs()
                < 0.5
        );

        let sampled = run(
            &mut editor,
            "terrain_sample",
            json!({"points": [[4, 4], [5000, 0]]}),
        )
        .unwrap()
        .structured;
        let height = sampled["points"][0]["height"].as_f64().unwrap();
        assert!((height - 15.0).abs() < 0.5, "{height}");
        assert!(sampled["points"][1]["height"].is_null());
        let hit = run(
            &mut editor,
            "terrain_sample",
            json!({"ray": [4, 100, 4, 0, -1, 0]}),
        )
        .unwrap()
        .structured;
        let y = hit["hit"][1].as_f64().unwrap();
        assert!((y - height).abs() < 0.5, "{y}");

        // layers
        let painted = run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "paint", "points": [[0, 0]], "layer": 0}),
        );
        assert_eq!(painted.err().unwrap().code, OpError::NOT_FOUND);
        let added = run(
            &mut editor,
            "terrain_layer",
            json!({"action": "add", "name": "grass", "size": 2}),
        );
        assert_eq!(added.unwrap().structured["layers"], json!(["grass"]));
        run(&mut editor, "terrain_layer", json!({"action": "add"})).unwrap();
        run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "paint", "points": [[0, 0]], "layer": 1}),
        )
        .unwrap();
        let renamed = run(
            &mut editor,
            "terrain_layer",
            json!({"action": "update", "index": 1, "name": "rock"}),
        );
        assert_eq!(
            renamed.unwrap().structured["layers"],
            json!(["grass", "rock"])
        );
        let gone = run(
            &mut editor,
            "terrain_layer",
            json!({"action": "remove", "index": 0}),
        );
        assert_eq!(gone.unwrap().structured["layers"], json!(["rock"]));
        let missing = run(
            &mut editor,
            "terrain_layer",
            json!({"action": "update", "index": 0, "material": "nope.mat.ron"}),
        );
        assert_eq!(missing.err().unwrap().code, OpError::NOT_FOUND);

        // grass on the layer, which goes with it
        let grass = run(
            &mut editor,
            "terrain_cover",
            json!({"action": "add", "name": "grass", "layer": 0, "density": 500, "tip_color": [1, 1, 0]}),
        )
        .unwrap()
        .structured;
        assert_eq!(grass["cover"][0]["name"], "grass");
        assert_eq!(
            grass["cover"][0]["density"],
            json!(mge_format::GroundCoverDef::MAX_DENSITY)
        );
        assert_eq!(
            editor.terrain().unwrap().cover[0].tip_color,
            [1.0, 1.0, 1.0 - 1.0]
        );
        let nowhere = run(
            &mut editor,
            "terrain_cover",
            json!({"action": "add", "layer": 3}),
        );
        assert_eq!(nowhere.err().unwrap().code, OpError::NOT_FOUND);
        let no_model = run(
            &mut editor,
            "terrain_cover",
            json!({"action": "update", "index": 0, "model": "nope.glb"}),
        );
        assert_eq!(no_model.err().unwrap().code, OpError::NOT_FOUND);
        run(
            &mut editor,
            "terrain_cover",
            json!({"action": "update", "index": 0, "sway": 0}),
        )
        .unwrap();
        assert_eq!(editor.terrain().unwrap().cover[0].sway, 0.0);
        run(
            &mut editor,
            "terrain_layer",
            json!({"action": "add", "name": "dirt"}),
        )
        .unwrap();
        run(
            &mut editor,
            "terrain_layer",
            json!({"action": "remove", "index": 0}),
        )
        .unwrap();
        assert!(editor.terrain().unwrap().cover.is_empty());

        // out as a picture and back in
        let out = run(&mut editor, "heightmap_export", json!({"path": "heights"}))
            .unwrap()
            .structured;
        assert!(root.join("heights.png").is_file());
        let (low, high) = (out["low"].as_f64().unwrap(), out["high"].as_f64().unwrap());
        run(&mut editor, "terrain_edit", json!({"tool": "flatten", "points": [[4, 4]], "height": 0, "strength": 1, "seconds": 2})).unwrap();
        run(
            &mut editor,
            "heightmap_import",
            json!({"path": "heights.png", "low": low, "high": high}),
        )
        .unwrap();
        assert!(
            (editor
                .field()
                .height_at(bevy::math::Vec2::new(4.0, 4.0))
                .unwrap()
                - 15.0)
                .abs()
                < 1.0
        );
        assert!(run(&mut editor, "heightmap_import", json!({"path": "nope.png"})).is_err());

        run(&mut editor, "terrain_remove", json!({})).unwrap();
        assert!(editor.terrain().is_none());
        run(&mut editor, "undo", json!({})).unwrap();
        assert!(editor.terrain().is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn objects_are_strewn_over_the_terrain() {
        let (mut editor, root) = editor("map_terrain_scatter");
        run(&mut editor, "terrain_create", json!({"cells": 16})).unwrap();
        let tree = run(&mut editor, "entity_create", json!({"name": "tree"}))
            .unwrap()
            .structured["id"]
            .clone();
        let made = run(&mut editor, "prefab_make", json!({"id": tree}))
            .unwrap()
            .structured;
        let path = made["path"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| editor.project.prefabs[0].path.as_str().to_owned());
        let wrong = run(
            &mut editor,
            "terrain_scatter",
            json!({"action": "add", "source": "nothing.glb"}),
        );
        assert_eq!(wrong.err().unwrap().code, OpError::NOT_FOUND);
        let added = run(
            &mut editor,
            "terrain_scatter",
            json!({"action": "add", "source": path, "name": "trees", "scale": [0.5, 2]}),
        )
        .unwrap()
        .structured;
        assert_eq!(added["scatter"][0]["name"], "trees");
        let strewn = run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "scatter", "kind": 0, "points": [[0, 0]], "radius": 10, "density": 8}),
        )
        .unwrap()
        .structured;
        let count = strewn["scattered"].as_u64().unwrap();
        assert!(count > 10, "{count}");
        run(
            &mut editor,
            "terrain_edit",
            json!({"tool": "unscatter", "points": [[0, 0]], "radius": 30}),
        )
        .unwrap();
        run(
            &mut editor,
            "terrain_scatter",
            json!({"action": "update", "index": 0, "sway": 0.3}),
        )
        .unwrap();
        assert_eq!(editor.terrain().unwrap().scatter[0].sway, 0.3);
        let removed = run(
            &mut editor,
            "terrain_scatter",
            json!({"action": "remove", "index": 0}),
        )
        .unwrap()
        .structured;
        assert_eq!(removed["scattered"], 0);
        assert_eq!(removed["scatter"], json!([]));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn prefabs_are_made_and_placed() {
        let (mut editor, root) = editor("map_prefab");
        let main = editor.project.maps[0].name.clone();
        let parent = run(&mut editor, "entity_create", json!({"name": "tree"}))
            .unwrap()
            .structured["id"]
            .clone();
        run(
            &mut editor,
            "entity_create",
            json!({"name": "leaf", "parent": parent}),
        )
        .unwrap();
        let made = run(&mut editor, "prefab_make", json!({"id": parent}))
            .unwrap()
            .structured;
        let prefab = made["prefab"].as_str().unwrap().to_owned();
        let listed = run(&mut editor, "doc_list", json!({"kind": "prefab"}))
            .unwrap()
            .structured;
        assert_eq!(listed["prefab"], json!([prefab]));

        let placed = run(
            &mut editor,
            "prefab_place",
            json!({"doc": format!("map:{main}"), "prefab": prefab, "name": "second", "translation": [1, 2, 3]}),
        );
        let id = placed.unwrap().structured["id"].clone();
        let entity = run(&mut editor, "entity_get", json!({"id": id}))
            .unwrap()
            .structured["entity"]
            .clone();
        assert_eq!(entity["name"], "second");
        assert_eq!(entity["transform"]["translation"], json!([1.0, 2.0, 3.0]));
        // one step
        run(&mut editor, "undo", json!({})).unwrap();
        assert_eq!(
            run(&mut editor, "entity_get", json!({"id": id}))
                .err()
                .unwrap()
                .code,
            OpError::NOT_FOUND
        );

        let inside = run(
            &mut editor,
            "prefab_place",
            json!({"doc": format!("prefab:{prefab}"), "prefab": prefab}),
        );
        assert_eq!(inside.err().unwrap().code, OpError::INVALID);
        let none = run(
            &mut editor,
            "prefab_place",
            json!({"doc": format!("map:{main}"), "prefab": "nope"}),
        );
        assert_eq!(none.err().unwrap().code, OpError::NOT_FOUND);

        run(
            &mut editor,
            "map_create",
            json!({"name": "cave", "map_kind": "D2"}),
        )
        .unwrap();
        let flat = run(&mut editor, "terrain_create", json!({"doc": "map:cave"}));
        assert_eq!(flat.err().unwrap().code, OpError::INVALID);
        run(&mut editor, "map_delete", json!({"name": "cave"})).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
