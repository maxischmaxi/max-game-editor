//! Buttons, sliders, toggles and the looks of their states.

use bevy::ecs::system::EntityCommands;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::{Checked, InteractionDisabled, Pressed};
use bevy::ui_widgets::{Activate, SliderRange, SliderValue, ValueChange};
use mge_format::TemplatePart;

use super::UiAction;
use super::bind::Rebind;
use super::spawn::UiNode;
use super::values::{UiInItem, UiNumberFormat, UiValues, Values, render};

/// What fills a node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Fill {
    Color(Color),
    Image {
        image: Handle<Image>,
        tint: Color,
        /// Border of a nine-slice image in pixels, 0 stretches it.
        slice: f32,
    },
}

impl Fill {
    pub fn insert(&self, entity: &mut EntityCommands) {
        match self {
            Fill::Color(color) => {
                entity.insert(BackgroundColor(*color));
            }
            Fill::Image { image, tint, slice } => {
                let image_mode = if *slice > 0.0 {
                    NodeImageMode::Sliced(TextureSlicer {
                        border: BorderRect::all(*slice),
                        ..default()
                    })
                } else {
                    NodeImageMode::Stretch
                };
                entity.insert((
                    BackgroundColor(Color::NONE),
                    ImageNode {
                        image: image.clone(),
                        color: *tint,
                        image_mode,
                        ..default()
                    },
                ));
            }
        }
    }

    fn is_image(&self) -> bool {
        matches!(self, Fill::Image { .. })
    }
}

/// How a node is painted while nothing happens to it.
#[derive(Debug, Clone)]
pub(crate) struct Paint {
    pub background: Option<Fill>,
    pub border: Option<(f32, Color)>,
}

impl Paint {
    pub fn insert(&self, entity: &mut EntityCommands) {
        if let Some(background) = &self.background {
            background.insert(entity);
        }
        if let Some((_, color)) = self.border {
            entity.insert(BorderColor::all(color));
        }
    }
}

