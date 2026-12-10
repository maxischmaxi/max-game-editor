//! Loads interfaces and turns their nodes into entities.

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, LoadState};
use bevy::picking::Pickable;
use bevy::picking::hover::Hovered;
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::text::{EditableText, FontSize, FontSource, FontWeight};
use bevy::ui_widgets::{
    Button, Checkbox, ScrollArea, Slider, SliderRange, SliderStep, SliderThumb, SliderValue,
    TextInput,
};
use mge_format::{
    AssetRef, Rgba, UiAlign, UiCorner, UiDef, UiDirection, UiEdges, UiFill, UiJustify, UiLayoutDef,
    UiLookDef, UiNodeDef, UiScroll, UiSize, UiStateLook, UiTextAlign, UiTextLook, UiWidgetDef,
    has_placeholders, parse_template,
};

use super::bind::{BoundBar, BoundFlag, BoundImage, BoundList, BoundText, Glide, Rebind};
use super::fields::{BoundInput, TabLook, UiTab, UiTabs};
use super::motion::Moved;
use super::tooltip::Tip;
use super::values::UiInItem;
use super::widgets::{
    BoundColor, BoundSlider, BoundToggle, Fill, Paint, SliderParts, StateLook, StatePaint,
    TextTint, ToggleParts, UiButton, UiGlyph, UiSheetFrame,
};
use crate::ActiveWorld;
use crate::assets::{MgeLoadError, MgeWorld, read_document};
use crate::paths::{resolve, world_root};
use crate::sprite_anim::MgeSpriteSheet;

/// Interfaces show each other this deep at most.
const INSTANCE_DEPTH: u8 = 8;

/// A loaded interface with the files it uses.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct MgeUi {
    pub def: UiDef,
    pub images: HashMap<AssetRef, Handle<Image>>,
    pub sheets: HashMap<AssetRef, Handle<MgeSpriteSheet>>,
    pub fonts: HashMap<AssetRef, Handle<Font>>,
    pub theme: Option<Handle<MgeUi>>,
    pub instances: HashMap<AssetRef, Handle<MgeUi>>,
}

fn fill_image(fill: &Option<UiFill>, images: &mut Vec<AssetRef>) {
    if let Some(UiFill::Image { image, .. }) = fill {
        images.push(image.clone());
    }
}

fn state_image(state: &Option<Box<UiStateLook>>, images: &mut Vec<AssetRef>) {
    if let Some(state) = state {
        fill_image(&state.background, images);
    }
}

fn look_files(look: &UiLookDef, images: &mut Vec<AssetRef>, fonts: &mut Vec<AssetRef>) {
    fill_image(&look.background, images);
    state_image(&look.hovered, images);
    state_image(&look.pressed, images);
    state_image(&look.disabled, images);
    if let Some(font) = look.text.as_ref().and_then(|text| text.font.as_ref()) {
        fonts.push(font.clone());
    }
}

/// The files an interface shows.
#[derive(Debug, Clone, Default)]
pub struct UiFiles {
    pub images: Vec<AssetRef>,
    pub fonts: Vec<AssetRef>,
    /// The interfaces its instances show.
    pub interfaces: Vec<AssetRef>,
    /// The sprite sheets its images take frames from.
    pub sheets: Vec<AssetRef>,
}

impl UiFiles {
    pub fn of(def: &UiDef) -> Self {
        let mut files = Self::default();
        let Self {
            images,
            fonts,
            interfaces,
            sheets,
        } = &mut files;
        for style in &def.styles {
            look_files(&style.look, images, fonts);
        }
        for node in &def.nodes {
            look_files(&node.look, images, fonts);
            interfaces.extend(node.tooltip_ui.clone());
            match &node.widget {
                UiWidgetDef::Image {
                    sheet: Some(sheet), ..
                } => sheets.push(sheet.clone()),
                UiWidgetDef::Image { image, .. } => images.push(image.clone()),
                UiWidgetDef::Bar { fill, .. } => fill_image(&Some(fill.clone()), images),
                UiWidgetDef::Instance { ui } => interfaces.push(ui.clone()),
                _ => {}
            }
        }
        images.retain(|image| !image.0.is_empty());
        fonts.retain(|font| !font.0.is_empty());
        interfaces.retain(|other| !other.0.is_empty());
        sheets.retain(|sheet| !sheet.0.is_empty());
        files
    }
}

#[derive(TypePath, Default)]
pub struct MgeUiLoader;

