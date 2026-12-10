//! Shows the open interface the way the game does: the runtime builds it
//! and a camera draws it into an image the canvas panel shows.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use bevy::{
    asset::AssetPath,
    camera::{ImageRenderTarget, RenderTarget, visibility::RenderLayers},
    picking::hover::Hovered,
    prelude::*,
    render::render_resource::TextureFormat,
    ui::{InteractionDisabled, Pressed, UiGlobalTransform, UiScale},
};
use bevy_egui::{EguiContexts, EguiTextureHandle, egui};
use mge_format::{AssetRef, PropertyValue, SchemaDef, UiDef, UiUsage, UiWidgetDef};
use mge_runtime::input::Device;
use mge_runtime::text::Texts;
use mge_runtime::ui::{
    MgeUi, UiFiles, UiFocused, UiItem, UiNode, UiRoot, UiValue, UiValues, UiValuesOverride,
};

use crate::{
    PROJECT_SOURCE,
    project::UiDoc,
    state::Editor,
    theme,
    ui_edit::{self, Forced},
    workspace::Workspace,
};

/// Nothing else is drawn on this layer, the camera only shows the interface.
const LAYER: usize = 29;
const SMALLEST: u32 = 16;
const LARGEST: u32 = 8192;

pub fn plugin(app: &mut App) {
    app.init_resource::<Stage>()
        .add_systems(Update, (texts, stage, force, measure).chain());
}

/// What the canvas panel shows, written here every frame.
#[derive(Debug, Default)]
pub struct Shown {
    pub texture: Option<egui::TextureId>,
    /// Pixels of the image.
    pub size: UVec2,
    /// Image pixels for a reference pixel of the interface.
    pub scale: f32,
    /// Where the nodes are in image pixels, in the order of the tree.
    pub rects: Vec<(u32, Rect)>,
    /// Size of the canvas panel, the image follows it without a resolution.
    pub panel: Vec2,
}

#[derive(Component)]
struct StageCamera;

#[derive(Component)]
struct StageRoot;

#[derive(Resource, Default)]
struct Stage {
    image: Option<Handle<Image>>,
    /// The interfaces of the project by path, as last handed to the runtime.
    docs: HashMap<String, Handle<MgeUi>>,
    /// Path of the interface on the stage.
    open: Option<String>,
    /// The state that was forced last and on which node.
    forced: (Forced, Option<u32>),
    /// The device the bindings were last shown for.
    device: Device,
    /// The scale of the ui is ours while the workspace is open.
    scaled: bool,
}

fn file(reference: &AssetRef) -> AssetPath<'static> {
    AssetPath::from_path_buf(reference.as_str().into()).with_source(PROJECT_SOURCE)
}

/// The interface as the runtime loads it, with the other interfaces of
/// the project instead of their files.
fn asset(doc: &UiDoc, docs: &HashMap<String, Handle<MgeUi>>, server: &AssetServer) -> MgeUi {
    let files = UiFiles::of(&doc.def);
    let other = |reference: &AssetRef| {
        let known = docs.get(reference.as_str())?;
        (reference.as_str() != doc.path.as_str()).then(|| known.clone())
    };
    MgeUi {
        images: (files.images.iter())
            .map(|image| (image.clone(), server.load(file(image))))
            .collect(),
        // sheets are shown as they are saved
        sheets: (files.sheets.iter())
            .map(|sheet| (sheet.clone(), server.load(file(sheet))))
            .collect(),
        fonts: (files.fonts.iter())
            .map(|font| (font.clone(), server.load(file(font))))
            .collect(),
        instances: (files.interfaces.iter())
            .filter_map(|reference| Some((reference.clone(), other(reference)?)))
            .collect(),
        theme: doc.def.theme.as_ref().and_then(other),
        def: doc.def.clone(),
    }
}

