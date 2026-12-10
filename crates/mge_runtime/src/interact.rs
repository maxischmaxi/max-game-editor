//! Pointing at and clicking entities of a map.
//!
//! An entity with an `Interactable` component in the editor gets
//! [`Interactable`] here. With the `picking` feature of this crate the runtime
//! then reports what the pointer does with it:
//!
//! ```ignore
//! app.add_observer(|click: On<Clicked>, names: Query<&Name>| {
//!     info!("clicked {:?}", names.get(click.entity));
//! });
//! ```
//!
//! [`HoverStarted`] and [`HoverEnded`] tell when the pointer comes and goes,
//! [`Hovered3d`] sits on the entity in between and [`Hover`] names it.
//!
//! Two things the game has to do:
//!
//! - its camera needs `MeshPickingCamera`, only such cameras point at meshes
//! - ui that covers the screen needs `Pickable::IGNORE`, or it takes every click
//!
//! The distance of an interactable is checked when the pointer arrives. A
//! camera that moves closer while the pointer rests on the entity only counts
//! after the pointer moved off and on again.
//!
//! Without the feature the component is still there, as plain data.

use bevy::ecs::entity::EntityHashSet;
use bevy::prelude::*;
use mge_format::{InteractCursor, InteractShape, InteractableDef};

use crate::assets::color_of;

/// Lets the player point at and click the entity, with all it shows.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(Hovering)]
pub struct Interactable {
    pub enabled: bool,
    /// Farthest the camera may be away, 0 for any distance.
    pub max_distance: f32,
    pub shape: InteractShape,
    /// Light added to the entity while it is pointed at.
    pub highlight: Option<Color>,
    pub cursor: InteractCursor,
    /// Clicks per second while the button is held, 0 for none.
    pub repeat: f32,
    /// Text for the game to show, like a tooltip.
    pub hint: String,
}

impl From<&InteractableDef> for Interactable {
    fn from(def: &InteractableDef) -> Self {
        Self {
            enabled: def.enabled,
            max_distance: def.max_distance,
            shape: def.shape,
            highlight: def.highlight.map(color_of),
            cursor: def.cursor,
            repeat: def.repeat,
            hint: def.hint.clone(),
        }
    }
}

impl Default for Interactable {
    fn default() -> Self {
        Self::from(&InteractableDef::default())
    }
}

/// On an [`Interactable`] while the pointer is over it.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct Hovered3d;

/// The [`Interactable`] the pointer is over.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hover(pub Option<Entity>);

/// Turn it off while a menu is open: nothing is hovered or clicked then.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionEnabled(pub bool);

impl Default for InteractionEnabled {
    fn default() -> Self {
        Self(true)
    }
}

