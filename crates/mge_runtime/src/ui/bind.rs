//! Keeps texts, flags, bars and lists in step with [`UiValues`].

use bevy::asset::AssetPath;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use mge_format::{AssetRef, TemplatePart, UiDirection, UiEase, parse_template};
use mge_num::Big;

use super::motion::UiMotionEnabled;
use super::spawn::{Inherit, MgeUi, UiNode, spawn_node};
use super::values::{
    Found, UiInItem, UiNumberFormat, UiValue, UiValues, UiValuesOverride, Values, render_with,
};
use super::widgets::UiSheetFrame;
use crate::text::Texts;

/// Whether the bound nodes have to look at the values again.
#[derive(Resource, Debug, Default)]
pub(crate) struct Rebind {
    /// Nodes were spawned, the next pass has to run whatever the values say.
    pub wanted: bool,
    /// The pass of this frame runs.
    pub now: bool,
}

/// A text with placeholders or one that names a key.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundText {
    /// The text as the interface has it, the key included.
    written: String,
    parts: Vec<TemplatePart>,
    /// The texts the parts were made from.
    seen: Option<(u32, bool)>,
}

impl BoundText {
    pub fn new(written: &str) -> Self {
        Self {
            written: written.to_owned(),
            parts: Vec::new(),
            seen: None,
        }
    }
}

/// Big numbers in a text read like the ones of the interface.
pub(crate) fn numbers(format: Res<UiNumberFormat>, mut texts: ResMut<Texts>) {
    if format.is_changed() {
        texts.numbers = format.0;
    }
}

/// A node shown or enabled by bool values, an empty name is always true.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundFlag {
    pub visible: String,
    pub enabled: String,
}

/// A bar whose fill follows a number value in 0..=1.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundBar {
    pub value: String,
    pub fill: Entity,
    pub direction: UiDirection,
}

/// An image that follows an image value. A text value is the path of an
/// image, or the name of a frame while the image shows a sheet.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundImage {
    pub value: String,
    /// Shown while there is no value.
    pub fallback: Handle<Image>,
    /// Folder of the world the interface belongs to.
    pub root: Option<AssetPath<'static>>,
}

/// One number on its way to its value.
#[derive(Debug, Clone)]
struct Gliding {
    name: String,
    from: Big,
    to: Big,
    time: f32,
    shown: UiValue,
}

/// Numbers that take a moment to follow their values.
#[derive(Component, Debug, Clone)]
pub(crate) struct Glide {
    seconds: f32,
    /// Whole numbers stay whole on their way.
    whole: bool,
    numbers: Vec<Gliding>,
    active: bool,
}

impl Glide {
    pub fn new(seconds: f32, whole: bool) -> Self {
        Self {
            seconds,
            whole,
            numbers: Vec::new(),
            active: false,
        }
    }

    /// Sends the number of a name towards a value. What is not a number
    /// is shown as it is.
    fn aim(&mut self, name: &str, value: Option<&UiValue>, jump: bool) {
        let place = self.numbers.iter().position(|number| number.name == name);
        let Some(to) = value.and_then(UiValue::amount) else {
            if let Some(place) = place {
                self.numbers.swap_remove(place);
            }
            return;
        };
        let Some(value) = value else {
            return;
        };
        match place {
            Some(place) => {
                let number = &mut self.numbers[place];
                if number.to == to && !jump {
                    return;
                }
                number.from = number.shown.amount().unwrap_or(to);
                number.to = to;
                number.time = if jump { self.seconds } else { 0.0 };
                number.shown = if jump {
                    value.clone()
                } else {
                    number.shown.clone()
                };
                // the kind of the value decides how it is written
                if matches!(value, UiValue::Big(_)) != matches!(number.shown, UiValue::Big(_)) {
                    number.shown = value.clone();
                    number.time = self.seconds;
                }
                self.active |= !jump;
            }
            // the first value is simply there
            None => self.numbers.push(Gliding {
                name: name.to_owned(),
                from: to,
                to,
                time: self.seconds,
                shown: value.clone(),
            }),
        }
    }

    /// Moves the numbers on, false once all of them arrived.
    fn step(&mut self, delta: f32) -> bool {
        let mut active = false;
        for number in &mut self.numbers {
            if number.time >= self.seconds {
                continue;
            }
            number.time += delta;
            let done = number.time >= self.seconds;
            let at = UiEase::Out.at(number.time / self.seconds.max(1e-4));
            let mut now = if done {
                number.to
            } else {
                number.from + (number.to - number.from) * f64::from(at)
            };
            if self.whole && number.from.floor() == number.from && number.to.floor() == number.to {
                now = now.round();
            }
            number.shown = match number.shown {
                UiValue::Big(_) => UiValue::Big(now),
                _ => UiValue::Number(now.to_f64()),
            };
            active |= !done;
        }
        self.active = active;
        active
    }

