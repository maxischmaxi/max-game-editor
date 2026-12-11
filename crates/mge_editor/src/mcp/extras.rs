//! What a server offers besides its tools: things to read by an address, and ready requests.

use rmcp::model::{Prompt, PromptArgument, Resource, ResourceTemplate};
use serde_json::{Value, json};

const JSON: &str = "application/json";

/// What can be read without knowing a name.
pub fn resources() -> Vec<Resource> {
    let fixed = [
        (
            "mge://project",
            "project",
            "The project",
            "Its folder, its world and how many documents of every kind it has.",
        ),
        (
            "mge://schema/components",
            "components",
            "Components of the game",
            "The components, table rows and actions the code of the game declares.",
        ),
        (
            "mge://messages",
            "messages",
            "Messages of the editor",
            "What the editor said lately, errors among it.",
        ),
        (
            "mge://game/output",
            "game_output",
            "Output of the game",
            "What the last command of the game wrote.",
        ),
    ];
    (fixed.into_iter())
        .map(|(uri, name, title, about)| {
            Resource::new(uri, name)
                .with_title(title)
                .with_description(about)
                .with_mime_type(JSON)
        })
        .collect()
}

/// What can be read with a name filled in.
pub fn templates() -> Vec<ResourceTemplate> {
    vec![
        ResourceTemplate::new("mge://doc/{kind}/{name}", "document")
            .with_title("A document")
            .with_description(
                "A document of the project as json. Kinds: world, map, prefab, material, table, text, cue, \
                 effect, sheet, interface, animator, clip, collider, lod, rig. Those without a name of \
                 their own are named by their path.",
            )
            .with_mime_type(JSON),
        ResourceTemplate::new("mge://map/{name}/entity/{id}", "entity")
            .with_title("An entity of a map")
            .with_description("An entity with its components and the ids of its children.")
            .with_mime_type(JSON),
    ]
}

/// Reads `%20` and its kind, addresses are written with them.
fn plain(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        match byte {
            b'%' => {
                let digits = [rest.next()?, rest.next()?];
                let digits = std::str::from_utf8(&digits).ok()?;
                bytes.push(u8::from_str_radix(digits, 16).ok()?);
            }
            other => bytes.push(other),
        }
    }
    String::from_utf8(bytes).ok()
}

/// The operation that answers an address, and what it is asked.
pub fn route(uri: &str) -> Option<(&'static str, Value)> {
    let path = uri.strip_prefix("mge://")?.trim_end_matches('/');
    match path {
        "project" => return Some(("project_info", json!({}))),
        "schema/components" => return Some(("schema_components", json!({}))),
        "messages" => return Some(("messages", json!({}))),
        "game/output" => return Some(("game_output", json!({}))),
        _ => {}
    }
    if let Some(rest) = path.strip_prefix("doc/") {
        // a name may be a path with folders
        let (kind, name) = rest.split_once('/').unwrap_or((rest, ""));
        return match (kind, plain(name)?) {
            ("", _) => None,
            (kind, name) if name.is_empty() => {
                (kind == "world").then(|| ("doc_get", json!({"kind": kind})))
            }
            (kind, name) => Some(("doc_get", json!({"kind": kind, "name": name}))),
        };
    }
    let rest = path.strip_prefix("map/")?;
    let (name, id) = rest.rsplit_once("/entity/")?;
    let (name, id) = (plain(name)?, id.parse::<u64>().ok()?);
    (!name.is_empty()).then(|| {
        (
            "entity_get",
            json!({"doc": format!("map:{name}"), "id": id}),
        )
    })
}

/// The requests a person can pick from a list.
pub fn prompts() -> Vec<Prompt> {
    vec![
        Prompt::new(
            "inspect_project",
            Some("Get to know the open project before working on it."),
            None,
        )
        .with_title("Inspect the project"),
        Prompt::new(
            "build_scene",
            Some("Build a scene in the open map from a description."),
            Some(vec![
                PromptArgument::new("description")
                    .with_title("Scene")
                    .with_description("What the scene is to show.")
                    .with_required(true),
            ]),
        )
        .with_title("Build a scene"),
        Prompt::new(
            "fix_messages",
            Some("Find out why the editor reports errors, and fix what can be fixed."),
            None,
        )
        .with_title("Fix what the editor reports"),
    ]
}