impl AssetLoader for MgeUiLoader {
    type Asset = MgeUi;
    type Settings = ();
    type Error = MgeLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        ctx: &mut LoadContext<'_>,
    ) -> Result<MgeUi, MgeLoadError> {
        let mut def: UiDef = read_document(reader).await?;
        // a node id that comes twice makes a node its own child, the first
        // node with it stays
        if keep_first_ids(&mut def) {
            warn!(
                "{}: node ids that come twice, only the first is shown",
                ctx.path()
            );
        }
        let root = world_root(ctx.path());
        let own = ctx.path().clone_owned();
        let UiFiles {
            images,
            fonts,
            interfaces: mut others,
            sheets,
        } = UiFiles::of(&def);
        // an interface that shows itself would wait for itself
        others.retain(|other| resolve(&root, other) != own);
        let theme = (def.theme.as_ref())
            .filter(|theme| !theme.0.is_empty() && resolve(&root, theme) != own)
            .map(|theme| ctx.load(resolve(&root, theme)));
        Ok(MgeUi {
            sheets: (sheets.into_iter())
                .map(|sheet| (sheet.clone(), ctx.load(resolve(&root, &sheet))))
                .collect(),
            images: (images.into_iter())
                .map(|image| (image.clone(), ctx.load(resolve(&root, &image))))
                .collect(),
            fonts: (fonts.into_iter())
                .map(|font| (font.clone(), ctx.load(resolve(&root, &font))))
                .collect(),
            instances: (others.into_iter())
                .map(|other| (other.clone(), ctx.load(resolve(&root, &other))))
                .collect(),
            theme,
            def,
        })
    }

    fn extensions(&self) -> &[&str] {
        &["ui.ron", "ui.bin"]
    }
}

/// The interfaces of the active world by name. They stay loaded with it.
#[derive(Resource, Debug, Default)]
pub struct UiHandles(pub HashMap<String, Handle<MgeUi>>);

/// Loads what the world lists, again whenever the world changes.
pub(crate) fn collect(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    mut changes: MessageReader<AssetEvent<MgeWorld>>,
    mut handles: ResMut<UiHandles>,
    mut loaded: Local<Option<AssetId<MgeWorld>>>,
    server: Res<AssetServer>,
) {
    let Some(active) = active else {
        return;
    };
    let id = active.0.id();
    let changed = changes.read().any(|change| match change {
        AssetEvent::Modified { id: changed } => *changed == id,
        _ => false,
    });
    if *loaded == Some(id) && !changed {
        return;
    }
    let Some(world) = worlds.get(id) else {
        return;
    };
    *loaded = Some(id);
    let old = std::mem::take(&mut handles.0);
    let root = world_root(active.0.path().unwrap_or(&world.root));
    for document in &world.def.documents {
        if document.path.document_kind() != Some("ui") {
            continue;
        }
        let path = resolve(&root, &document.path);
        let handle = match old.get(&document.name) {
            Some(handle) if handle.path() == Some(&path) => handle.clone(),
            _ => server.load(path),
        };
        handles.0.insert(document.name.clone(), handle);
    }
}

/// A shown interface. Its nodes are spawned beneath once it is loaded and
/// again whenever its file changes.
#[derive(Component, Debug, Clone)]
#[require(Node)]
pub struct UiRoot {
    pub name: String,
    pub handle: Handle<MgeUi>,
}

/// The nodes of a root are there.
#[derive(Component)]
pub(crate) struct Built;

/// A node of an interface.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiNode {
    /// Id of the node in its document.
    pub id: u32,
    /// The [`UiRoot`] the node belongs to.
    pub interface: Entity,
}

/// An empty node the game fills, see [`super::Ui::slot`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct UiSlot;

/// What a node hands down to the nodes below it.
#[derive(Debug, Clone)]
pub(crate) struct Inherit {
    pub interface: Entity,
    pub opacity: f32,
    pub text: UiTextLook,
    pub item: Option<UiInItem>,
    /// Direction of the parent, it decides what `Fill` means.
    pub direction: UiDirection,
    pub depth: u8,
    /// The nodes are only looked at, the pointer goes through them.
    pub passive: bool,
}

pub(crate) fn color(rgba: Rgba, opacity: f32) -> Color {
    let [red, green, blue, alpha] = rgba.0;
    Color::LinearRgba(LinearRgba::new(red, green, blue, alpha * opacity))
}

fn edges(edges: UiEdges) -> UiRect {
    UiRect {
        left: px(edges.left),
        right: px(edges.right),
        top: px(edges.top),
        bottom: px(edges.bottom),
    }
}

fn limit(value: f32) -> Val {
    if value > 0.0 { px(value) } else { Val::Auto }
}

