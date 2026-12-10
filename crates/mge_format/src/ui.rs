//! Interfaces of a game: hud, menus, shop lists.

use std::collections::{BTreeMap, HashMap, HashSet};

use bevy_math::Vec2;
use serde::{Deserialize, Serialize};

use crate::{AssetRef, Document, DocumentKind, PropertyValue, Rgba};

/// A tree of nodes the runtime shows with live values. File: `ui/<name>.ui.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiDef {
    /// Size the layout was designed for, the runtime scales to the window.
    pub reference: Vec2,
    pub scale_mode: UiScaleMode,
    /// Another interface whose styles are used when a name is not found here.
    pub theme: Option<AssetRef>,
    pub styles: Vec<UiStyleDef>,
    /// Flat, the order is the order of siblings.
    pub nodes: Vec<UiNodeDef>,
    /// Sample values the editor shows the interface with, not exported.
    pub preview: UiPreviewDef,
    /// The node a gamepad starts at, the first one that takes input if None.
    pub focus: Option<u32>,
}

/// Sample values by name. Lists are a `List` of `Struct`s with an "id" entry.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPreviewDef {
    pub values: BTreeMap<String, PropertyValue>,
}

/// What an interface reads a value as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiUsage {
    /// Written into a text with this format.
    Text(ValueFormat),
    Flag,
    Number,
    /// Items with the values the repeated nodes read.
    List {
        fields: Vec<UiBinding>,
    },
    Color,
    /// An image, or the path of one as a text.
    Image,
    /// Only watched for changes.
    Any,
}

/// A value an interface reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiBinding {
    pub name: String,
    pub usage: UiUsage,
}

fn bind(found: &mut Vec<UiBinding>, name: &str, usage: UiUsage) {
    let name = name.strip_prefix('!').unwrap_or(name);
    if name.is_empty() {
        return;
    }
    let Some(known) = found.iter_mut().find(|binding| binding.name == name) else {
        found.push(UiBinding {
            name: name.to_owned(),
            usage,
        });
        return;
    };
    // the first use decides, a text gives way to anything more telling
    let vague = match (&known.usage, &usage) {
        (UiUsage::List { .. }, _) => false,
        (_, UiUsage::List { .. }) => true,
        (UiUsage::Text(ValueFormat::Plain), UiUsage::Text(_)) => true,
        (UiUsage::Any, _) => true,
        (_, UiUsage::Any) => false,
        (UiUsage::Text(_), UiUsage::Flag | UiUsage::Number) => true,
        (UiUsage::Text(_), UiUsage::Color | UiUsage::Image) => true,
        _ => false,
    };
    if vague {
        known.usage = usage;
    }
}

impl Default for UiDef {
    fn default() -> Self {
        Self {
            reference: Vec2::new(1920.0, 1080.0),
            scale_mode: UiScaleMode::default(),
            theme: None,
            styles: Vec::new(),
            nodes: Vec::new(),
            preview: UiPreviewDef::default(),
            focus: None,
        }
    }
}

impl Document for UiDef {
    const KIND: DocumentKind = DocumentKind::Ui;
}

/// What of the window the reference size follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiScaleMode {
    /// Reference pixels are window pixels.
    None,
    #[default]
    Height,
    Width,
    /// The smaller of both.
    Fit,
}