/// The parts of an interactable the pointer is over right now.
#[derive(Component, Debug, Default, Clone)]
pub struct Hovering(#[cfg_attr(not(feature = "picking"), allow(dead_code))] EntityHashSet);

pub(crate) fn plugin(app: &mut App, enabled: bool) {
    app.init_resource::<Hover>()
        .init_resource::<InteractionEnabled>();
    #[cfg(feature = "picking")]
    if enabled && !app.is_plugin_added::<InteractPlugin>() {
        app.add_plugins(InteractPlugin);
    }
    #[cfg(not(feature = "picking"))]
    if enabled {
        app.add_observer(|_: On<Add<Interactable>>, mut told: Local<bool>| {
            if !std::mem::replace(&mut *told, true) {
                warn!("the map has interactables, they need the `picking` feature of mge_runtime");
            }
        });
    }
}

#[cfg(feature = "picking")]
pub use active::{Clicked, HoverEnded, HoverStarted, InteractPlugin};

#[cfg(feature = "picking")]
mod active {
    use bevy::picking::{
        PickingPlugin,
        events::{PointerClick, PointerOut, PointerOver, PointerPress, PointerRelease},
        mesh_picking::{MeshPickingPlugin, MeshPickingSettings, ray_cast::RayCastVisibility},
        pointer::PointerButton,
    };
    use bevy::window::{CursorIcon, PrimaryWindow, SystemCursorIcon};

    use super::*;

    /// The pointer was pressed and released on an [`Interactable`].
    #[derive(EntityEvent, Debug, Clone, PartialEq)]
    pub struct Clicked {
        pub entity: Entity,
        pub button: PointerButton,
        /// Where the entity was hit, if the click has a place.
        pub position: Option<Vec3>,
        /// True for the clicks a held button repeats.
        pub repeated: bool,
    }

    /// The pointer came over an [`Interactable`].
    #[derive(EntityEvent, Debug, Clone, PartialEq)]
    pub struct HoverStarted {
        pub entity: Entity,
    }

    /// The pointer left an [`Interactable`].
    #[derive(EntityEvent, Debug, Clone, PartialEq)]
    pub struct HoverEnded {
        pub entity: Entity,
    }

    /// The button is held on a repeating interactable.
    #[derive(Component)]
    struct Held {
        /// Seconds to the next click.
        wait: f32,
    }

    /// A mesh that shows a copy of its material while its owner is hovered.
    #[derive(Component)]
    struct Highlighted {
        original: Handle<StandardMaterial>,
    }

    /// A sprite with the colour it had before its owner was hovered.
    #[derive(Component)]
    struct TintedSprite(Color);

    /// Reports hovers and clicks on [`Interactable`] entities. Part of
    /// [`crate::MgePlugin`], on its own it serves apps without maps.
    pub struct InteractPlugin;

    impl Plugin for InteractPlugin {
        fn build(&self, app: &mut App) {
            app.init_resource::<Hover>()
                .init_resource::<InteractionEnabled>();
            // headless apps have no pointer, their tests send the events
            if app.is_plugin_added::<PickingPlugin>() {
                if !app.is_plugin_added::<MeshPickingPlugin>() {
                    app.add_plugins(MeshPickingPlugin);
                }
                // only what is marked is tested, a ray against every mesh is slow
                app.insert_resource(MeshPickingSettings {
                    require_markers: true,
                    ray_cast_visibility: RayCastVisibility::VisibleInView,
                });
            }
            app.add_systems(Update, (mark_pickable, let_go, repeat, cursor))
                .add_observer(over)
                .add_observer(out)
                .add_observer(click)
                .add_observer(press)
                .add_observer(release)
                .add_observer(highlight)
                .add_observer(restore)
                .add_observer(forget);
        }
    }

    /// The interactable a part belongs to: itself or the nearest above it.
    fn owner(
        part: Entity,
        parents: &Query<&ChildOf>,
        interactables: &Query<&Interactable>,
    ) -> Option<Entity> {
        std::iter::once(part)
            .chain(parents.iter_ancestors(part))
            .find(|entity| interactables.contains(*entity))
    }

    fn usable(interactable: &Interactable, depth: f32) -> bool {
        let near = interactable.max_distance <= 0.0 || depth <= interactable.max_distance;
        interactable.enabled && near
    }

    /// Makes the meshes and sprites of interactables hit by the pointer.
    fn mark_pickable(
        changed: Query<(Entity, &Interactable), Changed<Interactable>>,
        fresh: Query<Entity, Or<(Added<Mesh3d>, Added<Mesh2d>, Added<Sprite>)>>,
        visuals: Query<(), Or<(With<Mesh3d>, With<Mesh2d>, With<Sprite>)>>,
        children: Query<&Children>,
        parents: Query<&ChildOf>,
        interactables: Query<&Interactable>,
        mut commands: Commands,
    ) {
        for (entity, interactable) in &changed {
            if interactable.shape == InteractShape::Collider {
                warn_once!("interactables cannot use their colliders yet, they use what they show");
            }
            let parts = std::iter::once(entity).chain(children.iter_descendants(entity));
            for part in parts.filter(|part| visuals.contains(*part)) {
                if interactable.enabled {
                    commands.entity(part).insert(Pickable::default());
                } else {
                    commands.entity(part).remove::<Pickable>();
                }
            }
        }
        // the meshes of a model arrive frames after its entity
        for part in &fresh {
            let owner = owner(part, &parents, &interactables);
            let enabled = owner.and_then(|owner| interactables.get(owner).ok());
            if enabled.is_some_and(|interactable| interactable.enabled) {
                commands.entity(part).insert(Pickable::default());
            }
        }
    }

    fn over(
        event: On<PointerOver>,
        parents: Query<&ChildOf>,
        interactables: Query<&Interactable>,
        mut hovering: Query<&mut Hovering>,
        enabled: Res<InteractionEnabled>,
        mut hover: ResMut<Hover>,
        mut commands: Commands,
    ) {
        // the event walks up the parents, the first stop is enough
        let part = event.original_event_target();
        if event.entity != part || !enabled.0 {
            return;
        }
        let Some(owner) = owner(part, &parents, &interactables) else {
            return;
        };
        let usable = interactables
            .get(owner)
            .is_ok_and(|interactable| usable(interactable, event.hit.depth));
        let Ok(mut hovering) = hovering.get_mut(owner) else {
            return;
        };
        if !usable {
            return;
        }
        let first = hovering.0.is_empty();
        hovering.0.insert(part);
        if first {
            hover.0 = Some(owner);
            commands.entity(owner).insert(Hovered3d);
            commands.trigger(HoverStarted { entity: owner });
        }
    }

    fn out(
        event: On<PointerOut>,
        parents: Query<&ChildOf>,
        interactables: Query<&Interactable>,
        mut hovering: Query<&mut Hovering>,
        mut hover: ResMut<Hover>,
        mut commands: Commands,
    ) {
        let part = event.original_event_target();
        if event.entity != part {
            return;
        }
        let Some(owner) = owner(part, &parents, &interactables) else {
            return;
        };
        let Ok(mut hovering) = hovering.get_mut(owner) else {
            return;
        };
        if hovering.0.remove(&part) && hovering.0.is_empty() {
            end(owner, &mut hover, &mut commands);
        }
    }

    fn end(owner: Entity, hover: &mut Hover, commands: &mut Commands) {
        if hover.0 == Some(owner) {
            hover.0 = None;
        }
        commands.entity(owner).remove::<(Hovered3d, Held)>();
        commands.trigger(HoverEnded { entity: owner });
    }

    /// Ends hovers that are no longer allowed.
    fn let_go(
        enabled: Res<InteractionEnabled>,
        mut hovered: Query<(Entity, &Interactable, &mut Hovering)>,
        mut hover: ResMut<Hover>,
        mut commands: Commands,
    ) {
        for (owner, interactable, mut hovering) in &mut hovered {
            if hovering.0.is_empty() || (enabled.0 && interactable.enabled) {
                continue;
            }
            hovering.0.clear();
            end(owner, &mut hover, &mut commands);
        }
    }

    /// An interactable that goes away is not hovered any more.
    fn forget(event: On<Remove<Interactable>>, mut hover: ResMut<Hover>) {
        if hover.0 == Some(event.entity) {
            hover.0 = None;
        }
    }

    fn click(
        event: On<PointerClick>,
        parents: Query<&ChildOf>,
        interactables: Query<&Interactable>,
        enabled: Res<InteractionEnabled>,
        mut commands: Commands,
    ) {
        let part = event.original_event_target();
        if event.entity != part || !enabled.0 {
            return;
        }
        let Some(owner) = owner(part, &parents, &interactables) else {
            return;
        };
        if interactables
            .get(owner)
            .is_ok_and(|interactable| usable(interactable, event.hit.depth))
        {
            commands.trigger(Clicked {
                entity: owner,
                button: event.button,
                position: event.hit.position,
                repeated: false,
            });
        }
    }

    fn press(
        event: On<PointerPress>,
        parents: Query<&ChildOf>,
        interactables: Query<&Interactable>,
        enabled: Res<InteractionEnabled>,
        mut commands: Commands,
    ) {
        let part = event.original_event_target();
        if event.entity != part || !enabled.0 || event.button != PointerButton::Primary {
            return;
        }
        let Some(owner) = owner(part, &parents, &interactables) else {
            return;
        };
        let Ok(interactable) = interactables.get(owner) else {
            return;
        };
        if interactable.repeat > 0.0 && usable(interactable, event.hit.depth) {
            commands.entity(owner).insert(Held {
                wait: 1.0 / interactable.repeat,
            });
        }
    }

    fn release(event: On<PointerRelease>, held: Query<Entity, With<Held>>, mut commands: Commands) {
        if event.entity != event.original_event_target() {
            return;
        }
        for owner in &held {
            commands.entity(owner).remove::<Held>();
        }
    }

    /// Clicks again and again while the button is held on a repeating interactable.
    fn repeat(
        time: Res<Time>,
        mut held: Query<(Entity, &Interactable, &mut Held), With<Hovered3d>>,
        mut commands: Commands,
    ) {
        for (owner, interactable, mut held) in &mut held {
            if !interactable.enabled || interactable.repeat <= 0.0 {
                commands.entity(owner).remove::<Held>();
                continue;
            }
            held.wait -= time.delta_secs();
            // a long frame does not turn into a burst
            for _ in 0..8 {
                if held.wait > 0.0 {
                    break;
                }
                held.wait += 1.0 / interactable.repeat;
                commands.trigger(Clicked {
                    entity: owner,
                    button: PointerButton::Primary,
                    position: None,
                    repeated: true,
                });
            }
            held.wait = held.wait.max(0.0);
        }
    }

    /// Lights up what a hovered interactable shows. Materials are shared, so
    /// every mesh gets a copy for as long as it is lit.
    fn highlight(
        event: On<Add<Hovered3d>>,
        interactables: Query<&Interactable>,
        children: Query<&Children>,
        meshes: Query<
            (
                Option<&MeshMaterial3d<StandardMaterial>>,
                Option<&crate::glass::Glassed>,
            ),
            Without<Highlighted>,
        >,
        mut sprites: Query<&mut Sprite, Without<TintedSprite>>,
        materials: Option<ResMut<Assets<StandardMaterial>>>,
        mut commands: Commands,
    ) {
        let owner = event.entity;
        let Some(tint) = interactables.get(owner).ok().and_then(|i| i.highlight) else {
            return;
        };
        let tint = tint.to_linear();
        let mut materials = materials;
        for part in std::iter::once(owner).chain(children.iter_descendants(owner)) {
            // glass is lit through the material it was made of, it turns into
            // glass again by itself
            let shown = meshes.get(part).ok().and_then(|(standard, glassed)| {
                standard
                    .map(|standard| &standard.0)
                    .or(glassed.map(|glassed| &glassed.original))
            });
            if let Some(shown) = shown
                && let Some(materials) = &mut materials
                && let Some(mut lit) = materials.get(shown).cloned()
            {
                let alpha = lit.emissive.alpha;
                lit.emissive = (lit.emissive + tint).with_alpha(alpha);
                let original = shown.clone();
                commands
                    .entity(part)
                    .insert((MeshMaterial3d(materials.add(lit)), Highlighted { original }));
            }
            if let Ok(mut sprite) = sprites.get_mut(part) {
                let before = sprite.color;
                let color = before.to_linear();
                sprite.color = Color::LinearRgba(LinearRgba::new(
                    color.red * (1.0 + tint.red),
                    color.green * (1.0 + tint.green),
                    color.blue * (1.0 + tint.blue),
                    color.alpha,
                ));
                commands.entity(part).insert(TintedSprite(before));
            }
        }
    }

    fn restore(
        event: On<Remove<Hovered3d>>,
        children: Query<&Children>,
        meshes: Query<&Highlighted>,
        mut sprites: Query<(&mut Sprite, &TintedSprite)>,
        mut commands: Commands,
    ) {
        let owner = event.entity;
        for part in std::iter::once(owner).chain(children.iter_descendants(owner)) {
            if let Ok(lit) = meshes.get(part) {
                commands
                    .entity(part)
                    .try_insert(MeshMaterial3d(lit.original.clone()))
                    .try_remove::<Highlighted>();
            }
            if let Ok((mut sprite, before)) = sprites.get_mut(part) {
                sprite.color = before.0;
                commands.entity(part).try_remove::<TintedSprite>();
            }
        }
    }

    /// Shows the cursor of the hovered interactable.
    fn cursor(
        hover: Res<Hover>,
        interactables: Query<&Interactable>,
        window: Query<Entity, With<PrimaryWindow>>,
        mut shown: Local<Option<SystemCursorIcon>>,
        mut commands: Commands,
    ) {
        let hovered = hover.0.and_then(|owner| interactables.get(owner).ok());
        let wanted = hovered.and_then(|interactable| match interactable.cursor {
            InteractCursor::Default => None,
            InteractCursor::Pointer => Some(SystemCursorIcon::Pointer),
            InteractCursor::Grab => Some(SystemCursorIcon::Grab),
        });
        if wanted == *shown {
            return;
        }
        *shown = wanted;
        if let Ok(window) = window.single() {
            let icon = wanted.unwrap_or(SystemCursorIcon::Default);
            commands.entity(window).insert(CursorIcon::System(icon));
        }
    }
}