/// What a prompt is about and what it asks, none for a name there is not.
pub fn prompt(
    name: &str,
    args: &serde_json::Map<String, Value>,
) -> Result<Option<(&'static str, String)>, String> {
    Ok(Some(match name {
        "inspect_project" => (
            "Get to know the open project",
            "Get to know the project that is open in the max game editor, without changing it.\n\n\
             1. editor_state and project_info: which project, which document is open, is something unsaved.\n\
             2. doc_list for map, prefab, material, table, text and interface: what is there.\n\
             3. hierarchy of the open map, entity_get for what looks important.\n\
             4. schema_components: what the code of the game adds, game_config_get: where the game is.\n\
             5. messages and project_check: does the editor report errors, what does it warn about.\n\n\
             Then say in a few sentences what kind of game this is, how the maps are built, and what \
             looks unfinished or broken."
                .to_owned(),
        ),
        "build_scene" => {
            let wanted = args.get("description").and_then(Value::as_str).map(str::trim).unwrap_or_default();
            if wanted.is_empty() {
                return Err("build_scene needs a description of the scene".to_owned());
            }
            (
                "Build a scene from a description",
                format!(
                    "Build this scene in the map that is open in the max game editor:\n\n{wanted}\n\n\
                     - Look first: editor_state, hierarchy, asset_list for the models and materials there are, \
                     schema_components for what the game adds.\n\
                     - Use what the project has before plain shapes. entity_create with a preset gives the \
                     entries of the add menu, prefab_place puts a prefab into the map.\n\
                     - asset_place puts a model or material where it belongs, entity_scatter and terrain_scatter \
                     spread many over an area or along a path, entity_drop sets them onto the ground. \
                     terrain_sample and entity_bounds tell heights and sizes, entity_find with near finds \
                     what is around a point.\n\
                     - Group what belongs together under an empty entity with a telling name.\n\
                     - Make every part that stands for itself one batch, so that it is one step of undo.\n\
                     - With a window, screenshot shows the result: look at it and fix what is off. \
                     Without one, read the hierarchy again.\n\
                     - Leave what is there alone unless the description asks for a change.\n\
                     - project_check at the end shows what is broken, then save."
                ),
            )
        }
        "fix_messages" => (
            "Fix what the editor reports",
            "The max game editor reports problems. Find out what is behind them.\n\n\
             1. messages lists what the editor said, the errors matter. project_check lists what is wrong \
             with the documents. game_output has what the last command of the game wrote.\n\
             2. For every error find the document, entity or file it is about: doc_get, entity_get, \
             asset_info. texts_check knows what is wrong with the texts.\n\
             3. Fix what is clearly a mistake in the data, as small as possible, and say what you changed. \
             A broken build of the game is fixed in its code, not here: name the file and the line.\n\
             4. Ask before deleting something, and before a change whose intent you can only guess.\n\
             5. Read messages and project_check again at the end and report what is left."
                .to_owned(),
        ),
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;

    #[test]
    fn addresses_lead_to_operations() {
        assert_eq!(route("mge://project"), Some(("project_info", json!({}))));
        assert_eq!(
            route("mge://doc/world"),
            Some(("doc_get", json!({"kind": "world"})))
        );
        assert_eq!(
            route("mge://doc/clip/anim/run%20fast.clip.ron"),
            Some((
                "doc_get",
                json!({"kind": "clip", "name": "anim/run fast.clip.ron"})
            ))
        );
        assert_eq!(
            route("mge://map/the%20town/entity/12"),
            Some(("entity_get", json!({"doc": "map:the town", "id": 12})))
        );
        for wrong in [
            "mge://",
            "mge://doc/",
            "mge://doc/map",
            "mge://map/town/entity/x",
            "file:///etc",
            "mge://map/a%2",
        ] {
            assert_eq!(route(wrong), None, "{wrong}");
        }
        // nothing is promised that no operation answers
        for resource in resources() {
            let (op, _) = route(&resource.uri).unwrap();
            assert!(
                ops::find(op).is_some_and(|spec| spec.read_only && !spec.live_only),
                "{op}"
            );
        }
        for op in ["doc_get", "entity_get"] {
            assert!(
                ops::find(op).is_some_and(|spec| spec.read_only && !spec.live_only),
                "{op}"
            );
        }
    }

    #[test]
    fn prompts_name_tools_there_are() {
        let args = json!({"description": "a harbour at night"});
        for listed in prompts() {
            let (_, text) = prompt(&listed.name, args.as_object().unwrap())
                .unwrap()
                .unwrap();
            for word in text.split(|letter: char| !letter.is_ascii_lowercase() && letter != '_') {
                // words with an underscore are meant as tools
                if word.contains('_') {
                    assert!(ops::find(word).is_some(), "{} names {word}", listed.name);
                }
            }
        }
        assert!(prompt("build_scene", &serde_json::Map::new()).is_err());
        assert_eq!(prompt("cook", &serde_json::Map::new()), Ok(None));
    }
}