/// What a state changes about the paint of a node.
#[derive(Debug, Clone)]
pub(crate) struct StatePaint {
    pub background: Option<Fill>,
    pub border: Option<(f32, Color)>,
    pub text: Option<Color>,
    pub scale: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Shown {
    #[default]
    Normal,
    Hovered,
    Pressed,
    Disabled,
}

/// The looks a node takes while hovered, pressed or disabled.
#[derive(Component, Debug, Clone)]
pub(crate) struct StateLook {
    normal: Paint,
    hovered: Option<StatePaint>,
    pressed: Option<StatePaint>,
    disabled: Option<StatePaint>,
    shown: Shown,
    /// A state fills with an image, which has to go again afterwards.
    images: bool,
}

impl StateLook {
    pub fn new(
        normal: Paint,
        hovered: Option<StatePaint>,
        pressed: Option<StatePaint>,
        disabled: Option<StatePaint>,
    ) -> Self {
        let image = |state: &Option<StatePaint>| {
            let fill = state.as_ref().and_then(|state| state.background.as_ref());
            fill.is_some_and(Fill::is_image)
        };
        Self {
            images: image(&hovered) || image(&pressed) || image(&disabled),
            normal,
            hovered,
            pressed,
            disabled,
            shown: Shown::Normal,
        }
    }
}

/// A text with the colour it has while no state says otherwise.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct TextTint(pub Color);

/// Paints nodes by what the pointer does to them.
pub(crate) fn restyle(
    mut looks: Query<(
        Entity,
        &mut StateLook,
        Option<&Hovered>,
        Has<Pressed>,
        Has<InteractionDisabled>,
        &mut UiTransform,
    )>,
    children: Query<&Children>,
    mut texts: Query<(&TextTint, &mut TextColor)>,
    mut commands: Commands,
) {
    for (entity, mut look, hovered, pressed, disabled, mut transform) in &mut looks {
        let hovered = hovered.is_some_and(|hovered| hovered.0);
        // a state without a look falls back to the next weaker one
        let shown = if disabled {
            Shown::Disabled
        } else if pressed && look.pressed.is_some() {
            Shown::Pressed
        } else if hovered && look.hovered.is_some() {
            Shown::Hovered
        } else {
            Shown::Normal
        };
        if look.bypass_change_detection().shown == shown {
            continue;
        }
        look.shown = shown;
        let state = match shown {
            Shown::Normal => None,
            Shown::Hovered => look.hovered.as_ref(),
            Shown::Pressed => look.pressed.as_ref(),
            Shown::Disabled => look.disabled.as_ref(),
        };
        let background =
            (state.and_then(|state| state.background.as_ref())).or(look.normal.background.as_ref());
        let border = state.and_then(|state| state.border).or(look.normal.border);
        let mut node = commands.entity(entity);
        match background {
            Some(fill) => {
                if look.images && !fill.is_image() {
                    node.remove::<ImageNode>();
                }
                fill.insert(&mut node);
            }
            None => {
                if look.images {
                    node.remove::<ImageNode>();
                }
                node.insert(BackgroundColor(Color::NONE));
            }
        }
        let border = border.map_or(Color::NONE, |(_, color)| color);
        node.insert(BorderColor::all(border));
        let scale = Vec2::splat(state.and_then(|state| state.scale).unwrap_or(1.0));
        if transform.scale != scale {
            transform.scale = scale;
        }
        let tint = state.and_then(|state| state.text);
        let mut tinted = |entity: Entity| {
            if let Ok((base, mut color)) = texts.get_mut(entity) {
                let wanted = tint.unwrap_or(base.0);
                if color.0 != wanted {
                    color.0 = wanted;
                }
            }
        };
        tinted(entity);
        children.iter_descendants(entity).for_each(&mut tinted);
    }
}

/// A button that sends an action.
#[derive(Component, Debug, Clone)]
pub(crate) struct UiButton {
    pub action: String,
    pub argument: Vec<TemplatePart>,
    /// Seconds between two actions while held, 0 sends one per press.
    pub repeat: f32,
    pub held: f32,
}

fn action(
    button: &UiButton,
    item: Option<&UiInItem>,
    values: &UiValues,
    format: &UiNumberFormat,
) -> UiAction {
    let mut argument = String::new();
    render(&button.argument, values, item, &format.0, &mut argument);
    UiAction {
        name: button.action.clone(),
        argument,
        value: 0.0,
        item: item.map(|item| item.id.clone()).unwrap_or_default(),
    }
}

pub(crate) fn activate(
    event: On<Activate>,
    buttons: Query<(&UiNode, &UiButton, Option<&UiInItem>, Has<InteractionDisabled>)>,
    values: Values,
    format: Res<UiNumberFormat>,
    mut actions: MessageWriter<UiAction>,
) {
    let Ok((of, button, item, disabled)) = buttons.get(event.entity) else {
        return;
    };
    if !disabled && !button.action.is_empty() {
        actions.write(action(button, item, values.of(of.interface), &format));
    }
}

/// Sends the action of held buttons again and again.
pub(crate) fn repeat(
    mut buttons: Query<(
        &UiNode,
        &mut UiButton,
        Option<&UiInItem>,
        Has<Pressed>,
        Has<InteractionDisabled>,
    )>,
    time: Res<Time>,
    values: Values,
    format: Res<UiNumberFormat>,
    mut actions: MessageWriter<UiAction>,
) {
    for (of, mut button, item, pressed, disabled) in &mut buttons {
        if button.repeat <= 0.0 || button.action.is_empty() {
            continue;
        }
        if !pressed || disabled {
            if button.held != 0.0 {
                button.held = 0.0;
            }
            continue;
        }
        button.held += time.delta_secs();
        // the first one waits a little longer, like a held key
        let wait = button.repeat.max(0.02) + 0.3;
        while button.held >= wait {
            button.held -= button.repeat.max(0.02);
            actions.write(action(&button, item, values.of(of.interface), &format));
        }
    }
}

/// A slider that follows a number value and sends an action when moved.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundSlider {
    pub value: String,
    pub action: String,
}

/// The nodes a slider is painted with.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SliderParts {
    pub fill: Entity,
    pub thumb: Entity,
}

/// A toggle that follows a bool value and sends an action when switched.
#[derive(Component, Debug, Clone)]
pub(crate) struct BoundToggle {
    pub value: String,
    pub action: String,
}