fn value(value: &PropertyValue, server: &AssetServer) -> Option<UiValue> {
    Some(match value {
        PropertyValue::Color(color) => {
            let [red, green, blue, alpha] = color.0;
            UiValue::Color(Color::linear_rgba(red, green, blue, alpha))
        }
        PropertyValue::Asset(image) if !image.as_str().is_empty() => {
            UiValue::Image(server.load(file(image)))
        }
        PropertyValue::Bool(on) => UiValue::Bool(*on),
        PropertyValue::Int(number) => UiValue::Number(*number as f64),
        PropertyValue::Float(number) => UiValue::Number(*number),
        PropertyValue::Big(number) => UiValue::Big(*number),
        PropertyValue::String(text) => UiValue::Text(text.clone()),
        _ => return None,
    })
}

/// The samples of an interface as the values its nodes read. What an input
/// action is bound to comes from the game, by name while it is not known.
pub fn values(
    def: &UiDef,
    interfaces: &[UiDoc],
    schema: Option<&SchemaDef>,
    device: Device,
    server: &AssetServer,
) -> UiValues {
    let mut values = UiValues::default();
    for binding in def.bindings() {
        let Some(name) = binding.name.strip_prefix('@') else {
            continue;
        };
        let (name, glyph) = match name.strip_suffix(".glyph") {
            Some(name) => (name, true),
            None => (name, false),
        };
        let known =
            schema.and_then(|schema| schema.actions.iter().find(|action| action.name == name));
        let shown = match (known, device, glyph) {
            (Some(action), Device::KeyboardMouse, false) => action.keyboard.clone(),
            (Some(action), Device::Gamepad, false) => action.gamepad.clone(),
            (Some(action), Device::KeyboardMouse, true) => action.keyboard_glyph.clone(),
            (Some(action), Device::Gamepad, true) => action.gamepad_glyph.clone(),
            (None, _, false) => format!("[{name}]"),
            (None, _, true) => String::new(),
        };
        values.set(&binding.name, shown);
    }
    for (binding, sample) in ui_edit::preview_values_in(def, interfaces) {
        if binding.name.starts_with('@') {
            continue;
        }
        match (&binding.usage, &sample) {
            (UiUsage::List { .. }, PropertyValue::List(items)) => {
                let item = |item: &PropertyValue| {
                    let PropertyValue::Struct(fields) = item else {
                        return None;
                    };
                    let id = match fields.get("id") {
                        Some(PropertyValue::String(id)) => id.clone(),
                        _ => String::new(),
                    };
                    let mut shown = UiItem::new(id);
                    for (name, field) in fields {
                        if let Some(field) = value(field, server) {
                            shown.values.insert(name.clone(), field);
                        }
                    }
                    Some(shown)
                };
                values.set_list(&binding.name, items.iter().filter_map(item).collect());
            }
            _ => {
                if let Some(sample) = value(&sample, server) {
                    values.set(&binding.name, sample);
                }
            }
        }
    }
    values
}

/// Hands the unsaved texts to the runtime, in the language the texts
/// panel previews.
fn texts(editor: Res<Editor>, mut texts: ResMut<Texts>, mut seen: Local<Option<u64>>) {
    let project = &editor.project;
    let state = &editor.data.texts;
    let languages = &project.world.languages;
    let language = (state.preview.as_ref())
        .filter(|code| languages.contains(code))
        .or(languages.first())
        .cloned()
        .unwrap_or_default();
    let mut stamp = std::hash::DefaultHasher::new();
    for doc in &project.texts {
        (&doc.name, doc.revision).hash(&mut stamp);
    }
    (languages, &language, state.pseudo).hash(&mut stamp);
    let stamp = stamp.finish();
    if *seen == Some(stamp) {
        return;
    }
    *seen = Some(stamp);
    let languages: Vec<&str> = languages.iter().map(String::as_str).collect();
    let documents: Vec<_> = project.texts.iter().map(|doc| &doc.def).collect();
    texts.set(&languages, &language, &documents);
    texts.pseudo = state.pseudo;
}