/// The node of a layout below a parent of the given direction.
pub fn node_of(layout: &UiLayoutDef, parent: UiDirection) -> (Node, UiTransform) {
    let mut node = Node {
        flex_direction: match layout.direction {
            UiDirection::Row => FlexDirection::Row,
            UiDirection::Column => FlexDirection::Column,
        },
        flex_wrap: if layout.wrap {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        },
        row_gap: px(layout.gap),
        column_gap: px(layout.gap),
        padding: edges(layout.padding),
        margin: edges(layout.margin),
        align_items: match layout.align {
            UiAlign::Start => AlignItems::FlexStart,
            UiAlign::Center => AlignItems::Center,
            UiAlign::End => AlignItems::FlexEnd,
            UiAlign::Stretch => AlignItems::Stretch,
        },
        justify_content: match layout.justify {
            UiJustify::Start => JustifyContent::FlexStart,
            UiJustify::Center => JustifyContent::Center,
            UiJustify::End => JustifyContent::FlexEnd,
            UiJustify::SpaceBetween => JustifyContent::SpaceBetween,
            UiJustify::SpaceAround => JustifyContent::SpaceAround,
        },
        min_width: limit(layout.min.x),
        min_height: limit(layout.min.y),
        max_width: limit(layout.max.x),
        max_height: limit(layout.max.y),
        overflow: match (layout.scroll, layout.clip) {
            (UiScroll::Vertical, _) => Overflow::scroll_y(),
            (UiScroll::Horizontal, _) => Overflow::scroll_x(),
            (UiScroll::None, true) => Overflow::clip(),
            (UiScroll::None, false) => Overflow::visible(),
        },
        ..default()
    };
    for (size, along) in [
        (layout.width, parent == UiDirection::Row),
        (layout.height, parent == UiDirection::Column),
    ] {
        let value = match size {
            UiSize::Auto => Val::Auto,
            UiSize::Px(pixels) => px(pixels),
            UiSize::Percent(part) => percent(part),
            UiSize::Fill(grow) if along => {
                node.flex_grow = grow.max(0.0);
                node.flex_basis = px(0);
                // lets a filling node get smaller than its content
                if parent == UiDirection::Row && layout.min.x <= 0.0 {
                    node.min_width = px(0);
                } else if parent == UiDirection::Column && layout.min.y <= 0.0 {
                    node.min_height = px(0);
                }
                Val::Auto
            }
            UiSize::Fill(_) => {
                node.align_self = AlignSelf::Stretch;
                Val::Auto
            }
        };
        if along == (parent == UiDirection::Row) {
            node.width = value;
        } else {
            node.height = value;
        }
    }
    let mut transform = UiTransform::IDENTITY;
    if let Some(anchor) = layout.anchor {
        use UiCorner::*;
        node.position_type = PositionType::Absolute;
        let offset = anchor.offset;
        match anchor.to {
            TopLeft | Left | BottomLeft => node.left = px(offset.x),
            TopRight | Right | BottomRight => node.right = px(offset.x),
            Top | Center | Bottom => {
                node.left = percent(50);
                node.margin.left = px(layout.margin.left + offset.x);
                transform.translation.x = percent(-50);
            }
        }
        match anchor.to {
            TopLeft | Top | TopRight => node.top = px(offset.y),
            BottomLeft | Bottom | BottomRight => node.bottom = px(offset.y),
            Left | Center | Right => {
                node.top = percent(50);
                node.margin.top = px(layout.margin.top + offset.y);
                transform.translation.y = percent(-50);
            }
        }
    }
    (node, transform)
}

/// Places a node without children by its own align and justify, which
/// have nothing else to act on. Stretch follows what the parent says.
pub fn place_self(node: &mut Node, layout: &UiLayoutDef, parent: UiDirection) {
    if layout.anchor.is_some() {
        return;
    }
    if node.align_self == AlignSelf::Auto {
        node.align_self = match layout.align {
            UiAlign::Start => AlignSelf::FlexStart,
            UiAlign::Center => AlignSelf::Center,
            UiAlign::End => AlignSelf::FlexEnd,
            UiAlign::Stretch => AlignSelf::Auto,
        };
    }
    // free space along the parent goes to the margins
    let (before, after) = match parent {
        UiDirection::Row => (&mut node.margin.left, &mut node.margin.right),
        UiDirection::Column => (&mut node.margin.top, &mut node.margin.bottom),
    };
    match layout.justify {
        UiJustify::Center => (*before, *after) = (Val::Auto, Val::Auto),
        UiJustify::End => *before = Val::Auto,
        _ => {}
    }
}

/// Whether a widget lays out children of the document.
fn holds_nodes(widget: &UiWidgetDef) -> bool {
    use UiWidgetDef::*;
    matches!(
        widget,
        Panel | Button { .. } | List { .. } | Tabs { .. } | Instance { .. } | Slot
    )
}

/// The documents a look can come from.
struct Source<'a> {
    ui: &'a MgeUi,
    theme: Option<&'a MgeUi>,
}

