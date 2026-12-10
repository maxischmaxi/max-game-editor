//! Moves nodes by what their interface says: when they appear, when a
//! value changes and while a flag is set.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use mge_format::{UiMotionDef, UiPose};

use super::bind::Rebind;
use super::spawn::UiNode;
use super::values::{UiInItem, UiValue, Values};
use super::widgets::StateLook;

/// Whether nodes move. While false they rest in their places and numbers
/// jump, which is what an editor wants while the interface is worked on.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiMotionEnabled(pub bool);

impl Default for UiMotionEnabled {
    fn default() -> Self {
        Self(true)
    }
}

/// A node with a motion.
#[derive(Component, Debug, Clone)]
pub(crate) struct Moved {
    def: UiMotionDef,
    /// Where the layout puts the node.
    base: Val2,
    /// Seconds since the node appeared.
    appear: f32,
    /// Seconds since the watched value changed.
    change: Option<f32>,
    /// Seconds the pulse runs.
    pulse: Option<f32>,
    /// The watched value as it was, None until it was looked at.
    seen: Option<Option<UiValue>>,
    /// The node is written the way it rests.
    resting: bool,
    opacity: f32,
}

impl Moved {
    pub fn new(def: &UiMotionDef, base: Val2) -> Self {
        Self {
            def: def.clone(),
            base,
            appear: 0.0,
            change: None,
            pulse: None,
            seen: None,
            resting: false,
            opacity: 1.0,
        }
    }
}

/// Starts what a value starts.
pub(crate) fn watch(
    mut nodes: Query<(&UiNode, &mut Moved, Option<&UiInItem>)>,
    values: Values,
    rebind: Res<Rebind>,
) {
    if !rebind.now {
        return;
    }
    for (of, mut moved, item) in &mut nodes {
        let values = values.of(of.interface);
        let moved = moved.bypass_change_detection();
        if !moved.def.on.is_empty() && moved.def.change.is_some() {
            let now = values.find(&moved.def.on, item).map(|found| found.kept());
            // a value that was not there before is no change
            if matches!(&moved.seen, Some(Some(seen)) if Some(seen) != now.as_ref()) {
                moved.change = Some(0.0);
            }
            moved.seen = Some(now);
        }
        let pulses = moved.def.pulse.is_some()
            && !moved.def.pulse_if.is_empty()
            && values.flag(&moved.def.pulse_if, item);
        match (pulses, moved.pulse) {
            (true, None) => moved.pulse = Some(0.0),
            (false, Some(_)) => moved.pulse = None,
            _ => {}
        }
    }
}

fn shifted(base: Val, size: f32, offset: f32) -> Val {
    match base {
        Val::Percent(part) => px(part / 100.0 * size + offset),
        Val::Px(pixels) => px(pixels + offset),
        _ => px(offset),
    }
}

/// Puts moved nodes where their tweens have them.
pub(crate) fn pose(
    mut nodes: Query<(
        &mut Moved,
        &Node,
        &ComputedNode,
        &mut UiTransform,
        Option<&StateLook>,
    )>,
    enabled: Res<UiMotionEnabled>,
    time: Res<Time>,
) {
    let delta = time.delta_secs();
    for (mut moved, node, computed, mut transform, look) in &mut nodes {
        let moved = moved.bypass_change_detection();
        if node.display == Display::None {
            // it appears again once it is shown
            (moved.appear, moved.change, moved.resting) = (0.0, None, false);
            continue;
        }
        let mut pose = UiPose::default();
        let mut active = false;
        if enabled.0 {
            if let Some(appear) = moved
                .def
                .appear
                .filter(|appear| !appear.settled(moved.appear))
            {
                pose = pose.and(appear.settle(moved.appear));
                active = true;
            }
            match (moved.def.change, moved.change) {
                (Some(change), Some(since)) if !change.settled(since) => {
                    pose = pose.and(change.settle(since));
                    moved.change = Some(since + delta);
                    active = true;
                }
                _ => moved.change = None,
            }
            if let (Some(pulse), Some(since)) = (moved.def.pulse, moved.pulse) {
                pose = pose.and(pulse.swing(since));
                moved.pulse = Some(since + delta);
                active = true;
            }
            moved.appear += delta;
        }
        if !active && moved.resting {
            continue;
        }
        moved.resting = !active;
        moved.opacity = pose.opacity;
        let size = computed.size() * computed.inverse_scale_factor();
        let translation = if pose.offset == Vec2::ZERO {
            moved.base
        } else {
            Val2::new(
                shifted(moved.base.x, size.x, pose.offset.x),
                shifted(moved.base.y, size.y, pose.offset.y),
            )
        };
        let wanted = UiTransform {
            translation,
            scale: Vec2::splat(look.map_or(1.0, StateLook::scale) * pose.scale),
            rotation: Rot2::degrees(pose.rotation),
        };
        if *transform != wanted {
            *transform = wanted;
        }
    }
}

