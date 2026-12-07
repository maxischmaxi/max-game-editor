//! The one tooltip shown next to the pointer.

use bevy::picking::Pickable;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use mge_format::{UiDirection, UiTextLook, parse_template};

use super::bind::Rebind;
use super::spawn::{Inherit, MgeUi, UiNode, spawn_roots};
use super::values::{UiInItem, UiNumberFormat, Values, render};
use super::widgets::Fill;
use crate::text::Texts;

/// Seconds the pointer rests on a node before its tooltip shows.
const DELAY: f32 = 0.4;
/// Where the tooltip sits relative to the pointer.
const OFFSET: Vec2 = Vec2::new(14.0, 18.0);

/// The tooltip of a node.
#[derive(Component, Debug, Clone)]
pub(crate) struct Tip {
    /// The text as the interface has it, a key included.
    pub written: String,
    /// An interface shown instead of the text.
    pub ui: Option<Handle<MgeUi>>,
    pub background: Fill,
    pub radius: f32,
    pub text: (TextFont, TextColor, TextLayout),
}

#[derive(Default)]
pub(crate) struct State {
    /// The tooltip node and its text.
    nodes: Option<(Entity, Entity)>,
    over: Option<Entity>,
    since: f32,
    shown: bool,
    /// The nodes of an interface are below the tooltip.
    filled: bool,
}

impl State {
    /// Hides the tooltip and takes the interface it showed away.
    fn hide(
        &mut self,
        nodes: &mut Query<(&mut Node, &ComputedNode, &mut Visibility)>,
        children: &Query<&Children>,
        commands: &mut Commands,
    ) {
        let Some((root, text)) = self.nodes else {
            return;
        };
        if self.shown
            && let Ok((.., mut visibility)) = nodes.get_mut(root)
        {
            *visibility = Visibility::Hidden;
        }
        if std::mem::take(&mut self.filled)
            && let Ok(below) = children.get(root)
        {
            for child in below.iter().filter(|child| *child != text) {
                commands.entity(child).try_despawn();
            }
        }
    }
}

fn depth(entity: Entity, parents: &Query<&ChildOf>) -> usize {
    parents.iter_ancestors(entity).count()
}

pub(crate) fn tooltip(
    tips: Query<(Entity, &Tip, &Hovered, Option<&UiInItem>, &UiNode)>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    assets: Res<Assets<MgeUi>>,
    mut rebind: ResMut<Rebind>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut nodes: Query<(&mut Node, &ComputedNode, &mut Visibility)>,
    mut texts: Query<&mut Text>,
    scale: Res<UiScale>,
    time: Res<Time>,
    values: Values,
    format: Res<UiNumberFormat>,
    words: Res<Texts>,
    mut state: Local<State>,
    mut buffer: Local<String>,
    mut commands: Commands,
) {
    // the innermost hovered node wins
    let over = (tips.iter())
        .filter(|(.., hovered, _, _)| hovered.0)
        .max_by_key(|(entity, ..)| depth(*entity, &parents));
    let cursor = windows.single().ok().and_then(|window| {
        let size = Vec2::new(window.width(), window.height());
        Some((window.cursor_position()?, size))
    });
    let (Some((entity, tip, _, item, of)), Some((cursor, window))) = (over, cursor) else {
        state.hide(&mut nodes, &children, &mut commands);
        (state.over, state.since, state.shown) = (None, 0.0, false);
        return;
    };
    if state.over != Some(entity) {
        state.hide(&mut nodes, &children, &mut commands);
        (state.over, state.since, state.shown) = (Some(entity), 0.0, false);
    }
    state.since += time.delta_secs();
    if state.since < DELAY {
        return;
    }
    let Some((root, text)) = state.nodes else {
        let root = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                GlobalZIndex(1000),
                Pickable::IGNORE,
                Visibility::Hidden,
                Name::new("tooltip"),
            ))
            .id();
        let text = commands
            .spawn((Text::default(), Pickable::IGNORE, ChildOf(root)))
            .id();
        state.nodes = Some((root, text));
        return;
    };
    let Ok((mut node, computed, mut visibility)) = nodes.get_mut(root) else {
        // someone despawned it, make a new one
        state.nodes = None;
        return;
    };
    if !state.shown {
        state.shown = true;
        let mut painted = commands.entity(root);
        painted.remove::<ImageNode>();
        match &tip.ui {
            // an interface paints itself
            Some(ui) => {
                painted.insert(BackgroundColor(Color::NONE));
                (node.padding, node.max_width) = (UiRect::ZERO, Val::Auto);
                node.border_radius = BorderRadius::ZERO;
                if let Ok(mut text) = texts.get_mut(text) {
                    text.0.clear();
                }
                let inherit = Inherit {
                    interface: of.interface,
                    opacity: 1.0,
                    text: UiTextLook::default(),
                    item: item.cloned(),
                    direction: UiDirection::Column,
                    depth: 1,
                    passive: true,
                };
                spawn_roots(&mut commands, &assets, ui, root, &inherit);
                state.filled = true;
                rebind.wanted = true;
            }
            None => {
                tip.background.insert(&mut painted);
                commands.entity(text).insert(tip.text.clone());
                (node.padding, node.max_width) = (UiRect::axes(px(8), px(5)), px(380));
                node.border_radius = BorderRadius::all(px(tip.radius));
            }
        }
    }
    if tip.ui.is_none() {
        // only one tooltip shows, so it is read anew each frame
        let parts = parse_template(&words.resolve(&tip.written));
        let values = values.of(of.interface);
        render(&parts, values, item, &format.0, Some(&words), &mut buffer);
        if let Ok(mut text) = texts.get_mut(text)
            && text.0 != *buffer
        {
            text.0.clone_from(&buffer);
        }
    }
    // everything below is in the units of `Val::Px`
    let scale = scale.0.max(0.01);
    let size = computed.size() * computed.inverse_scale_factor();
    let room = (window / scale - size).max(Vec2::ZERO);
    let mut place = cursor / scale + OFFSET;
    if place.y > room.y {
        // no room below the pointer, go above it
        place.y = cursor.y / scale - size.y - 6.0;
    }
    let place = place.clamp(Vec2::ZERO, room);
    (node.left, node.top) = (px(place.x), px(place.y));
    // hidden for the first frame, its size is not known before the layout ran
    let wanted = if size == Vec2::ZERO {
        Visibility::Hidden
    } else {
        Visibility::Visible
    };
    if *visibility != wanted {
        *visibility = wanted;
    }
}
