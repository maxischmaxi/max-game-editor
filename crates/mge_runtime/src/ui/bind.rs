//! Keeps texts, flags, bars and lists in step with [`UiValues`].

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use mge_format::{TemplatePart, UiDirection, parse_template};

use super::spawn::{Inherit, MgeUi, UiNode, spawn_node};
use super::values::{UiInItem, UiNumberFormat, UiValues, UiValuesOverride, Values, render};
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
        for item in items {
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
    mut shown: Query<(&UiNode, &mut BoundText, &mut Text, Option<&UiInItem>)>,
    values: Values,
    format: Res<UiNumberFormat>,
    texts: Res<Texts>,
    rebind: Res<Rebind>,
    mut buffer: Local<String>,
) {
    if !rebind.now {
        return;
    }
    let stamp = Some((texts.revision(), texts.pseudo));
    for (of, mut bound, mut text, item) in &mut shown {
        if bound.seen != stamp {
            // the language changed, the text of the key is another one
            let bound = bound.bypass_change_detection();
            bound.parts = parse_template(&texts.resolve(&bound.written));
            bound.seen = stamp;
        }
        let values = values.of(of.interface);
        render(&bound.parts, values, item, &format.0, Some(&texts), &mut buffer);
        // writing an equal string would lay the text out again
        if text.0 != *buffer {
            text.0.clone_from(&buffer);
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
    bars: Query<(&UiNode, &BoundBar, Option<&UiInItem>)>,
    mut nodes: Query<&mut Node>,
    values: Values,
    rebind: Res<Rebind>,
) {
    if !rebind.now {
        return;
    }
    for (of, bar, item) in &bars {
        let part = values.of(of.interface).number(&bar.value, item).unwrap_or(0.0);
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