impl Source<'_> {
    fn image(&self, image: &AssetRef) -> Handle<Image> {
        let theme = self.theme.and_then(|theme| theme.images.get(image));
        self.ui
            .images
            .get(image)
            .or(theme)
            .cloned()
            .unwrap_or_default()
    }

    fn font(&self, font: &AssetRef) -> Handle<Font> {
        let theme = self.theme.and_then(|theme| theme.fonts.get(font));
        self.ui
            .fonts
            .get(font)
            .or(theme)
            .cloned()
            .unwrap_or_default()
    }

    fn look(&self, look: &UiLookDef) -> UiLookDef {
        self.ui
            .def
            .resolved(look, self.theme.map(|theme| &theme.def))
    }

    /// The look of a style, None when there is none of that name.
    fn style(&self, name: &str) -> Option<UiLookDef> {
        let named = |ui: &MgeUi| ui.def.styles.iter().any(|style| style.name == name);
        let known = named(self.ui) || self.theme.is_some_and(named);
        known.then(|| {
            self.look(&UiLookDef {
                style: name.to_owned(),
                ..default()
            })
        })
    }

    fn fill(&self, fill: &UiFill, opacity: f32) -> Fill {
        match fill {
            UiFill::Color(rgba) => Fill::Color(color(*rgba, opacity)),
            UiFill::Image { image, tint, slice } => Fill::Image {
                image: self.image(image),
                tint: color(*tint, opacity),
                slice: *slice,
            },
        }
    }

    fn state(&self, state: &Option<Box<UiStateLook>>, opacity: f32) -> Option<StatePaint> {
        let state = state.as_ref()?;
        Some(StatePaint {
            background: state
                .background
                .as_ref()
                .map(|fill| self.fill(fill, opacity)),
            border: (state.border).map(|border| (border.width, color(border.color, opacity))),
            text: state.text_color.map(|rgba| color(rgba, opacity)),
            scale: state.scale,
        })
    }

    fn text(&self, look: &UiTextLook, opacity: f32) -> (TextFont, TextColor, TextLayout) {
        let font = TextFont {
            font: match &look.font {
                Some(font) if !font.0.is_empty() => FontSource::Handle(self.font(font)),
                _ => FontSource::default(),
            },
            font_size: FontSize::Px(look.size),
            weight: if look.bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            ..default()
        };
        let justify = match look.align {
            UiTextAlign::Left => Justify::Left,
            UiTextAlign::Center => Justify::Center,
            UiTextAlign::Right => Justify::Right,
        };
        (
            font,
            TextColor(color(look.color, opacity)),
            TextLayout::justify(justify),
        )
    }
}

/// A node that is only painted, never in the way of the pointer.
fn part(commands: &mut Commands, parent: Entity, node: Node, fill: &Fill) -> Entity {
    let mut part = commands.spawn((node, Pickable::IGNORE, ChildOf(parent)));
    fill.insert(&mut part);
    part.id()
}