/// Keeps image, camera, assets and root in step with the open interface.
#[allow(clippy::too_many_arguments)]
fn stage(
    mut commands: Commands,
    mut editor: ResMut<Editor>,
    mut stage: ResMut<Stage>,
    mut contexts: EguiContexts,
    mut images: ResMut<Assets<Image>>,
    mut assets: ResMut<Assets<MgeUi>>,
    server: Res<AssetServer>,
    mut scale: ResMut<UiScale>,
    mut cameras: Query<(Entity, &mut Camera), With<StageCamera>>,
    roots: Query<Entity, With<StageRoot>>,
) {
    let Editor {
        ui_stage: shown,
        ui_edit: edit,
        project,
        workspace,
        ..
    } = editor.bypass_change_detection();
    let open = (edit.doc.as_ref())
        .filter(|_| *workspace == Workspace::Ui)
        .and_then(|name| project.interface(name))
        .map(|index| &project.interfaces[index]);
    let Some(doc) = open else {
        for (_, mut camera) in &mut cameras {
            camera.is_active = false;
        }
        for root in &roots {
            commands.entity(root).despawn();
        }
        stage.open = None;
        if std::mem::take(&mut stage.scaled) {
            scale.0 = 1.0;
        }
        return;
    };

    // the image, as large as the chosen resolution
    let wanted = (edit.resolution)
        .unwrap_or(shown.panel.round().as_uvec2())
        .clamp(UVec2::splat(SMALLEST), UVec2::splat(LARGEST));
    let fresh = stage.image.is_none() || shown.size != wanted;
    if fresh {
        if let Some(old) = stage.image.take() {
            contexts.remove_image(old.id());
            images.remove(&old);
        }
        let format = TextureFormat::Rgba8UnormSrgb;
        let image = images.add(Image::new_target_texture(wanted.x, wanted.y, format, None));
        shown.texture = Some(contexts.add_image(EguiTextureHandle::Strong(image.clone())));
        shown.size = wanted;
        stage.image = Some(image);
    }
    let Some(image) = stage.image.clone() else {
        return;
    };
    let target = RenderTarget::Image(ImageRenderTarget {
        handle: image,
        scale_factor: 1.0,
    });
    let camera = match cameras.single_mut() {
        Ok((entity, mut camera)) => {
            camera.is_active = true;
            if fresh {
                commands.entity(entity).insert(target);
            }
            entity
        }
        Err(_) => {
            let [r, g, b, _] = theme::BG.to_array();
            let camera = Camera {
                order: -200,
                clear_color: ClearColorConfig::Custom(Color::srgb_u8(r, g, b)),
                ..default()
            };
            let layer = RenderLayers::layer(LAYER);
            commands
                .spawn((StageCamera, Camera2d, camera, target, layer))
                .id()
        }
    };

    // every interface of the project, others are shown as theme or instance
    let known = |path: &String| {
        project
            .interfaces
            .iter()
            .any(|doc| doc.path.as_str() == path)
    };
    stage.docs.retain(|path, _| known(path));
    for other in &project.interfaces {
        if !stage.docs.contains_key(other.path.as_str()) {
            let handle = assets.reserve_handle();
            stage.docs.insert(other.path.as_str().to_owned(), handle);
        }
    }
    let state = (edit.forced, edit.node);
    let restyled = std::mem::replace(&mut stage.forced, state) != state;
    let rebound = std::mem::replace(&mut stage.device, edit.device) != edit.device;
    let sampled = |def: &UiDef| {
        let schema = project.schema.as_ref();
        values(def, &project.interfaces, schema, edit.device, &server)
    };
    let mut changed = false;
    for other in &project.interfaces {
        let handle = &stage.docs[other.path.as_str()];
        let own = other.path == doc.path;
        let same = assets.get(handle).is_some_and(|old| old.def == other.def);
        // a forced state is taken back by building the nodes again
        if same && !(own && restyled) {
            continue;
        }
        changed |= own;
        let _ = assets.insert(handle.id(), asset(other, &stage.docs, &server));
    }

    let size = wanted.as_vec2();
    let wanted = doc.def.scale_mode.scale(doc.def.reference, size);
    if (scale.0 - wanted).abs() > 1e-4 {
        scale.0 = wanted;
    }
    stage.scaled = true;
    shown.scale = wanted;

    let path = doc.path.as_str();
    let root = roots.single().ok();
    if stage.open.as_deref() != Some(path) || root.is_none() {
        for root in &roots {
            commands.entity(root).despawn();
        }
        stage.open = Some(path.to_owned());
        shown.rects.clear();
        commands.spawn((
            StageRoot,
            UiRoot {
                name: path.to_owned(),
                handle: stage.docs[path].clone(),
            },
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                top: px(0),
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            UiTargetCamera(camera),
            UiValuesOverride(sampled(&doc.def)),
            Pickable::IGNORE,
        ));
    } else if let (true, Some(root)) = (changed || rebound, root) {
        commands
            .entity(root)
            .insert(UiValuesOverride(sampled(&doc.def)));
    }
}