impl UiScaleMode {
    /// The factor from reference pixels to those of a window.
    pub fn scale(self, reference: Vec2, window: Vec2) -> f32 {
        let by = window / reference.max(Vec2::ONE);
        let scale = match self {
            UiScaleMode::None => 1.0,
            UiScaleMode::Height => by.y,
            UiScaleMode::Width => by.x,
            UiScaleMode::Fit => by.x.min(by.y),
        };
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiNodeDef {
    /// Unique in the document, never reused.
    pub id: u32,
    /// None for a root.
    pub parent: Option<u32>,
    pub name: String,
    pub layout: UiLayoutDef,
    pub look: UiLookDef,
    pub widget: UiWidgetDef,
    /// Name of a bool value, the node leaves the layout while it is false.
    /// `!name` turns the value around.
    pub visible_if: String,
    /// Name of a bool value, the node is greyed out and inert while it is false.
    /// `!name` turns the value around.
    pub enabled_if: String,
    /// Shown while hovered, may hold placeholders.
    pub tooltip: String,
    /// An interface shown while hovered instead of the text. It reads the
    /// values this node reads, the ones of its list item included.
    pub tooltip_ui: Option<AssetRef>,
    /// Name of a colour value that replaces the colour of what the node
    /// draws: its text, its image, the fill of its bar, else its background.
    pub color: String,
    pub motion: UiMotionDef,
}

/// How a tween gets from its start to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiEase {
    Linear,
    /// Slow at the start.
    In,
    /// Slow at the end.
    #[default]
    Out,
    InOut,
    /// Goes past the end and comes back.
    Back,
}

impl UiEase {
    pub const ALL: [UiEase; 5] = [
        UiEase::Linear,
        UiEase::In,
        UiEase::Out,
        UiEase::InOut,
        UiEase::Back,
    ];

    /// How far a tween is after the share `at` of its time, both from zero to one.
    pub fn at(self, at: f32) -> f32 {
        let at = if at.is_finite() {
            at.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let left = 1.0 - at;
        match self {
            UiEase::Linear => at,
            UiEase::In => at * at * at,
            UiEase::Out => 1.0 - left * left * left,
            UiEase::InOut if at < 0.5 => 4.0 * at * at * at,
            UiEase::InOut => 1.0 - 4.0 * left * left * left,
            UiEase::Back => 1.0 - left * left * (2.70158 * left - 1.70158),
        }
    }
}

/// Where a node is while it is away from its place.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPose {
    /// Reference pixels, right and down.
    pub offset: Vec2,
    pub scale: f32,
    pub opacity: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
}

impl Default for UiPose {
    fn default() -> Self {
        Self {
            offset: Vec2::ZERO,
            scale: 1.0,
            opacity: 1.0,
            rotation: 0.0,
        }
    }
}

impl UiPose {
    /// The pose this far away from rest, 0 is rest and 1 the pose itself.
    pub fn weighted(self, weight: f32) -> UiPose {
        UiPose {
            offset: self.offset * weight,
            scale: 1.0 + (self.scale - 1.0) * weight,
            opacity: (1.0 + (self.opacity - 1.0) * weight).clamp(0.0, 1.0),
            rotation: self.rotation * weight,
        }
    }

    /// Both poses at once.
    pub fn and(self, other: UiPose) -> UiPose {
        UiPose {
            offset: self.offset + other.offset,
            scale: self.scale * other.scale,
            opacity: self.opacity * other.opacity,
            rotation: self.rotation + other.rotation,
        }
    }
}

/// A move between a pose and the place of a node.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiTween {
    pub pose: UiPose,
    pub seconds: f32,
    /// Seconds it waits in its pose first.
    pub delay: f32,
    pub ease: UiEase,
}

impl Default for UiTween {
    fn default() -> Self {
        Self {
            pose: UiPose::default(),
            seconds: 0.2,
            delay: 0.0,
            ease: UiEase::Out,
        }
    }
}

impl UiTween {
    /// The pose `time` seconds after it started in its pose and went to rest.
    pub fn settle(&self, time: f32) -> UiPose {
        let at = (time - self.delay.max(0.0)) / self.seconds.max(1e-4);
        self.pose.weighted(1.0 - self.ease.at(at))
    }

    /// The pose `time` seconds into swinging to its pose and back, over and over.
    pub fn swing(&self, time: f32) -> UiPose {
        let at = (time / self.seconds.max(1e-4)).rem_euclid(1.0);
        self.pose
            .weighted(self.ease.at(1.0 - (2.0 * at - 1.0).abs()))
    }

    /// Whether settling is over after `time` seconds.
    pub fn settled(&self, time: f32) -> bool {
        time >= self.delay.max(0.0) + self.seconds.max(0.0)
    }
}

/// What moves a node without the game doing anything.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiMotionDef {
    /// Starts in its pose when the node appears and settles.
    pub appear: Option<UiTween>,
    /// Name of a value, `change` plays whenever it changes.
    pub on: String,
    /// Jumps to its pose and settles.
    pub change: Option<UiTween>,
    /// Name of a bool value, `pulse` swings while it is true.
    /// `!name` turns the value around.
    pub pulse_if: String,
    /// Swings to its pose and back.
    pub pulse: Option<UiTween>,
    /// Seconds the numbers of a text and the fill of a bar take to follow
    /// their value, 0 jumps.
    pub glide: f32,
}