/// Spawns a node with everything below it.
pub(crate) fn spawn_node(
    commands: &mut Commands,
    assets: &Assets<MgeUi>,
    handle: &Handle<MgeUi>,
    def: &UiNodeDef,
    parent: Entity,
    inherit: &Inherit,
) -> Option<Entity> {
    let ui = assets.get(handle)?;
    let theme = ui.theme.as_ref().and_then(|theme| assets.get(theme));
    let source = Source { ui, theme };
    let look = source.look(&def.look);
    let opacity = inherit.opacity * look.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
    let text = look.text.clone().unwrap_or_else(|| inherit.text.clone());

    let (mut node, transform) = node_of(&def.layout, inherit.direction);
    if !holds_nodes(&def.widget) {
        place_self(&mut node, &def.layout, inherit.direction);
    }
    if let Some(border) = look.border {
        node.border = UiRect::all(px(border.width));
    }
    if let Some(radius) = look.radius {
        node.border_radius = BorderRadius::all(px(radius));
    }
    let paint = Paint {
        background: look
            .background
            .as_ref()
            .map(|fill| source.fill(fill, opacity)),
        border: (look.border).map(|border| (border.width, color(border.color, opacity))),
    };
    let painted = paint.background.is_some() || paint.border.is_some();

    let mut entity = commands.spawn((
        node,
        transform,
        UiNode {
            id: def.id,
            interface: inherit.interface,
        },
        Name::new(def.name.clone()),
        ChildOf(parent),
    ));
    let id = entity.id();
    if let Some(item) = &inherit.item {
        entity.insert(item.clone());
    }
    paint.insert(&mut entity);
    if def.layout.scroll != UiScroll::None {
        entity.insert((ScrollPosition::default(), ScrollArea));
    }
    let hovered = source.state(&look.hovered, opacity);
    let pressed = source.state(&look.pressed, opacity);
    let disabled = source.state(&look.disabled, opacity);
    let states = hovered.is_some() || pressed.is_some() || disabled.is_some();
    if states {
        entity.insert(StateLook::new(paint.clone(), hovered, pressed, disabled));
    }
    if !def.visible_if.is_empty() || !def.enabled_if.is_empty() {
        entity.insert(BoundFlag {
            visible: def.visible_if.clone(),
            enabled: def.enabled_if.clone(),
        });
    }
    let tip_ui = (def.tooltip_ui.as_ref()).and_then(|other| ui.instances.get(other));
    let tip = !def.tooltip.is_empty() || tip_ui.is_some();
    if tip {
        let style = source.style("tooltip");
        let look = style.as_ref().and_then(|style| style.text.clone());
        let look = look.unwrap_or(UiTextLook {
            size: 18.0,
            ..default()
        });
        let background = (style.as_ref())
            .and_then(|style| style.background.as_ref())
            .map(|fill| source.fill(fill, 1.0));
        entity.insert(Tip {
            written: def.tooltip.clone(),
            ui: tip_ui.cloned(),
            background: background.unwrap_or(Fill::Color(Color::srgba(0.05, 0.05, 0.07, 0.95))),
            radius: style.as_ref().and_then(|style| style.radius).unwrap_or(4.0),
            text: source.text(&look, 1.0),
        });
    }
    // what reacts to the pointer has to know it is there
    let mut wants_pointer = states || tip;
    let mut seen = painted;
    let mut children = true;
    // what a colour value paints, the node itself unless a widget says otherwise
    let mut tinted = (
        id,
        paint.background.as_ref().map_or(Color::NONE, Fill::color),
        false,
    );
    let glide = def.motion.glide;

    match &def.widget {
        UiWidgetDef::Panel => {}
        UiWidgetDef::Slot => {
            entity.insert(UiSlot);
        }
        UiWidgetDef::Text { text: written } => {
            entity.insert((
                Text::default(),
                source.text(&text, opacity),
                TextTint(color(text.color, opacity)),
            ));
            tinted = (id, color(text.color, opacity), true);
            if glide > 0.0 {
                entity.insert(Glide::new(glide, true));
            }
            // the text of a key depends on the language
            let parts = parse_template(mge_format::literal_text(written));
            if mge_format::text_key(written).is_some() || has_placeholders(&parts) {
                entity.insert(BoundText::new(written));
            } else {
                let literal: String = (parts.iter())
                    .filter_map(|part| match part {
                        mge_format::TemplatePart::Literal(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                entity.insert(Text::new(literal));
            }
        }
        UiWidgetDef::Image {
            image,
            tint,
            keep_aspect,
            action,
            sheet,
            frame,
            value,
        } => {
            seen = true;
            tinted = (id, color(*tint, opacity), false);
            if !value.is_empty() {
                entity.insert(BoundImage {
                    value: value.clone(),
                    fallback: source.image(image),
                    root: handle.path().map(world_root),
                });
            }
            if let Some(sheet) = (sheet.as_ref()).and_then(|sheet| source.ui.sheets.get(sheet)) {
                entity.insert(UiSheetFrame {
                    sheet: sheet.clone(),
                    frame: frame.clone(),
                    shown: false,
                });
            } else if !action.is_empty() {
                entity.insert(UiGlyph {
                    action: action.clone(),
                    root: handle.path().map(world_root),
                    tint: color(*tint, opacity),
                    shown: String::new(),
                });
            }
            entity.insert(ImageNode {
                image: source.image(image),
                color: color(*tint, opacity),
                image_mode: if *keep_aspect {
                    NodeImageMode::Auto
                } else {
                    NodeImageMode::Stretch
                },
                ..default()
            });
        }
        UiWidgetDef::Button {
            action,
            argument,
            repeat,
            shortcut,
        } => {
            (seen, wants_pointer) = (true, true);
            entity.insert((
                Button,
                UiButton {
                    action: action.clone(),
                    argument: parse_template(argument),
                    repeat: *repeat,
                    held: 0.0,
                    shortcut: shortcut.clone(),
                },
            ));
        }
        UiWidgetDef::Bar {
            value,
            fill,
            direction,
        } => {
            seen = true;
            let fill = source.fill(fill, opacity);
            // from the left, or from the bottom upwards
            let node = Node {
                position_type: PositionType::Absolute,
                left: px(0),
                bottom: px(0),
                width: percent(if *direction == UiDirection::Row {
                    0
                } else {
                    100
                }),
                height: percent(if *direction == UiDirection::Row {
                    100
                } else {
                    0
                }),
                ..default()
            };
            let rest = fill.color();
            let fill = part(entity.commands_mut(), id, node, &fill);
            tinted = (fill, rest, false);
            if glide > 0.0 {
                entity.insert(Glide::new(glide, false));
            }
            entity.insert(BoundBar {
                value: value.clone(),
                fill,
                direction: *direction,
            });
            children = false;
        }
        UiWidgetDef::List { items } => {
            let mut inherit = inherit.clone();
            inherit.opacity = opacity;
            inherit.text = text.clone();
            inherit.direction = def.layout.direction;
            let template = ui.def.children(Some(def.id)).next().map(|child| child.id);
            entity.insert(BoundList {
                items: items.clone(),
                source: handle.clone(),
                template,
                inherit,
                entries: Vec::new(),
            });
            children = false;
        }
        UiWidgetDef::Slider {
            value,
            min,
            max,
            step,
            action,
        } => {
            (seen, wants_pointer) = (true, true);
            let style = |name: &str, fallback: Color| {
                let fill = source.style(name).and_then(|look| look.background);
                fill.map_or(
                    Fill::Color(fallback.with_alpha(fallback.alpha() * opacity)),
                    |fill| source.fill(&fill, opacity),
                )
            };
            let fill = Node {
                position_type: PositionType::Absolute,
                left: px(0),
                top: px(0),
                height: percent(100),
                width: percent(0),
                ..default()
            };
            let fill = part(
                entity.commands_mut(),
                id,
                fill,
                &style("slider_fill", Color::srgba(1.0, 1.0, 1.0, 0.35)),
            );
            let thumb = Node {
                position_type: PositionType::Absolute,
                top: px(0),
                height: percent(100),
                width: px(16),
                ..default()
            };
            let thumb = part(
                entity.commands_mut(),
                id,
                thumb,
                &style("slider_thumb", Color::WHITE),
            );
            entity.commands_mut().entity(thumb).insert(SliderThumb);
            let (low, high) = (min.min(*max), max.max(*min));
            entity.insert((
                Slider::default(),
                SliderValue(low),
                SliderRange::new(low, high),
                SliderStep(if *step > 0.0 {
                    *step
                } else {
                    (high - low) / 100.0
                }),
                BoundSlider {
                    value: value.clone(),
                    action: action.clone(),
                },
                SliderParts { fill, thumb },
            ));
            children = false;
        }
        UiWidgetDef::Toggle { value, action } => {
            (seen, wants_pointer) = (true, true);
            let fill = source.style("toggle_mark").and_then(|look| look.background);
            let fill = fill.map_or(Fill::Color(Color::WHITE.with_alpha(opacity)), |fill| {
                source.fill(&fill, opacity)
            });
            let mark = Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: percent(20),
                top: percent(20),
                width: percent(60),
                height: percent(60),
                ..default()
            };
            let mark = part(entity.commands_mut(), id, mark, &fill);
            entity.insert((
                Checkbox,
                BoundToggle {
                    value: value.clone(),
                    action: action.clone(),
                },
                ToggleParts { mark },
            ));
            children = false;
        }
        UiWidgetDef::Input {
            value,
            placeholder,
            max,
            action,
            submit,
        } => {
            (seen, wants_pointer) = (true, true);
            children = false;
            let of = UiNode {
                id: def.id,
                interface: inherit.interface,
            };
            // what stands in the field while nothing is written
            let mut faint = source.text(&text, opacity);
            faint.1 = TextColor(color(text.color, opacity * 0.5));
            let hint = Node {
                position_type: PositionType::Absolute,
                ..default()
            };
            let commands = entity.commands_mut();
            let mut hint = commands.spawn((hint, faint, Pickable::IGNORE, of, ChildOf(id)));
            let parts = parse_template(mge_format::literal_text(placeholder));
            if mge_format::text_key(placeholder).is_some() || has_placeholders(&parts) {
                hint.insert((Text::default(), BoundText::new(placeholder)));
            } else {
                hint.insert(Text::new(mge_format::literal_text(placeholder)));
            }
            let hint = hint.id();
            if let Some(item) = &inherit.item {
                commands.entity(hint).insert(item.clone());
            }
            // a field measures itself, so it is a node of its own in this one
            let field = Node {
                flex_grow: 1.0,
                min_width: px(0),
                ..default()
            };
            let mut field = commands.spawn((
                field,
                TextInput,
                EditableText {
                    max_characters: (*max > 0).then_some(*max as usize),
                    ..default()
                },
                source.text(&text, opacity),
                of,
                BoundInput {
                    value: value.clone(),
                    action: action.clone(),
                    submit: submit.clone(),
                    written: String::new(),
                    placeholder: Some(hint),
                },
                ChildOf(id),
            ));
            if let Some(item) = &inherit.item {
                field.insert(item.clone());
            }
        }
        UiWidgetDef::Tabs { value, action } => {
            children = false;
            // a tab looks like its style, or plain when the theme has none
            let tab = |name: &str, fade: f32, back: f32| {
                let style = source.style(name);
                let look = (style.as_ref().and_then(|style| style.text.clone()))
                    .unwrap_or_else(|| text.clone());
                let fade = if style.is_some() { 1.0 } else { fade };
                let background = (style.as_ref())
                    .and_then(|style| style.background.as_ref())
                    .map(|fill| source.fill(fill, opacity));
                let plain = Fill::Color(Color::srgba(1.0, 1.0, 1.0, back * opacity));
                let border = style.as_ref().and_then(|style| style.border);
                let shown = TabLook {
                    paint: Paint {
                        background: background.or((style.is_none() && back > 0.0).then_some(plain)),
                        border: border.map(|border| (border.width, color(border.color, opacity))),
                    },
                    text: color(look.color, opacity * fade),
                };
                (style, look, shown)
            };
            let (style, label, rest) = tab("tab", 0.6, 0.0);
            let (_, _, active) = tab("tab_active", 1.0, 0.12);
            let along = def.layout.direction;
            let header = Node {
                // the buttons run across the way the node lays out
                flex_direction: match along {
                    UiDirection::Row => FlexDirection::Column,
                    UiDirection::Column => FlexDirection::Row,
                },
                flex_shrink: 0.0,
                // more tabs than fit go on in the next line
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(4),
                row_gap: px(4),
                ..default()
            };
            let button = Node {
                padding: UiRect::axes(px(12), px(6)),
                border: UiRect::all(px(style
                    .as_ref()
                    .and_then(|style| style.border)
                    .map_or(0.0, |border| border.width))),
                border_radius: BorderRadius::all(px(style
                    .as_ref()
                    .and_then(|style| style.radius)
                    .unwrap_or(4.0))),
                justify_content: JustifyContent::Center,
                ..default()
            };
            let hovered = style
                .as_ref()
                .and_then(|style| source.state(&style.hovered, opacity));
            let pressed = style
                .as_ref()
                .and_then(|style| source.state(&style.pressed, opacity));
            let disabled = style
                .as_ref()
                .and_then(|style| source.state(&style.disabled, opacity));
            let states = hovered.is_some() || pressed.is_some() || disabled.is_some();
            let mut below = inherit.clone();
            below.opacity = opacity;
            below.text = text.clone();
            below.direction = UiDirection::Column;

            let commands = entity.commands_mut();
            let header = commands.spawn((header, Pickable::IGNORE, ChildOf(id))).id();
            let (mut pages, mut buttons) = (Vec::new(), Vec::new());
            for (index, child) in ui.def.children(Some(def.id)).enumerate() {
                let mut pressable = commands.spawn((
                    button.clone(),
                    Button,
                    Hovered::default(),
                    UiNode {
                        id: def.id,
                        interface: inherit.interface,
                    },
                    Name::new(child.name.clone()),
                    ChildOf(header),
                ));
                let pressable_id = pressable.id();
                if states {
                    pressable.insert(StateLook::new(
                        rest.paint.clone(),
                        hovered.clone(),
                        pressed.clone(),
                        disabled.clone(),
                    ));
                }
                if let Some(item) = &inherit.item {
                    pressable.insert(item.clone());
                }
                let written = commands
                    .spawn((
                        Text::new(child.name.clone()),
                        source.text(&label, opacity),
                        TextTint(rest.text),
                        Pickable::IGNORE,
                        ChildOf(pressable_id),
                    ))
                    .id();
                // a child named after a key of the texts is a tab in every language
                let parts = parse_template(mge_format::literal_text(&child.name));
                if mge_format::text_key(&child.name).is_some() || has_placeholders(&parts) {
                    commands.entity(written).insert((
                        UiNode {
                            id: def.id,
                            interface: inherit.interface,
                        },
                        BoundText::new(&child.name),
                    ));
                }
                commands.entity(pressable_id).insert(UiTab {
                    tabs: id,
                    index,
                    name: child.name.clone(),
                    label: written,
                    rest: rest.clone(),
                    active: active.clone(),
                });
                let page = Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    min_width: px(0),
                    min_height: px(0),
                    display: if index == 0 {
                        Display::Flex
                    } else {
                        Display::None
                    },
                    ..default()
                };
                let page = commands.spawn((page, Pickable::IGNORE, ChildOf(id))).id();
                spawn_node(commands, assets, handle, child, page, &below);
                pages.push(page);
                buttons.push(pressable_id);
            }
            entity.insert(UiTabs {
                value: value.clone(),
                action: action.clone(),
                selected: 0,
                pages,
                buttons,
            });
        }
        UiWidgetDef::Instance { ui: other } => {
            children = false;
            if let Some(other) = ui.instances.get(other)
                && inherit.depth < INSTANCE_DEPTH
            {
                let mut inherit = inherit.clone();
                inherit.opacity = opacity;
                inherit.text = text.clone();
                inherit.direction = def.layout.direction;
                inherit.depth += 1;
                spawn_roots(entity.commands_mut(), assets, other, id, &inherit);
            }
        }
    }
    if !def.color.is_empty() {
        let (paints, rest, text) = tinted;
        entity.insert(BoundColor {
            value: def.color.clone(),
            opacity,
            rest,
            paints,
            text,
        });
    }
    let motion = &def.motion;
    if motion.appear.is_some() || motion.change.is_some() || motion.pulse.is_some() {
        entity.insert(Moved::new(motion, transform.translation));
    }
    if inherit.passive {
        entity.insert(Pickable::IGNORE);
    } else if wants_pointer {
        entity.insert(Hovered::default());
    } else if !seen || matches!(def.widget, UiWidgetDef::Text { .. }) {
        // empty containers and text never block the world behind them
        entity.insert(Pickable::IGNORE);
    }
    if children {
        let mut inherit = inherit.clone();
        inherit.opacity = opacity;
        inherit.text = text;
        inherit.direction = def.layout.direction;
        for child in ui.def.children(Some(def.id)) {
            spawn_node(commands, assets, handle, child, id, &inherit);
        }
    }
    Some(id)
}

/// Spawns the roots of an interface below `parent`.
pub(crate) fn spawn_roots(
    commands: &mut Commands,
    assets: &Assets<MgeUi>,
    handle: &Handle<MgeUi>,
    parent: Entity,
    inherit: &Inherit,
) {
    let Some(ui) = assets.get(handle) else {
        return;
    };
    for root in ui.def.children(None) {
        spawn_node(commands, assets, handle, root, parent, inherit);
    }
}

/// Whether an interface and everything it shows is there. What failed to
/// load counts as there, the rest is shown without it.
fn ready(
    handle: &Handle<MgeUi>,
    assets: &Assets<MgeUi>,
    server: &AssetServer,
    seen: &mut HashSet<AssetId<MgeUi>>,
) -> bool {
    if !seen.insert(handle.id()) {
        return true;
    }
    let Some(ui) = assets.get(handle) else {
        return matches!(server.get_load_state(handle), Some(LoadState::Failed(_)));
    };
    let mut others = ui.theme.iter().chain(ui.instances.values());
    others.all(|other| ready(other, assets, server, seen))
}

/// Spawns the nodes of roots whose interface arrived.
pub(crate) fn build(
    roots: Query<(Entity, &UiRoot), Without<Built>>,
    assets: Res<Assets<MgeUi>>,
    server: Res<AssetServer>,
    mut rebind: ResMut<Rebind>,
    mut commands: Commands,
) {
    for (entity, root) in &roots {
        if !assets.contains(&root.handle)
            || !ready(&root.handle, &assets, &server, &mut HashSet::default())
        {
            continue;
        }
        let inherit = Inherit {
            interface: entity,
            opacity: 1.0,
            text: UiTextLook::default(),
            item: None,
            direction: UiDirection::Column,
            depth: 0,
            passive: false,
        };
        spawn_roots(&mut commands, &assets, &root.handle, entity, &inherit);
        commands.entity(entity).insert(Built);
        rebind.wanted = true;
    }
}

/// Takes the nodes of every interface away when a file changed, `build`
/// brings them back.
pub(crate) fn reload(
    mut events: MessageReader<AssetEvent<MgeUi>>,
    roots: Query<Entity, (With<UiRoot>, With<Built>)>,
    mut commands: Commands,
) {
    let modified = |event: &AssetEvent<MgeUi>| matches!(event, AssetEvent::Modified { .. });
    if events.read().filter(|event| modified(event)).count() == 0 {
        return;
    }
    for root in &roots {
        commands
            .entity(root)
            .despawn_related::<Children>()
            .remove::<Built>();
    }
}

/// Drops nodes whose id came before, answers whether there were any.
fn keep_first_ids(def: &mut UiDef) -> bool {
    let mut ids = bevy::platform::collections::HashSet::new();
    let before = def.nodes.len();
    def.nodes.retain(|node| ids.insert(node.id));
    def.nodes.len() < before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_id_that_comes_twice_is_kept_once() {
        let mut def = UiDef::default();
        let first = 1;
        let node = mge_format::UiNodeDef {
            id: first,
            ..Default::default()
        };
        def.nodes.push(node.clone());
        def.nodes.push(node);
        assert!(keep_first_ids(&mut def));
        assert_eq!(def.nodes.len(), 1);
        assert_eq!(def.nodes[0].id, first);
        assert!(!keep_first_ids(&mut def));
    }

    #[test]
    fn a_node_without_children_places_itself() {
        let layout = UiLayoutDef {
            align: UiAlign::Center,
            justify: UiJustify::Center,
            ..Default::default()
        };
        let (mut node, _) = node_of(&layout, UiDirection::Column);
        place_self(&mut node, &layout, UiDirection::Column);
        assert_eq!(node.align_self, AlignSelf::Center);
        assert_eq!(
            (node.margin.top, node.margin.bottom),
            (Val::Auto, Val::Auto)
        );
        assert_ne!(node.margin.left, Val::Auto);

        // untouched layouts keep following the parent
        let plain = UiLayoutDef::default();
        let (mut node, _) = node_of(&plain, UiDirection::Row);
        let before = node.clone();
        place_self(&mut node, &plain, UiDirection::Row);
        assert_eq!(node, before);
    }
}
