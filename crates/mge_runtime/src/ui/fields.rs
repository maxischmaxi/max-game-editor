//! Text the player writes, and tabs.

use bevy::ecs::system::EntityCommands;
use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::{EditableText, TextEdit, TextEditChange, TextReadWriteMode};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::Activate;

use super::bind::Rebind;
use super::spawn::UiNode;
use super::values::{Found, UiInItem, UiValue, Values};
use super::widgets::{Paint, StateLook, TextTint};
use super::{Clicked, UiAction};

/// A text field that follows a text value and sends actions with what was
/// written.
#[derive(Component, Debug, Clone, Default)]
pub(crate) struct BoundInput {
    pub value: String,
    pub action: String,
    pub submit: String,
    /// What the field held when the game last heard of it.
    pub written: String,
    /// The text shown while the field is empty.
    pub placeholder: Option<Entity>,
}

/// Whether the player writes into a field: keys are letters then, they
/// neither move the focus nor play the game.
pub(crate) fn writing(focus: Option<Res<InputFocus>>, inputs: Query<(), With<BoundInput>>) -> bool {
    (focus.and_then(|focus| focus.get())).is_some_and(|entity| inputs.contains(entity))
}

fn told(name: &str, text: &str, item: Option<&UiInItem>) -> UiAction {
    UiAction {
        name: name.to_owned(),
        argument: text.to_owned(),
        value: text.chars().count() as f32,
        item: item.map(|item| item.id.clone()).unwrap_or_default(),
    }
}

/// Tells the game what was written.
pub(crate) fn written(
    event: On<TextEditChange>,
    mut inputs: Query<(&mut BoundInput, &EditableText, Option<&UiInItem>)>,
    mut actions: MessageWriter<UiAction>,
) {
    let Ok((mut input, text, item)) = inputs.get_mut(event.event_target()) else {
        return;
    };
    // the cursor moving is an edit as well
    let text = text.value().to_string();
    if text == input.written {
        return;
    }
    if !input.action.is_empty() {
        actions.write(told(&input.action, &text, item));
    }
    input.written = text;
}

/// Sends the action of Enter for the field that is written into.
pub(crate) fn submit(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    focus: Option<Res<InputFocus>>,
    inputs: Query<(
        &BoundInput,
        &EditableText,
        Option<&UiInItem>,
        &TextReadWriteMode,
    )>,
    mut actions: MessageWriter<UiAction>,
    mut clicks: MessageWriter<Clicked>,
) {
    let entered = keys.is_some_and(|keys| {
        keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter)
    });
    let focused = focus.and_then(|focus| focus.get());
    let Some(Ok((input, text, item, mode))) = focused.map(|entity| inputs.get(entity)) else {
        return;
    };
    let disabled = *mode != TextReadWriteMode::Editable;
    if entered && !disabled && !input.submit.is_empty() && !text.is_composing() {
        actions.write(told(&input.submit, &text.value().to_string(), item));
        clicks.write(Clicked);
    }
}

/// Writes the values fields follow into them, and shows what stands in
/// empty ones.
pub(crate) fn fields(
    mut inputs: Query<(
        &UiNode,
        &mut BoundInput,
        &mut EditableText,
        &mut TextReadWriteMode,
        &ChildOf,
        Option<&UiInItem>,
    )>,
    disabled: Query<Has<InteractionDisabled>>,
    mut nodes: Query<&mut Node>,
    values: Values,
    rebind: Res<Rebind>,
) {
    for (of, mut input, mut text, mut mode, holder, item) in &mut inputs {
        // the node the field is in is the one a flag disables
        let wanted = match disabled.get(holder.parent()) {
            Ok(true) => TextReadWriteMode::ReadOnly,
            _ => TextReadWriteMode::Editable,
        };
        if *mode != wanted {
            *mode = wanted;
        }
        if rebind.now && !input.value.is_empty() {
            let wanted = match values.of(of.interface).find(&input.value, item) {
                Some(Found::Value(UiValue::Text(wanted))) => Some(wanted.as_str()),
                _ => None,
            };
            // what the game answers with what was written changes nothing
            if let Some(wanted) = wanted.filter(|wanted| *wanted != input.written) {
                text.clear();
                text.queue_edit(TextEdit::Insert(wanted.into()));
                input.bypass_change_detection().written = wanted.to_owned();
            }
        }
        let display = if input.written.is_empty() && text.pending_edits.is_empty() {
            Display::Flex
        } else {
            Display::None
        };
        if let Some(mut node) = (input.placeholder).and_then(|entity| nodes.get_mut(entity).ok())
            && node.display != display
        {
            node.display = display;
        }
    }
}