/// The colours of a node that is not fully there: what they are without
/// the fade and what was written instead.
#[derive(Component, Debug, Clone, Default)]
pub(crate) struct Faded {
    background: Option<(Color, Color)>,
    border: Option<(BorderColor, BorderColor)>,
    text: Option<(Color, Color)>,
    image: Option<(Color, Color)>,
}

fn dim(color: &Color, factor: f32) -> Color {
    color.with_alpha(color.alpha() * factor)
}

fn dim_border(border: &BorderColor, factor: f32) -> BorderColor {
    BorderColor {
        top: dim(&border.top, factor),
        right: dim(&border.right, factor),
        bottom: dim(&border.bottom, factor),
        left: dim(&border.left, factor),
    }
}

/// The colour to write for `now`, None when it is there already. A colour
/// someone else wrote since is taken as the new one to fade.
fn fade<T: PartialEq + Clone>(
    slot: &mut Option<(T, T)>,
    now: &T,
    factor: f32,
    dim: fn(&T, f32) -> T,
) -> Option<T> {
    let base = match slot {
        Some((base, written)) if written == now => base.clone(),
        _ => now.clone(),
    };
    let wanted = dim(&base, factor);
    *slot = Some((base, wanted.clone()));
    (wanted != *now).then_some(wanted)
}

type Painted<'a> = (
    Option<&'a mut BackgroundColor>,
    Option<&'a mut BorderColor>,
    Option<&'a mut TextColor>,
    Option<&'a mut ImageNode>,
);

type PaintedItem<'a> = (
    Option<Mut<'a, BackgroundColor>>,
    Option<Mut<'a, BorderColor>>,
    Option<Mut<'a, TextColor>>,
    Option<Mut<'a, ImageNode>>,
);

fn paint(faded: &mut Faded, painted: PaintedItem, factor: f32) {
    let (background, border, text, image) = painted;
    if let Some(mut background) = background
        && let Some(color) = fade(&mut faded.background, &background.0, factor, dim)
    {
        background.0 = color;
    }
    if let Some(mut border) = border
        && let Some(color) = fade(&mut faded.border, &*border, factor, dim_border)
    {
        *border = color;
    }
    if let Some(mut text) = text
        && let Some(color) = fade(&mut faded.text, &text.0, factor, dim)
    {
        text.0 = color;
    }
    if let Some(mut image) = image
        && let Some(color) = fade(&mut faded.image, &image.color, factor, dim)
    {
        image.color = color;
    }
}

/// Fades moved nodes with everything below them. Bevy has no opacity of a
/// node, so the colours themselves are dimmed and put back afterwards.
pub(crate) fn opacity(
    moved: Query<(Entity, &Moved, &Node)>,
    children: Query<&Children>,
    mut fresh: Query<Painted, Without<Faded>>,
    mut faded: Query<(Entity, &mut Faded, Painted)>,
    mut factors: Local<HashMap<Entity, f32>>,
    mut commands: Commands,
) {
    factors.clear();
    for (entity, moved, node) in &moved {
        if moved.opacity >= 1.0 || node.display == Display::None {
            continue;
        }
        *factors.entry(entity).or_insert(1.0) *= moved.opacity;
        for below in children.iter_descendants(entity) {
            *factors.entry(below).or_insert(1.0) *= moved.opacity;
        }
    }
    if factors.is_empty() && faded.is_empty() {
        return;
    }
    for (entity, mut state, painted) in &mut faded {
        match factors.remove(&entity) {
            Some(factor) => paint(state.bypass_change_detection(), painted, factor),
            None => {
                paint(state.bypass_change_detection(), painted, 1.0);
                commands.entity(entity).remove::<Faded>();
            }
        }
    }
    for (entity, factor) in factors.drain() {
        let Ok(painted) = fresh.get_mut(entity) else {
            continue;
        };
        let mut state = Faded::default();
        paint(&mut state, painted, factor);
        commands.entity(entity).try_insert(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_follows_colours_written_by_others() {
        let red = Color::srgba(1.0, 0.0, 0.0, 1.0);
        let blue = Color::srgba(0.0, 0.0, 1.0, 0.5);
        let mut slot = None;
        let half = fade(&mut slot, &red, 0.5, dim).unwrap();
        assert_eq!(half.alpha(), 0.5);
        // nothing to write while it is there
        assert_eq!(fade(&mut slot, &half, 0.5, dim), None);
        // back to full it is the colour it was
        assert_eq!(fade(&mut slot, &half, 1.0, dim), Some(red));
        // a hover painted it anew in between
        fade(&mut slot, &red, 0.5, dim);
        assert_eq!(fade(&mut slot, &blue, 0.5, dim).unwrap().alpha(), 0.25);
        assert_eq!(fade(&mut slot, &dim(&blue, 0.5), 1.0, dim), Some(blue));
    }

    #[test]
    fn an_offset_keeps_the_place_of_the_layout() {
        assert_eq!(shifted(Val::Percent(-50.0), 200.0, 10.0), px(-90.0));
        assert_eq!(shifted(Val::Px(4.0), 200.0, 10.0), px(14.0));
        assert_eq!(shifted(Val::Auto, 200.0, 10.0), px(10.0));
    }
}
