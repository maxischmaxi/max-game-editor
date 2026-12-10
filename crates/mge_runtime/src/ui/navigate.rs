//! Input actions in interfaces: hints of what is bound, shortcuts of
//! buttons, a focus for gamepad and keyboard, and the helpers of a screen
//! that rebinds.
//!
//! Every action is a value: `{@jump}` in a text shows what jump is bound
//! to on the device in use, `@jump.glyph` is the name of its glyph.

use bevy::input::mouse::{AccumulatedMouseMotion, MouseButton};
use bevy::prelude::*;
use bevy::ui::{Checked, InteractionDisabled, UiGlobalTransform};
use bevy::ui_widgets::{Activate, SliderRange, SliderStep, SliderValue, ValueChange};

use super::UiAction;
use super::fields::{BoundInput, UiTab};
use super::screens::{Shown, Ui};
use super::spawn::{MgeUi, UiNode, UiRoot};
use super::values::{UiItem, UiValues};
use super::widgets::{BoundSlider, BoundToggle, UiButton, UiFlash, UiFocused};
use crate::input::{ActionKind, Actions, Bindings, Device, Rebind, UI_ACCEPT, UI_BACK, UI_MOVE};
use bevy::input_focus::InputFocus;

/// Name of the list [`publish_bindings`] fills.
pub const BINDINGS: &str = "bindings";
/// Action of a button that rebinds, its argument is `<action>:<slot>`.
pub const REBIND: &str = "rebind";
/// Action of a button that brings the bindings of the game back, of one
/// input action when the argument names it.
pub const RESET_BINDINGS: &str = "reset_bindings";

/// Seconds a held direction waits before it repeats, and between repeats.
const DELAY: f32 = 0.35;
const REPEAT: f32 = 0.12;
/// Seconds a button looks pressed that was pressed without a pointer.
const FLASH: f32 = 0.1;
/// Steps a slider without a step takes from end to end.
const SLIDER_STEPS: f32 = 20.0;

/// How interfaces are driven without a mouse.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct UiNavigation {
    /// Whether [`UI_BACK`] takes the top screen away.
    pub back_closes: bool,
    /// Folder of the glyph images below the world, `<glyph>.png` each.
    pub glyphs: String,
}

impl Default for UiNavigation {
    fn default() -> Self {
        Self {
            back_closes: true,
            glyphs: "ui/glyphs".to_owned(),
        }
    }
}

/// The node of the top screen that gamepad and keyboard point at.
#[derive(Resource, Debug, Default)]
pub struct UiFocus {
    entity: Option<Entity>,
    /// The screen the focus is in.
    screen: Option<Entity>,
    /// Whether the keyboard moved it last, a gamepad shows it anyway.
    keys: bool,
    held: Held,
}

impl UiFocus {
    /// The focused node, also while the focus is not shown.
    pub fn entity(&self) -> Option<Entity> {
        self.entity
    }
}

/// Turns a held direction into steps.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Held {
    direction: IVec2,
    wait: f32,
}

impl Held {
    /// The step to take now, if any.
    pub fn step(&mut self, direction: IVec2, dt: f32) -> Option<IVec2> {
        if direction == IVec2::ZERO {
            *self = Self::default();
            return None;
        }
        if direction != self.direction {
            *self = Self {
                direction,
                wait: DELAY,
            };
            return Some(direction);
        }
        self.wait -= dt;
        if self.wait > 0.0 {
            return None;
        }
        self.wait += REPEAT;
        Some(direction)
    }
}

/// Stick to one of four directions in screen space, y down.
pub(crate) fn direction(stick: Vec2) -> IVec2 {
    if stick.length() < 0.5 {
        IVec2::ZERO
    } else if stick.x.abs() > stick.y.abs() {
        IVec2::new(stick.x.signum() as i32, 0)
    } else {
        IVec2::new(0, -stick.y.signum() as i32)
    }
}

