//! Ui that belongs to places in the world: floating texts and followers.

use bevy::picking::Pickable;
use bevy::prelude::*;

use super::spawn::UiRoot;

/// Floating texts shown at once, more replace the oldest.
const FLOATS: usize = 64;
/// Seconds a floating text lives.
const LIFE: f32 = 0.9;
/// Pixels per second a floating text rises.
const RISE: f32 = 60.0;

/// Keeps a node at the place of an entity on screen, centred above it.
/// Hidden while the target is behind the camera or gone.
///
/// Works on any Bevy UI node without a parent, and on a [`UiRoot`], which
/// then is as big as its content instead of the window. That is the way
/// to one interface per entity (a health bar): spawn `UiRoot` with the
/// name of the interface and a default handle next to it.
#[derive(Component, Debug, Clone, Copy)]
#[require(Node)]
pub struct UiFollow {
    pub target: Entity,
    /// Offset from the target in world units.
    pub offset: Vec3,
}

/// Marks the camera world positions are projected with. Without it the
/// active 3d camera is used, then any active camera.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct UiWorldCamera;

/// The floating texts waiting to be shown.
#[derive(Resource, Debug, Default)]
pub(crate) struct Floats {
    pub queue: Vec<(String, Vec3, Color)>,
}

#[derive(Component, Debug, Clone)]
pub(crate) struct Float {
    at: Vec3,
    age: f32,
    color: Color,
    live: bool,
}

type Cameras<'w, 's> = Query<
    'w,
    's,
    (
        &'static Camera,
        &'static GlobalTransform,
        Has<UiWorldCamera>,
        Has<Camera3d>,
    ),
>;

fn camera<'a>(cameras: &'a Cameras) -> Option<(&'a Camera, &'a GlobalTransform)> {
    let active = cameras.iter().filter(|(camera, ..)| camera.is_active);
    let best = active.max_by_key(|(_, _, marked, three)| (*marked, *three));
    best.map(|(camera, transform, ..)| (camera, transform))
}

pub(crate) fn floats(
    mut waiting: ResMut<Floats>,
    mut shown: Query<(
        Entity,
        &mut Float,
        &mut Node,
        &mut TextColor,
        &mut Visibility,
    )>,
    cameras: Cameras,
    scale: Res<UiScale>,
    time: Res<Time>,
    mut commands: Commands,
) {
    if !waiting.queue.is_empty() {
        // free ones first, then the oldest
        let mut pool: Vec<(Entity, bool, f32)> = (shown.iter())
            .map(|(entity, float, ..)| (entity, float.live, float.age))
            .collect();
        pool.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.total_cmp(&b.2)));
        let mut count = pool.len();
        let free = pool.iter().filter(|(_, live, _)| !live).count();
        for (index, (text, at, color)) in waiting.queue.drain(..).enumerate() {
            let float = (
                Float {
                    at,
                    age: 0.0,
                    color,
                    live: true,
                },
                Text::new(text),
                TextColor(color),
            );
            if index >= free && count < FLOATS {
                count += 1;
                commands.spawn((
                    float,
                    Node {
                        position_type: PositionType::Absolute,
                        ..default()
                    },
                    UiTransform::from_translation(Val2::percent(-50.0, -50.0)),
                    TextFont::from_font_size(22.0),
                    GlobalZIndex(900),
                    Pickable::IGNORE,
                    Visibility::Hidden,
                ));
            } else if let Some((entity, ..)) = pool.pop() {
                commands.entity(entity).insert(float);
            }
        }
    }
    let view = camera(&cameras);
    for (_, mut float, mut node, mut color, mut visibility) in &mut shown {
        if !float.live {
            continue;
        }
        float.age += time.delta_secs();
        let place =
            view.and_then(|(camera, transform)| camera.world_to_viewport(transform, float.at).ok());
        let Some(place) = place.filter(|_| float.age < LIFE) else {
            float.live = float.age < LIFE;
            *visibility = Visibility::Hidden;
            continue;
        };
        let place = place / scale.0.max(0.01);
        node.left = px(place.x);
        node.top = px(place.y - float.age * RISE);
        let fade = 1.0 - (float.age / LIFE).powi(2);
        color.0 = float.color.with_alpha(float.color.alpha() * fade);
        *visibility = Visibility::Visible;
    }
}

pub(crate) fn follow(
    mut followers: Query<(
        &UiFollow,
        &mut Node,
        &mut UiTransform,
        &mut Visibility,
        Has<UiRoot>,
    )>,
    targets: Query<&GlobalTransform>,
    cameras: Cameras,
    scale: Res<UiScale>,
) {
    let view = camera(&cameras);
    for (follow, mut node, mut transform, mut visibility, root) in &mut followers {
        let place =
            view.zip(targets.get(follow.target).ok())
                .and_then(|((camera, view), target)| {
                    let at = target.translation() + follow.offset;
                    camera.world_to_viewport(view, at).ok()
                });
        let wanted = match place {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
        let Some(place) = place else {
            continue;
        };
        let place = place / scale.0.max(0.01);
        let (left, top) = (px(place.x), px(place.y));
        if node.left != left || node.top != top || node.position_type != PositionType::Absolute {
            node.position_type = PositionType::Absolute;
            (node.left, node.top) = (left, top);
            if root {
                (node.width, node.height) = (Val::Auto, Val::Auto);
            }
        }
        let anchor = Val2::percent(-50.0, -100.0);
        if transform.translation != anchor {
            transform.translation = anchor;
        }
    }
}