/// The node that shows a toggle is on.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ToggleParts {
    pub mark: Entity,
}

pub(crate) fn slide(
    event: On<ValueChange<f32>>,
    sliders: Query<(&BoundSlider, Option<&UiInItem>, Has<InteractionDisabled>)>,
    mut actions: MessageWriter<UiAction>,
    mut commands: Commands,
) {
    let Ok((slider, item, disabled)) = sliders.get(event.source) else {
        return;
    };
    if disabled {
        return;
    }
    // without a value to follow the slider keeps what the player set
    if slider.value.is_empty() {
        commands
            .entity(event.source)
            .insert(SliderValue(event.value));
    }
    if !slider.action.is_empty() {
        actions.write(UiAction {
            name: slider.action.clone(),
            argument: String::new(),
            value: event.value,
            item: item.map(|item| item.id.clone()).unwrap_or_default(),
        });
    }
}

pub(crate) fn switch(
    event: On<ValueChange<bool>>,
    toggles: Query<(&BoundToggle, Option<&UiInItem>, Has<InteractionDisabled>)>,
    mut actions: MessageWriter<UiAction>,
    mut commands: Commands,
) {
    let Ok((toggle, item, disabled)) = toggles.get(event.source) else {
        return;
    };
    if disabled {
        return;
    }
    if toggle.value.is_empty() {
        let mut entity = commands.entity(event.source);
        if event.value {
            entity.insert(Checked);
        } else {
            entity.remove::<Checked>();
        }
    }
    if !toggle.action.is_empty() {
        actions.write(UiAction {
            name: toggle.action.clone(),
            argument: String::new(),
            value: if event.value { 1.0 } else { 0.0 },
            item: item.map(|item| item.id.clone()).unwrap_or_default(),
        });
    }
}

/// Moves sliders and toggles to the values they follow.
pub(crate) fn follow(
    sliders: Query<(
        Entity,
        &UiNode,
        &BoundSlider,
        &SliderValue,
        &SliderRange,
        Option<&UiInItem>,
    )>,
    toggles: Query<(Entity, &UiNode, &BoundToggle, Has<Checked>, Option<&UiInItem>)>,
    values: Values,
    rebind: Res<Rebind>,
    mut commands: Commands,
) {
    if !rebind.now {
        return;
    }
    for (entity, of, slider, shown, range, item) in &sliders {
        let values = values.of(of.interface);
        if slider.value.is_empty() {
            continue;
        }
        let Some(value) = values.number(&slider.value, item) else {
            continue;
        };
        let value = range.clamp(value as f32);
        if shown.0 != value {
            commands.entity(entity).insert(SliderValue(value));
        }
    }
    for (entity, of, toggle, checked, item) in &toggles {
        let values = values.of(of.interface);
        if toggle.value.is_empty() {
            continue;
        }
        let wanted = values.flag(&toggle.value, item);
        if wanted && !checked {
            commands.entity(entity).insert(Checked);
        } else if !wanted && checked {
            commands.entity(entity).remove::<Checked>();
        }
    }
}

/// Paints sliders and toggles by their state.
pub(crate) fn show(
    sliders: Query<
        (&SliderValue, &SliderRange, &SliderParts),
        Or<(Changed<SliderValue>, Changed<SliderRange>)>,
    >,
    toggles: Query<(Has<Checked>, &ToggleParts)>,
    mut nodes: Query<(&mut Node, &mut UiTransform)>,
) {
    for (value, range, parts) in &sliders {
        let part = range.thumb_position(value.0).clamp(0.0, 1.0) * 100.0;
        if let Ok((mut node, _)) = nodes.get_mut(parts.fill) {
            node.width = percent(part);
        }
        // the thumb stays inside the track at both ends
        if let Ok((mut node, mut transform)) = nodes.get_mut(parts.thumb) {
            node.left = percent(part);
            transform.translation.x = percent(-part);
        }
    }
    for (checked, parts) in &toggles {
        let display = if checked {
            Display::Flex
        } else {
            Display::None
        };
        if let Ok((mut node, _)) = nodes.get_mut(parts.mark)
            && node.display != display
        {
            node.display = display;
        }
    }
}