/// The rect to go to from `from`: the nearest one that lies in the
/// direction, those straight ahead before those off to the side.
pub(crate) fn nearest(from: Rect, direction: IVec2, rects: &[Rect]) -> Option<usize> {
    let direction = direction.as_vec2();
    let side = direction.perp();
    let mut best: Option<(usize, f32)> = None;
    for (index, rect) in rects.iter().enumerate() {
        let offset = rect.center() - from.center();
        let ahead = offset.dot(direction);
        if ahead <= 0.5 {
            continue;
        }
        // how far the two miss each other across the direction
        let reach = (rect.half_size() + from.half_size()).dot(side.abs());
        let beside = (offset.dot(side).abs() - reach).max(0.0);
        let cost = ahead + 0.1 * offset.dot(side).abs() + 4.0 * beside;
        if best.is_none_or(|(_, least)| cost < least) {
            best = Some((index, cost));
        }
    }
    best.map(|(index, _)| index)
}

/// Screens cover the game: its actions are up while one is shown.
pub(crate) fn cover(
    shown: Res<Shown>,
    mut actions: ResMut<Actions>,
    focus: Option<Res<InputFocus>>,
    inputs: Query<(), With<BoundInput>>,
) {
    // so are they while the player writes: keys are letters then
    let writing = (focus.and_then(|focus| focus.get())).is_some_and(|field| inputs.contains(field));
    actions
        .bypass_change_detection()
        .cover(shown.top().is_some() || writing);
}

type Focusable = (
    Entity,
    &'static UiNode,
    &'static ComputedNode,
    &'static UiGlobalTransform,
    Has<InteractionDisabled>,
    Option<&'static BoundSlider>,
    Option<&'static BoundToggle>,
);

/// Moves the focus of the top screen and presses what it is on.
pub(crate) fn navigate(
    mut ui: Ui,
    mut focus: ResMut<UiFocus>,
    mut actions: ResMut<Actions>,
    navigation: Res<UiNavigation>,
    time: Res<Time>,
    nodes: Query<
        Focusable,
        Or<(
            With<UiButton>,
            With<BoundSlider>,
            With<BoundToggle>,
            With<UiTab>,
        )>,
    >,
    sliders: Query<(&SliderValue, &SliderRange, Option<&SliderStep>)>,
    checked: Query<Has<Checked>>,
    roots: Query<&UiRoot>,
    interfaces: Res<Assets<MgeUi>>,
    marked: Query<Entity, With<UiFocused>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    mut commands: Commands,
) {
    let focus = focus.bypass_change_detection();
    let actions = actions.bypass_change_detection();
    let screen = ui.top_root();
    let show = |commands: &mut Commands, focus: &UiFocus, visible: bool| {
        let wanted = focus.entity.filter(|_| visible);
        for entity in marked.iter().filter(|entity| Some(*entity) != wanted) {
            commands.entity(entity).try_remove::<UiFocused>();
        }
        if let Some(entity) = wanted.filter(|entity| !marked.contains(*entity)) {
            commands.entity(entity).try_insert(UiFocused);
        }
    };
    if screen != focus.screen {
        // a screen that just came does not take the press that opened it
        *focus = UiFocus {
            screen,
            ..default()
        };
        show(&mut commands, focus, false);
        return;
    }
    let Some(screen) = screen else {
        return;
    };

    let pointed = mouse.is_some_and(|mouse| mouse.get_just_pressed().next().is_some())
        || motion.is_some_and(|motion| motion.delta != Vec2::ZERO);
    if pointed {
        focus.keys = false;
    }

    // what can be focused, in the order it is read
    let mut found: Vec<(Entity, Rect, u32)> = (nodes.iter())
        .filter(|(_, of, node, _, disabled, ..)| {
            of.interface == screen && !disabled && node.size.min_element() > 0.0
        })
        .map(|(entity, of, node, place, ..)| {
            let rect = Rect::from_center_size(place.translation, node.size);
            (entity, rect, of.id)
        })
        .collect();
    found.sort_by(|a, b| {
        let key = |rect: &Rect| (rect.min.y.round() as i32, rect.min.x.round() as i32);
        key(&a.1).cmp(&key(&b.1))
    });
    let at = |entity: Option<Entity>| found.iter().position(|(other, ..)| Some(*other) == entity);
    if at(focus.entity).is_none() {
        let first = (roots.get(screen).ok())
            .and_then(|root| interfaces.get(&root.handle))
            .and_then(|ui| ui.def.focus)
            .and_then(|id| found.iter().find(|(_, _, node)| *node == id))
            .or(found.first());
        focus.entity = first.map(|(entity, ..)| *entity);
    }

    let step = (focus.held).step(direction(actions.stick(UI_MOVE)), time.delta_secs());
    if let (Some(step), Some(now)) = (step, at(focus.entity)) {
        focus.keys = actions.device() == Device::KeyboardMouse;
        let (entity, from, _) = found[now];
        let slider = sliders.get(entity).ok().filter(|_| step.x != 0);
        if let Some((value, range, by)) = slider {
            let by = by.map_or(range.span() / SLIDER_STEPS, |by| by.0);
            commands.trigger(ValueChange {
                source: entity,
                value: range.clamp(value.0 + by * step.x as f32),
                is_final: true,
            });
        } else {
            let rects: Vec<Rect> = found.iter().map(|(_, rect, _)| *rect).collect();
            if let Some(next) = nearest(from, step, &rects) {
                focus.entity = Some(found[next].0);
            }
        }
    }

    let visible = actions.device() == Device::Gamepad || focus.keys;
    if let Some(entity) = focus.entity.filter(|_| visible)
        && actions.just_pressed(UI_ACCEPT)
    {
        actions.consume(UI_ACCEPT);
        let (.., slider, toggle) = nodes.get(entity).expect("the focus is one of them");
        if toggle.is_some() {
            commands.trigger(ValueChange {
                source: entity,
                value: !checked.get(entity).unwrap_or(false),
                is_final: true,
            });
        } else if slider.is_none() {
            commands.trigger(Activate { entity });
            commands.entity(entity).try_insert(UiFlash(FLASH));
        }
    }
    if navigation.back_closes && actions.just_pressed(UI_BACK) {
        actions.consume(UI_BACK);
        ui.pop();
    }
    show(&mut commands, focus, visible);
}