impl UiMotionDef {
    pub fn is_still(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiDirection {
    Row,
    #[default]
    Column,
}

/// Where children sit across the direction of their parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiAlign {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

/// Where children sit along the direction of their parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiJustify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum UiSize {
    /// As big as the content.
    #[default]
    Auto,
    /// Reference pixels.
    Px(f32),
    /// Of the parent.
    Percent(f32),
    /// A share of the room that is left.
    Fill(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiEdges {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl UiEdges {
    pub const fn all(value: f32) -> Self {
        Self {
            left: value,
            right: value,
            top: value,
            bottom: value,
        }
    }

    pub const fn axes(across: f32, down: f32) -> Self {
        Self {
            left: across,
            right: across,
            top: down,
            bottom: down,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiCorner {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// Pins a node to a place of its parent, outside the flow.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct UiAnchorDef {
    pub to: UiCorner,
    /// Towards the inside of the parent, from the center right and down.
    pub offset: Vec2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiScroll {
    #[default]
    None,
    Vertical,
    Horizontal,
}

/// Sizes are reference pixels.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLayoutDef {
    pub direction: UiDirection,
    pub wrap: bool,
    pub gap: f32,
    pub padding: UiEdges,
    pub margin: UiEdges,
    pub align: UiAlign,
    pub justify: UiJustify,
    pub width: UiSize,
    pub height: UiSize,
    /// Zero for none.
    pub min: Vec2,
    /// Zero for none.
    pub max: Vec2,
    pub anchor: Option<UiAnchorDef>,
    pub scroll: UiScroll,
    pub clip: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UiBorder {
    pub width: f32,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UiTextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiTextLook {
    pub size: f32,
    pub color: Rgba,
    pub font: Option<AssetRef>,
    pub bold: bool,
    pub align: UiTextAlign,
}

impl Default for UiTextLook {
    fn default() -> Self {
        Self {
            size: 24.0,
            color: Rgba::WHITE,
            font: None,
            bold: false,
            align: UiTextAlign::Left,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UiFill {
    Color(Rgba),
    /// `slice` above zero keeps a border of that many pixels unstretched.
    Image {
        image: AssetRef,
        tint: Rgba,
        slice: f32,
    },
}

/// How a widget looks while it is hovered, pressed or disabled.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiStateLook {
    pub background: Option<UiFill>,
    pub border: Option<UiBorder>,
    pub text_color: Option<Rgba>,
    pub scale: Option<f32>,
}

/// What is not set comes from the style, then from the style of the style.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiLookDef {
    /// Name of a style.
    pub style: String,
    pub background: Option<UiFill>,
    pub border: Option<UiBorder>,
    pub radius: Option<f32>,
    pub opacity: Option<f32>,
    pub text: Option<UiTextLook>,
    pub hovered: Option<Box<UiStateLook>>,
    pub pressed: Option<Box<UiStateLook>>,
    pub disabled: Option<Box<UiStateLook>>,
}

impl UiLookDef {
    /// Takes from `under` what is not set here.
    fn fill_from(&mut self, under: &UiLookDef) {
        fn take<T: Clone>(over: &mut Option<T>, under: &Option<T>) {
            if over.is_none() {
                *over = under.clone();
            }
        }
        take(&mut self.background, &under.background);
        take(&mut self.border, &under.border);
        take(&mut self.radius, &under.radius);
        take(&mut self.opacity, &under.opacity);
        take(&mut self.text, &under.text);
        take(&mut self.hovered, &under.hovered);
        take(&mut self.pressed, &under.pressed);
        take(&mut self.disabled, &under.disabled);
    }
}

/// A look with a name. Its own `style` names the style it builds on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiStyleDef {
    pub name: String,
    pub look: UiLookDef,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum UiWidgetDef {
    /// A container.
    #[default]
    Panel,
    Text {
        text: String,
    },
    /// With an input `action` it shows the glyph of what that is bound to
    /// instead, `ui/glyphs/<glyph>.png`, and nothing when that file is missing.
    Image {
        image: AssetRef,
        tint: Rgba,
        keep_aspect: bool,
        #[serde(default)]
        action: String,
        /// A sprite sheet to take `frame` from instead of `image`.
        #[serde(default)]
        sheet: Option<AssetRef>,
        #[serde(default)]
        frame: String,
        /// Name of an image value shown instead of `image` once it is set.
        /// A text value is the path of an image of the project.
        #[serde(default)]
        value: String,
    },
    /// Sends its action when pressed, again every `repeat` seconds while held
    /// when that is above zero. Children are its content. The input action
    /// named by `shortcut` presses it as well.
    Button {
        action: String,
        #[serde(default)]
        argument: String,
        #[serde(default)]
        repeat: f32,
        #[serde(default)]
        shortcut: String,
    },
    /// Filled by a number value from zero to one.
    Bar {
        value: String,
        fill: UiFill,
        #[serde(default)]
        direction: UiDirection,
    },
    /// Repeats its single child once per item of a list value.
    List {
        items: String,
    },
    Slider {
        value: String,
        min: f32,
        max: f32,
        #[serde(default)]
        step: f32,
        #[serde(default)]
        action: String,
    },
    Toggle {
        value: String,
        #[serde(default)]
        action: String,
    },
    /// A line of text the player writes. It shows the text value named by
    /// `value` when there is one, and sends `action` with what was written as
    /// the argument on every change, `submit` when Enter is pressed.
    Input {
        #[serde(default)]
        value: String,
        /// Shown while nothing is written.
        #[serde(default)]
        placeholder: String,
        /// Characters at most, 0 for as many as fit.
        #[serde(default)]
        max: u32,
        #[serde(default)]
        action: String,
        #[serde(default)]
        submit: String,
    },
    /// Shows one of its children at a time, under a row with a button for
    /// each that carries the child's name. The number value named by `value`
    /// picks the child when there is one, and `action` is sent with the
    /// position as the value and the name as the argument when a button is
    /// pressed. A name that is a key of the texts, as `#hud.shop`, is written
    /// in the language of the player. The buttons take the styles `tab` and
    /// `tab_active`.
    Tabs {
        #[serde(default)]
        value: String,
        #[serde(default)]
        action: String,
    },
    /// Shows another interface inside this node.
    Instance {
        ui: AssetRef,
    },
    /// Empty, the game fills it. Found by name.
    Slot,
}

/// What is wrong with an interface, nodes by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiProblem {
    DuplicateId {
        node: usize,
    },
    MissingParent {
        node: usize,
    },
    /// The node is its own ancestor.
    Cycle {
        node: usize,
    },
    /// A list repeats exactly one child.
    ListChildren {
        node: usize,
        found: usize,
    },
    UnknownStyle {
        node: usize,
    },
    /// A style builds on one that is not there.
    UnknownParentStyle {
        style: usize,
    },
    /// The node shows the interface it is part of.
    SelfInstance {
        node: usize,
    },
}

/// Styles build on each other this deep at most.
const STYLE_DEPTH: usize = 8;

impl UiDef {
    pub fn node(&self, id: u32) -> Option<&UiNodeDef> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// The nodes below `parent` in their order, the roots for None.
    pub fn children(&self, parent: Option<u32>) -> impl Iterator<Item = &UiNodeDef> {
        self.nodes.iter().filter(move |node| node.parent == parent)
    }

    /// An id no node has.
    pub fn free_id(&self) -> u32 {
        self.nodes
            .iter()
            .map(|node| node.id)
            .max()
            .map_or(1, |id| id + 1)
    }

    /// The ids of a node and everything below it.
    pub fn subtree(&self, id: u32) -> HashSet<u32> {
        let mut ids = HashSet::from([id]);
        loop {
            let before = ids.len();
            for node in &self.nodes {
                if node.parent.is_some_and(|parent| ids.contains(&parent)) {
                    ids.insert(node.id);
                }
            }
            if ids.len() == before {
                return ids;
            }
        }
    }

    /// Takes a node and everything below it out.
    pub fn remove(&mut self, id: u32) -> Vec<UiNodeDef> {
        if self.node(id).is_none() {
            return Vec::new();
        }
        let ids = self.subtree(id);
        let (taken, kept) = std::mem::take(&mut self.nodes)
            .into_iter()
            .partition(|node| ids.contains(&node.id));
        self.nodes = kept;
        taken
    }

    /// Moves a node with everything below it under `parent`, before its
    /// child number `at`, counted without the node. False when that would put
    /// the node below itself.
    pub fn reparent(&mut self, id: u32, parent: Option<u32>, at: usize) -> bool {
        if self.node(id).is_none() {
            return false;
        }
        if let Some(parent) = parent
            && (self.node(parent).is_none() || self.subtree(id).contains(&parent))
        {
            return false;
        }
        let mut block = self.remove(id);
        for node in &mut block {
            if node.id == id {
                node.parent = parent;
            }
        }
        let next = (self.nodes.iter().enumerate())
            .filter(|(_, node)| node.parent == parent)
            .nth(at)
            .map_or(self.nodes.len(), |(index, _)| index);
        self.nodes.splice(next..next, block);
        true
    }

    /// Adds nodes taken from an interface as the last children of `parent`,
    /// with new ids. Gives the ids of those that hang directly below it.
    pub fn graft(&mut self, nodes: Vec<UiNodeDef>, parent: Option<u32>) -> Vec<u32> {
        let mut free = self.free_id();
        let mut ids = HashMap::new();
        for node in &nodes {
            ids.entry(node.id).or_insert_with(|| {
                free += 1;
                free - 1
            });
        }
        let mut tops = Vec::new();
        for mut node in nodes {
            node.id = ids[&node.id];
            match node.parent.and_then(|parent| ids.get(&parent)) {
                Some(inner) if *inner != node.id => node.parent = Some(*inner),
                _ => {
                    node.parent = parent;
                    tops.push(node.id);
                }
            }
            self.nodes.push(node);
        }
        tops
    }

    /// Copies a node with everything below it, the copy follows the node.
    pub fn duplicate(&mut self, id: u32) -> Option<u32> {
        let parent = self.node(id)?.parent;
        let ids = self.subtree(id);
        let copy = (self.nodes.iter())
            .filter(|node| ids.contains(&node.id))
            .cloned()
            .collect();
        let place = self.children(parent).position(|node| node.id == id)?;
        let new = *self.graft(copy, parent).first()?;
        self.reparent(new, parent, place + 1);
        Some(new)
    }

    /// The list a node is repeated by, if any.
    fn list_above(&self, node: &UiNodeDef) -> Option<&str> {
        let mut parent = node.parent;
        for _ in 0..self.nodes.len() {
            let above = self.node(parent?)?;
            if let UiWidgetDef::List { items } = &above.widget {
                return Some(items);
            }
            parent = above.parent;
        }
        None
    }

    /// Every value the interface reads, in the order the nodes name them.
    pub fn bindings(&self) -> Vec<UiBinding> {
        self.bindings_with(&|_| None)
    }

    /// The same with what tooltip interfaces read, `other` finds them.
    pub fn bindings_with(
        &self,
        other: &dyn Fn(&AssetRef) -> Option<Vec<UiBinding>>,
    ) -> Vec<UiBinding> {
        let mut found = Vec::new();
        for node in &self.nodes {
            let mut uses = Vec::new();
            let template = |text: &str, uses: &mut Vec<UiBinding>| {
                for part in parse_template(text) {
                    match part {
                        TemplatePart::Value { name, format } => {
                            bind(uses, &name, UiUsage::Text(format));
                        }
                        TemplatePart::Plural { name, .. } => bind(uses, &name, UiUsage::Number),
                        TemplatePart::Literal(_) => {}
                    }
                }
            };
            template(&node.tooltip, &mut uses);
            bind(&mut uses, &node.visible_if, UiUsage::Flag);
            bind(&mut uses, &node.enabled_if, UiUsage::Flag);
            bind(&mut uses, &node.color, UiUsage::Color);
            bind(&mut uses, &node.motion.on, UiUsage::Any);
            bind(&mut uses, &node.motion.pulse_if, UiUsage::Flag);
            // a tooltip reads in the place of its node
            let mut lists = Vec::new();
            for binding in (node.tooltip_ui.as_ref())
                .and_then(other)
                .unwrap_or_default()
            {
                match binding.usage {
                    UiUsage::List { .. } => lists.push(binding),
                    usage => bind(&mut uses, &binding.name, usage),
                }
            }
            let mut own = Vec::new();
            let mut repeats = "";
            match &node.widget {
                UiWidgetDef::Text { text } => template(text, &mut own),
                UiWidgetDef::Button { argument, .. } => template(argument, &mut own),
                UiWidgetDef::Bar { value, .. } | UiWidgetDef::Slider { value, .. } => {
                    bind(&mut own, value, UiUsage::Number)
                }
                UiWidgetDef::Toggle { value, .. } => bind(&mut own, value, UiUsage::Flag),
                UiWidgetDef::Tabs { value, .. } => bind(&mut own, value, UiUsage::Number),
                UiWidgetDef::Input {
                    value, placeholder, ..
                } => {
                    bind(&mut own, value, UiUsage::Text(ValueFormat::default()));
                    template(placeholder, &mut own);
                }
                UiWidgetDef::Image { value, .. } => bind(&mut own, value, UiUsage::Image),
                UiWidgetDef::List { items } => repeats = items,
                _ => {}
            }
            uses.extend(own);
            for binding in lists {
                bind(&mut found, &binding.name, binding.usage);
            }
            let Some(list) = self.list_above(node).filter(|list| !list.is_empty()) else {
                for binding in uses {
                    bind(&mut found, &binding.name, binding.usage);
                }
                bind(&mut found, repeats, UiUsage::List { fields: Vec::new() });
                continue;
            };
            bind(&mut found, list, UiUsage::List { fields: Vec::new() });
            let known = found.iter_mut().find(|binding| binding.name == list);
            if let Some(UiUsage::List { fields }) = known.map(|binding| &mut binding.usage) {
                for binding in uses {
                    // every item has these two
                    if binding.name != "index" && binding.name != "id" {
                        bind(fields, &binding.name, binding.usage);
                    }
                }
            }
            bind(&mut found, repeats, UiUsage::List { fields: Vec::new() });
        }
        found
    }

    fn style<'a>(&'a self, theme: Option<&'a UiDef>, name: &str) -> Option<&'a UiStyleDef> {
        let own = self.styles.iter().find(|style| style.name == name);
        own.or_else(|| theme?.styles.iter().find(|style| style.name == name))
    }

    /// The look with everything its styles add, the first that sets a field
    /// wins: the look, its style, the style that one builds on.
    pub fn resolved(&self, look: &UiLookDef, theme: Option<&UiDef>) -> UiLookDef {
        let mut full = look.clone();
        let mut name = look.style.clone();
        for _ in 0..STYLE_DEPTH {
            if name.is_empty() {
                break;
            }
            let Some(style) = self.style(theme, &name) else {
                break;
            };
            full.fill_from(&style.look);
            name = style.look.style.clone();
        }
        full
    }

    /// `path` is the file of the interface, `theme` the document it names.
    pub fn problems(&self, path: &str, theme: Option<&UiDef>) -> Vec<UiProblem> {
        let mut problems = Vec::new();
        let mut seen = HashSet::new();
        let parents: HashMap<u32, Option<u32>> = self
            .nodes
            .iter()
            .map(|node| (node.id, node.parent))
            .collect();
        for (at, node) in self.nodes.iter().enumerate() {
            if !seen.insert(node.id) {
                problems.push(UiProblem::DuplicateId { node: at });
            }
            if node
                .parent
                .is_some_and(|parent| !parents.contains_key(&parent))
            {
                problems.push(UiProblem::MissingParent { node: at });
            }
            let mut above = node.parent;
            for _ in 0..self.nodes.len() {
                match above {
                    Some(id) if id == node.id => {
                        problems.push(UiProblem::Cycle { node: at });
                        break;
                    }
                    Some(id) => above = parents.get(&id).copied().flatten(),
                    None => break,
                }
            }
            match &node.widget {
                UiWidgetDef::List { .. } => {
                    let found = self.children(Some(node.id)).count();
                    if found != 1 {
                        problems.push(UiProblem::ListChildren { node: at, found });
                    }
                }
                UiWidgetDef::Instance { ui } if !path.is_empty() && ui.0 == path => {
                    problems.push(UiProblem::SelfInstance { node: at });
                }
                _ => {}
            }
            let style = &node.look.style;
            if !style.is_empty() && self.style(theme, style).is_none() {
                problems.push(UiProblem::UnknownStyle { node: at });
            }
        }
        for (at, style) in self.styles.iter().enumerate() {
            let parent = &style.look.style;
            if !parent.is_empty() && self.style(theme, parent).is_none() {
                problems.push(UiProblem::UnknownParentStyle { style: at });
            }
        }
        problems
    }
}

/// How a placeholder writes its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValueFormat {
    /// Numbers with up to two decimals, big numbers short.
    #[default]
    Plain,
    Short,
    Scientific,
    /// This many decimals.
    Decimals(u8),
    /// Seconds as `3m 20s`.
    Duration,
    /// A share as `25%`.
    Percent,
    Int,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplatePart {
    Literal(String),
    Value {
        name: String,
        format: ValueFormat,
    },
    /// `{count|one:# coin|other:# coins}`: the form of the category the
    /// number falls in, `#` in it is the number.
    Plural {
        name: String,
        format: ValueFormat,
        forms: Vec<(String, String)>,
    },
}

impl TemplatePart {
    /// Name of the value a placeholder shows.
    pub fn name(&self) -> Option<&str> {
        match self {
            TemplatePart::Literal(_) => None,
            TemplatePart::Value { name, .. } | TemplatePart::Plural { name, .. } => Some(name),
        }
    }
}

fn value_format(text: &str) -> ValueFormat {
    match text.trim() {
        "short" => ValueFormat::Short,
        "sci" => ValueFormat::Scientific,
        "duration" => ValueFormat::Duration,
        "percent" => ValueFormat::Percent,
        "int" => ValueFormat::Int,
        other => match other.split_once('.') {
            // `0.1` is one decimal, `0.00` two
            Some((_, decimals)) if !decimals.is_empty() => {
                ValueFormat::Decimals(decimals.len().min(12) as u8)
            }
            _ => ValueFormat::Plain,
        },
    }
}

/// Splits a text into what is written and the `{name}` and `{name:format}`
/// placeholders in it. `{{` and `}}` are braces.
pub fn parse_template(text: &str) -> Vec<TemplatePart> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut chars = text.chars().peekable();
    while let Some(letter) = chars.next() {
        match letter {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                literal.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                literal.push('}');
            }
            '{' => {
                let mut inside = String::new();
                let mut closed = false;
                for letter in chars.by_ref() {
                    if letter == '}' {
                        closed = true;
                        break;
                    }
                    inside.push(letter);
                }
                if !closed {
                    // a brace that never closes is just text
                    literal.push('{');
                    literal.push_str(&inside);
                    continue;
                }
                if !literal.is_empty() {
                    parts.push(TemplatePart::Literal(std::mem::take(&mut literal)));
                }
                let (value, forms) = match inside.split_once('|') {
                    Some((value, forms)) => (value, Some(forms)),
                    None => (inside.as_str(), None),
                };
                let (name, format) = match value.split_once(':') {
                    Some((name, format)) => (name, value_format(format)),
                    None => (value, ValueFormat::Plain),
                };
                let name = name.trim().to_owned();
                parts.push(match forms {
                    Some(forms) => TemplatePart::Plural {
                        name,
                        format,
                        forms: (forms.split('|'))
                            .filter_map(|form| form.split_once(':'))
                            .map(|(category, text)| (category.trim().to_owned(), text.to_owned()))
                            .collect(),
                    },
                    None => TemplatePart::Value { name, format },
                });
            }
            other => literal.push(other),
        }
    }
    if !literal.is_empty() {
        parts.push(TemplatePart::Literal(literal));
    }
    parts
}

/// Whether a text holds a placeholder.
pub fn has_placeholders(parts: &[TemplatePart]) -> bool {
    parts.iter().any(|part| part.name().is_some())
}