    fn shown(&self, name: &str) -> Option<&UiValue> {
        let mut numbers = self.numbers.iter();
        numbers
            .find(|number| number.name == name)
            .map(|number| &number.shown)
    }
}

/// A node that repeats a template once per item of a list value.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundList {
    pub items: String,
    pub source: Handle<MgeUi>,
    pub template: Option<u32>,
    pub inherit: Inherit,
    /// The shown items by id, in order.
    pub entries: Vec<(String, Entity)>,
}

pub(crate) fn gate(
    values: Res<UiValues>,
    own: Query<Ref<UiValuesOverride>>,
    format: Res<UiNumberFormat>,
    texts: Res<Texts>,
    mut rebind: ResMut<Rebind>,
    mut seen: Local<Option<u64>>,
) {
    let revision = values.revision();
    let own = own.iter().any(|own| own.is_changed());
    let changed = format.is_changed() || texts.is_changed() || *seen != Some(revision);
    rebind.now = rebind.wanted || own || changed;
    rebind.wanted = false;
    *seen = Some(revision);
}

/// Adds and removes the nodes of list items. Items that stay keep their
/// nodes, so nothing flickers and held buttons stay held.
pub(crate) fn lists(
    mut lists: Query<(Entity, &mut BoundList)>,
    values: Values,
    assets: Res<Assets<MgeUi>>,
    mut rebind: ResMut<Rebind>,
    mut commands: Commands,
) {
    if !rebind.now {
        return;
    }
    for (entity, mut list) in &mut lists {
        let items = values.of(list.inherit.interface).list(&list.items);
        let same = items.len() == list.entries.len()
            && (items.iter().zip(&list.entries)).all(|(item, (id, _))| item.id == *id);
        if same {
            continue;
        }
        let template = list.template.and_then(|template| {
            let ui = assets.get(&list.source)?;
            ui.def.nodes.iter().find(|node| node.id == template)
        });
        let Some(template) = template else {
            continue;
        };
        let mut old: HashMap<String, Entity> = list.entries.drain(..).collect();
        let mut entries = Vec::with_capacity(items.len());
        // an id that comes twice is shown once
        let mut shown = bevy::platform::collections::HashSet::new();
        for item in items {
            if !shown.insert(item.id.as_str()) {
                continue;
            }
            let node = old.remove(&item.id).or_else(|| {
                let mut inherit = list.inherit.clone();
                inherit.item = Some(UiInItem {
                    list: list.items.clone(),
                    id: item.id.clone(),
                });
                rebind.wanted = true;
                spawn_node(
                    &mut commands,
                    &assets,
                    &list.source,
                    template,
                    entity,
                    &inherit,
                )
            });
            if let Some(node) = node {
                entries.push((item.id.clone(), node));
            }
        }
        for (_, gone) in old {
            commands.entity(gone).despawn();
        }
        let order: Vec<Entity> = entries.iter().map(|(_, node)| *node).collect();
        commands.entity(entity).replace_children(&order);
        list.entries = entries;
    }
}

pub(crate) fn texts(
    mut shown: Query<(
        &UiNode,
        &mut BoundText,
        &mut Text,
        Option<&UiInItem>,
        Option<&mut Glide>,
    )>,
    values: Values,
    format: Res<UiNumberFormat>,
    texts: Res<Texts>,
    rebind: Res<Rebind>,
    moving: Res<UiMotionEnabled>,
    time: Res<Time>,
    mut buffer: Local<String>,
) {
    let stamp = Some((texts.revision(), texts.pseudo));
    for (of, mut bound, mut text, item, mut glide) in &mut shown {
        // between two passes only the numbers on their way are written
        if !rebind.now && !glide.as_ref().is_some_and(|glide| glide.active) {
            continue;
        }
        if bound.seen != stamp {
            // the language changed, the text of the key is another one
            let bound = bound.bypass_change_detection();
            bound.parts = parse_template(&texts.resolve(&bound.written));
            bound.seen = stamp;
        }
        let values = values.of(of.interface);
        if let Some(glide) = &mut glide {
            let glide = glide.bypass_change_detection();
            if rebind.now {
                for part in &bound.parts {
                    let (TemplatePart::Value { name, .. } | TemplatePart::Plural { name, .. }) =
                        part
                    else {
                        continue;
                    };
                    let value = match values.find(name, item) {
                        Some(Found::Value(value)) => Some(value),
                        _ => None,
                    };
                    glide.aim(name, value, !moving.0);
                }
            }
            glide.step(time.delta_secs());
        }
        let glide = glide.as_deref();
        let find = |name: &str| match glide.and_then(|glide| glide.shown(name)) {
            Some(value) => Some(Found::Value(value)),
            None => values.find(name, item),
        };
        render_with(&bound.parts, &find, &format.0, Some(&texts), &mut buffer);
        // writing an equal string would lay the text out again
        if text.0 != *buffer {
            text.0.clone_from(&buffer);
        }
    }
}