/// Presses the buttons whose shortcut was just pressed. Below a screen
/// only the buttons of that screen listen.
pub(crate) fn shortcuts(
    buttons: Query<(
        Entity,
        &UiNode,
        &UiButton,
        &ComputedNode,
        Has<InteractionDisabled>,
    )>,
    shown: Res<Shown>,
    actions: Res<Actions>,
    mut commands: Commands,
) {
    let screen = shown.top();
    for (entity, of, button, node, disabled) in &buttons {
        let heard = screen.is_none_or(|screen| screen == of.interface);
        let seen = node.size.min_element() > 0.0;
        if !button.shortcut.is_empty()
            && heard
            && seen
            && !disabled
            && actions.just_pressed(&button.shortcut)
        {
            commands.trigger(Activate { entity });
            commands.entity(entity).try_insert(UiFlash(FLASH));
        }
    }
}

/// Writes what every action is bound to into the values.
pub(crate) fn publish(
    actions: Res<Actions>,
    mut values: ResMut<UiValues>,
    mut seen: Local<Option<u32>>,
) {
    if *seen == Some(actions.revision()) {
        return;
    }
    *seen = Some(actions.revision());
    for def in actions.defs() {
        let text = actions.text(def.name).unwrap_or_default();
        let glyph = actions.glyph(def.name).unwrap_or_default();
        values.set(&format!("@{}", def.name), text);
        values.set(&format!("@{}.glyph", def.name), glyph);
    }
}