/// Puts the selected node into the state the toolbar asks for.
fn force(
    editor: Res<Editor>,
    roots: Query<Entity, With<StageRoot>>,
    nodes: Query<(
        Entity,
        &UiNode,
        Option<&Hovered>,
        Has<Pressed>,
        Has<InteractionDisabled>,
        Has<UiFocused>,
    )>,
    mut commands: Commands,
) {
    let edit = &editor.ui_edit;
    let (Some(selected), Ok(root)) = (edit.node, roots.single()) else {
        return;
    };
    if edit.forced == Forced::Normal {
        return;
    }
    for (entity, node, hovered, pressed, disabled, focused) in &nodes {
        if node.id != selected || node.interface != root {
            continue;
        }
        let mut entity = commands.entity(entity);
        if edit.forced == Forced::Focused {
            if !focused {
                entity.insert(UiFocused);
            }
            continue;
        }
        // picking takes the hover back whenever the pointer moves on
        if edit.forced != Forced::Disabled && !hovered.is_some_and(|hovered| hovered.0) {
            entity.insert(Hovered(true));
        }
        if edit.forced == Forced::Pressed && !pressed {
            entity.insert(Pressed);
        }
        if edit.forced == Forced::Disabled && !disabled {
            entity.insert(InteractionDisabled);
        }
    }
}

/// Reads where the nodes ended up. The old places stay until the nodes of
/// a rebuilt interface are laid out.
fn measure(
    mut editor: ResMut<Editor>,
    roots: Query<Entity, With<StageRoot>>,
    children: Query<&Children>,
    nodes: Query<(Option<&UiNode>, &ComputedNode, &UiGlobalTransform)>,
) {
    let Editor {
        ui_stage: shown,
        ui_edit: edit,
        project,
        ..
    } = editor.bypass_change_detection();
    let doc = (edit.doc.as_ref())
        .and_then(|name| project.interface(name))
        .map(|index| &project.interfaces[index]);
    let (Ok(root), Some(doc)) = (roots.single(), doc) else {
        return;
    };
    let mut rects = Vec::new();
    let mut open: Vec<(Entity, u8)> = Vec::new();
    let below = |entity: Entity, depth: u8, open: &mut Vec<(Entity, u8)>| {
        if let Ok(list) = children.get(entity) {
            // popped from the end, so the first child comes first
            open.extend(list.iter().rev().map(|child| (child, depth)));
        }
    };
    below(root, 0, &mut open);
    while let Some((entity, depth)) = open.pop() {
        let Ok((node, computed, transform)) = nodes.get(entity) else {
            continue;
        };
        let Some(node) = node.filter(|node| node.interface == root) else {
            below(entity, depth, &mut open);
            continue;
        };
        if depth > 0 {
            continue;
        }
        if computed.size.min_element() > 0.0 {
            rects.push((
                node.id,
                Rect::from_center_size(transform.translation, computed.size),
            ));
        }
        // the nodes of another interface are not ours to select
        let instance = (doc.def.node(node.id))
            .is_some_and(|def| matches!(def.widget, UiWidgetDef::Instance { .. }));
        below(entity, depth + u8::from(instance), &mut open);
    }
    if !rects.is_empty() || doc.def.nodes.is_empty() {
        shown.rects = rects;
    }
}