/// Shows the images their values name.
pub(crate) fn images(
    mut shown: Query<(
        &UiNode,
        &BoundImage,
        &mut ImageNode,
        Option<&mut UiSheetFrame>,
        Option<&UiInItem>,
    )>,
    values: Values,
    rebind: Res<Rebind>,
    server: Res<AssetServer>,
) {
    if !rebind.now {
        return;
    }
    for (of, bound, mut image, sheet, item) in &mut shown {
        let found = match values.of(of.interface).find(&bound.value, item) {
            Some(Found::Value(value)) => Some(value),
            _ => None,
        };
        if let Some(mut sheet) = sheet {
            if let Some(UiValue::Text(frame)) = found
                && sheet.frame != *frame
            {
                sheet.frame.clone_from(frame);
                sheet.shown = false;
            }
            continue;
        }
        let wanted = match found {
            Some(UiValue::Image(handle)) => handle.clone(),
            Some(UiValue::Text(path)) if !path.is_empty() => match &bound.root {
                Some(root) => server.load(crate::paths::resolve(root, &AssetRef::new(path))),
                None => server.load(path.clone()),
            },
            _ => bound.fallback.clone(),
        };
        if image.image != wanted {
            image.image = wanted;
        }
    }
}

pub(crate) fn flags(
    mut nodes: Query<(
        Entity,
        &UiNode,
        &BoundFlag,
        &mut Node,
        Option<&UiInItem>,
        Has<InteractionDisabled>,
    )>,
    values: Values,
    rebind: Res<Rebind>,
    mut commands: Commands,
) {
    if !rebind.now {
        return;
    }
    for (entity, of, flag, mut node, item, disabled) in &mut nodes {
        let values = values.of(of.interface);
        let visible = flag.visible.is_empty() || values.flag(&flag.visible, item);
        let display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let enabled = flag.enabled.is_empty() || values.flag(&flag.enabled, item);
        if enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

pub(crate) fn bars(
    mut bars: Query<(&UiNode, &BoundBar, Option<&UiInItem>, Option<&mut Glide>)>,
    mut nodes: Query<&mut Node>,
    values: Values,
    rebind: Res<Rebind>,
    moving: Res<UiMotionEnabled>,
    time: Res<Time>,
) {
    for (of, bar, item, mut glide) in &mut bars {
        if !rebind.now && !glide.as_ref().is_some_and(|glide| glide.active) {
            continue;
        }
        let mut part = values
            .of(of.interface)
            .number(&bar.value, item)
            .unwrap_or(0.0);
        if let Some(glide) = &mut glide {
            let glide = glide.bypass_change_detection();
            if rebind.now {
                glide.aim(&bar.value, Some(&UiValue::Number(part)), !moving.0);
            }
            glide.step(time.delta_secs());
            part = glide
                .shown(&bar.value)
                .and_then(UiValue::amount)
                .map_or(part, Big::to_f64);
        }
        let part = if part.is_finite() {
            part.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let size = percent(part as f32 * 100.0);
        let Ok(mut node) = nodes.get_mut(bar.fill) else {
            continue;
        };
        let side = match bar.direction {
            UiDirection::Row => &mut node.bypass_change_detection().width,
            UiDirection::Column => &mut node.bypass_change_detection().height,
        };
        if *side != size {
            *side = size;
            node.set_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_glides_to_its_value() {
        let mut glide = Glide::new(1.0, true);
        glide.aim("gold", Some(&UiValue::Number(10.0)), false);
        // the first value is there at once
        assert!(!glide.step(0.1));
        assert_eq!(glide.shown("gold"), Some(&UiValue::Number(10.0)));
        glide.aim("gold", Some(&UiValue::Number(20.0)), false);
        assert!(glide.step(0.5));
        let Some(UiValue::Number(half)) = glide.shown("gold") else {
            panic!("a number stays a number");
        };
        assert!(*half > 10.0 && *half < 20.0 && half.fract() == 0.0);
        assert!(!glide.step(0.6));
        assert_eq!(glide.shown("gold"), Some(&UiValue::Number(20.0)));
        // what is not a number is left to the values
        glide.aim("gold", Some(&UiValue::Text("many".into())), false);
        assert_eq!(glide.shown("gold"), None);
    }

    #[test]
    fn a_jump_does_not_glide() {
        let mut glide = Glide::new(1.0, false);
        glide.aim("part", Some(&UiValue::Number(0.0)), true);
        glide.aim("part", Some(&UiValue::Number(1.0)), true);
        assert!(!glide.step(0.1));
        assert_eq!(glide.shown("part"), Some(&UiValue::Number(1.0)));
    }
}
