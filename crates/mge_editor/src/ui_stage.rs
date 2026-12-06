//! Shows the open interface the way the game does: the runtime builds it
//! and a camera draws it into an image the canvas panel shows.

use std::collections::HashMap;

use bevy::{
    asset::AssetPath,
    camera::{ImageRenderTarget, RenderTarget, visibility::RenderLayers},
    picking::hover::Hovered,
    prelude::*,
    render::render_resource::TextureFormat,
    ui::{InteractionDisabled, Pressed, UiGlobalTransform, UiScale},
};
use bevy_egui::{EguiContexts, EguiTextureHandle, egui};
use mge_format::{AssetRef, PropertyValue, UiDef, UiUsage, UiWidgetDef};
use mge_runtime::ui::{
    MgeUi, UiFiles, UiItem, UiNode, UiRoot, UiValue, UiValues, UiValuesOverride,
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
        .add_systems(Update, (stage, force, measure).chain());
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

fn value(value: &PropertyValue) -> Option<UiValue> {
    Some(match value {
        PropertyValue::Bool(on) => UiValue::Bool(*on),
        PropertyValue::Int(number) => UiValue::Number(*number as f64),
        PropertyValue::Float(number) => UiValue::Number(*number),
        PropertyValue::Big(number) => UiValue::Big(*number),
        PropertyValue::String(text) => UiValue::Text(text.clone()),
        _ => return None,
    })
}

/// The samples of an interface as the values its nodes read.
pub fn values(def: &UiDef) -> UiValues {
    let mut values = UiValues::default();
    for (binding, sample) in ui_edit::preview_values(def) {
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
                        if let Some(field) = value(field) {
                            shown.values.insert(name.clone(), field);
                        }
                    }
                    Some(shown)
                };
                values.set_list(&binding.name, items.iter().filter_map(item).collect());
            }
            _ => {
                if let Some(sample) = value(&sample) {
                    values.set(&binding.name, sample);
                }
            }
        }
    }
    values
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
            UiValuesOverride(values(&doc.def)),
            Pickable::IGNORE,
        ));
    } else if let (true, Some(root)) = (changed, root) {
        commands
            .entity(root)
            .insert(UiValuesOverride(values(&doc.def)));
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
    for (entity, node, hovered, pressed, disabled) in &nodes {
        if node.id != selected || node.interface != root {
            continue;
        }
        let mut entity = commands.entity(entity);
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