/// Fills the list [`BINDINGS`] with every action the player may rebind:
/// `label`, `action`, and `slot0` to `slot3` with what is bound there. The
/// slot that waits for a press reads "…". Add it to `Update` for a screen
/// that changes bindings.
pub fn publish_bindings(
    actions: Res<Actions>,
    rebind: Res<Rebind>,
    mut values: ResMut<UiValues>,
    mut seen: Local<Option<(u32, Option<(String, usize)>)>>,
) {
    let waiting = (rebind.active()).map(|(action, slot)| (action.to_owned(), slot));
    let now = Some((actions.revision(), waiting.clone()));
    if *seen == now {
        return;
    }
    *seen = now;
    let items = (actions.defs().filter(|def| !def.fixed))
        .map(|def| {
            let slots = match def.kind {
                ActionKind::Button | ActionKind::Axis => 2,
                ActionKind::Stick => 4,
            };
            let mut item = UiItem::new(def.name)
                .with("label", def.label)
                .with("action", def.name)
                .with("slots", slots as f64);
            for slot in 0..4 {
                let text = if waiting.as_ref() == Some(&(def.name.to_owned(), slot)) {
                    "…".to_owned()
                } else {
                    actions.slot_text(def.name, slot).unwrap_or_default()
                };
                item = item.with(&format!("slot{slot}"), text);
            }
            item
        })
        .collect();
    values.set_list(BINDINGS, items);
}

/// Starts a rebind for the [`REBIND`] action of a button and brings the
/// defaults back for [`RESET_BINDINGS`]. Add it to `Update` next to
/// [`publish_bindings`].
pub fn handle_rebind_actions(
    mut sent: MessageReader<UiAction>,
    mut rebind: ResMut<Rebind>,
    mut bindings: ResMut<Bindings>,
) {
    for action in sent.read() {
        if action.name == REBIND {
            let (name, slot) = match action.argument.rsplit_once(':') {
                Some((name, slot)) => (name, slot.trim().parse().unwrap_or(0)),
                None => (action.argument.as_str(), 0),
            };
            // a button inside the list knows its action by the row
            let name = if name.is_empty() { &action.item } else { name };
            rebind.start(name, slot);
        } else if action.name == RESET_BINDINGS {
            bindings.reset(Some(action.argument.as_str()).filter(|name| !name.is_empty()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32) -> Rect {
        Rect::from_center_size(Vec2::new(x, y), Vec2::new(100.0, 30.0))
    }

    #[test]
    fn a_held_direction_repeats_after_a_delay() {
        let mut held = Held::default();
        let down = IVec2::Y;
        assert_eq!(held.step(down, 0.016), Some(down));
        assert_eq!(held.step(down, 0.3), None);
        assert_eq!(held.step(down, 0.06), Some(down));
        assert_eq!(held.step(down, 0.1), None);
        assert_eq!(held.step(down, 0.03), Some(down));
        // let go and again is a new step at once
        assert_eq!(held.step(IVec2::ZERO, 0.016), None);
        assert_eq!(held.step(down, 0.016), Some(down));
        assert_eq!(held.step(IVec2::X, 0.016), Some(IVec2::X));
    }

    #[test]
    fn a_stick_points_one_way() {
        assert_eq!(direction(Vec2::new(0.2, 0.3)), IVec2::ZERO);
        assert_eq!(direction(Vec2::new(0.0, 1.0)), IVec2::new(0, -1), "up");
        assert_eq!(direction(Vec2::new(-0.9, 0.4)), IVec2::new(-1, 0));
    }

    #[test]
    fn the_focus_goes_to_the_nearest_in_the_direction() {
        // a column of three and one beside the middle
        let rects = [
            rect(0.0, 0.0),
            rect(0.0, 50.0),
            rect(0.0, 100.0),
            rect(200.0, 50.0),
        ];
        assert_eq!(nearest(rects[0], IVec2::Y, &rects), Some(1));
        assert_eq!(nearest(rects[1], IVec2::Y, &rects), Some(2));
        assert_eq!(nearest(rects[2], IVec2::Y, &rects), None);
        assert_eq!(nearest(rects[2], IVec2::NEG_Y, &rects), Some(1));
        assert_eq!(nearest(rects[1], IVec2::X, &rects), Some(3));
        assert_eq!(nearest(rects[3], IVec2::NEG_X, &rects), Some(1));
        // nothing straight to the right of the top: the one below right
        assert_eq!(nearest(rects[0], IVec2::X, &rects), Some(3));
        // going down from the side one prefers what is below, not beside
        assert_eq!(nearest(rects[3], IVec2::Y, &rects), Some(2));
    }
}