/// A node that shows one of its children, picked with the buttons above them.
#[derive(Component, Debug, Clone, Default)]
pub(crate) struct UiTabs {
    pub value: String,
    pub action: String,
    pub selected: usize,
    /// The nodes that hold a child each, in their order.
    pub pages: Vec<Entity>,
    pub buttons: Vec<Entity>,
}

/// The button of one child of tabs.
#[derive(Component, Debug, Clone)]
pub(crate) struct UiTab {
    pub tabs: Entity,
    pub index: usize,
    /// The name of the child, the argument of the action.
    pub name: String,
    pub label: Entity,
    pub rest: TabLook,
    pub active: TabLook,
}

/// How a tab is painted.
#[derive(Debug, Clone)]
pub(crate) struct TabLook {
    pub paint: Paint,
    pub text: Color,
}

impl TabLook {
    fn insert(&self, entity: &mut EntityCommands) {
        self.paint.insert(entity);
        if self.paint.background.is_none() {
            entity.insert(BackgroundColor(Color::NONE));
        }
        if self.paint.border.is_none() {
            entity.insert(BorderColor::all(Color::NONE));
        }
    }
}

/// Opens the child of a pressed tab.
pub(crate) fn open(
    event: On<Activate>,
    buttons: Query<(&UiTab, Option<&UiInItem>, Has<InteractionDisabled>)>,
    mut tabs: Query<&mut UiTabs>,
    mut actions: MessageWriter<UiAction>,
    mut clicks: MessageWriter<Clicked>,
) {
    let Ok((tab, item, disabled)) = buttons.get(event.entity) else {
        return;
    };
    let Ok(mut tabs) = tabs.get_mut(tab.tabs) else {
        return;
    };
    if disabled {
        return;
    }
    // with a value to follow the game decides, and says so with the value
    if tabs.value.is_empty() && tabs.selected != tab.index {
        tabs.selected = tab.index;
    }
    if !tabs.action.is_empty() {
        actions.write(UiAction {
            name: tabs.action.clone(),
            argument: tab.name.clone(),
            value: tab.index as f32,
            item: item.map(|item| item.id.clone()).unwrap_or_default(),
        });
        clicks.write(Clicked);
    }
}

/// Moves tabs to the values they follow.
pub(crate) fn follow(
    mut tabs: Query<(&UiNode, &mut UiTabs, Option<&UiInItem>)>,
    values: Values,
    rebind: Res<Rebind>,
) {
    if !rebind.now {
        return;
    }
    for (of, mut tabs, item) in &mut tabs {
        if tabs.value.is_empty() {
            continue;
        }
        let Some(wanted) = values.of(of.interface).number(&tabs.value, item) else {
            continue;
        };
        let last = tabs.pages.len().saturating_sub(1);
        let wanted = (wanted.max(0.0).round() as usize).min(last);
        if tabs.selected != wanted {
            tabs.selected = wanted;
        }
    }
}

/// Shows the child tabs are on and paints their buttons.
pub(crate) fn show(
    tabs: Query<&UiTabs, Changed<UiTabs>>,
    buttons: Query<&UiTab>,
    mut nodes: Query<&mut Node>,
    mut looks: Query<&mut StateLook>,
    mut texts: Query<(&mut TextTint, &mut TextColor)>,
    mut commands: Commands,
) {
    for tabs in &tabs {
        for (index, page) in tabs.pages.iter().enumerate() {
            let display = if index == tabs.selected {
                Display::Flex
            } else {
                Display::None
            };
            if let Ok(mut node) = nodes.get_mut(*page)
                && node.display != display
            {
                node.display = display;
            }
        }
        for entity in &tabs.buttons {
            let Ok(tab) = buttons.get(*entity) else {
                continue;
            };
            let look = if tab.index == tabs.selected {
                &tab.active
            } else {
                &tab.rest
            };
            look.insert(&mut commands.entity(*entity));
            if let Ok(mut states) = looks.get_mut(*entity) {
                states.rest(look.paint.clone());
            }
            if let Ok((mut tint, mut color)) = texts.get_mut(tab.label) {
                tint.0 = look.text;
                color.0 = look.text;
            }
        }
    }
}
