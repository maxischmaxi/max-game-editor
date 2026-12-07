//! Which interfaces are shown: overlays and the stack of screens.

use bevy::ecs::system::SystemParam;
use bevy::picking::Pickable;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use super::spawn::{MgeUi, UiHandles, UiNode, UiRoot, UiSlot};
use super::world::Floats;

/// The shown interfaces by name, the last one is on top.
#[derive(Resource, Debug, Default)]
pub(crate) struct Shown {
    overlays: Vec<(String, Entity)>,
    screens: Vec<(String, Entity)>,
}

/// True while a screen is shown. Screens cover the game: nothing below
/// them is hovered or clicked, and with the `picking` feature the
/// interactables of the world are switched off for that time.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiBlocksGame(pub bool);

/// Shows interfaces. One screen stack plus any number of overlays (hud).
///
/// Names are those of the interfaces of the active world. A name that
/// contains `.ui.` is taken as the path of a file instead.
#[derive(SystemParam)]
pub struct Ui<'w, 's> {
    commands: Commands<'w, 's>,
    shown: ResMut<'w, Shown>,
    slots: Query<'w, 's, (Entity, &'static UiNode, &'static Name), With<UiSlot>>,
    floats: ResMut<'w, Floats>,
}

impl Shown {
    /// Root entity of the top screen.
    pub(crate) fn top(&self) -> Option<Entity> {
        self.screens.last().map(|(_, entity)| *entity)
    }
}

fn root(name: &str, screen: Option<usize>) -> impl Bundle {
    (
        UiRoot {
            name: name.to_owned(),
            handle: Handle::default(),
        },
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        Name::new(name.to_owned()),
        match screen {
            // a screen takes every click, the hud only where it is painted
            Some(_) => Pickable::default(),
            None => Pickable::IGNORE,
        },
        GlobalZIndex(screen.map_or(0, |depth| 100 + depth as i32)),
    )
}

impl Ui<'_, '_> {
    /// Shows an interface as an overlay, it stays until hidden. The nodes
    /// appear as soon as its file is loaded.
    pub fn show(&mut self, name: &str) -> Entity {
        if let Some((_, entity)) = self.shown.overlays.iter().find(|(shown, _)| shown == name) {
            return *entity;
        }
        let entity = self.commands.spawn(root(name, None)).id();
        self.shown.overlays.push((name.to_owned(), entity));
        entity
    }

    /// Hides an overlay or takes a screen out of the stack.
    pub fn hide(&mut self, name: &str) {
        let Shown { overlays, screens } = &mut *self.shown;
        for list in [overlays, screens] {
            list.retain(|(shown, entity)| {
                if shown == name {
                    self.commands.entity(*entity).try_despawn();
                }
                shown != name
            });
        }
    }

    pub fn is_shown(&self, name: &str) -> bool {
        let Shown { overlays, screens } = &*self.shown;
        overlays
            .iter()
            .chain(screens)
            .any(|(shown, _)| shown == name)
    }

    /// Puts a screen on top of the stack. It covers the input below.
    pub fn push(&mut self, name: &str) {
        let depth = self.shown.screens.len();
        let entity = self.commands.spawn(root(name, Some(depth))).id();
        self.shown.screens.push((name.to_owned(), entity));
    }

    /// Takes the top screen away.
    pub fn pop(&mut self) {
        if let Some((_, entity)) = self.shown.screens.pop() {
            self.commands.entity(entity).try_despawn();
        }
    }

    /// Root entity of the top screen.
    pub fn top_root(&self) -> Option<Entity> {
        self.shown.top()
    }

    /// Name of the top screen.
    pub fn top(&self) -> Option<&str> {
        self.shown.screens.last().map(|(name, _)| name.as_str())
    }

    /// The root entity of a shown interface.
    pub fn root(&self, name: &str) -> Option<Entity> {
        let Shown { overlays, screens } = &*self.shown;
        let mut all = screens.iter().chain(overlays);
        all.find(|(shown, _)| shown == name)
            .map(|(_, entity)| *entity)
    }

    /// Entity of a `Slot` node, to parent own Bevy UI under it. None until
    /// the interface is loaded.
    pub fn slot(&self, interface: &str, node: &str) -> Option<Entity> {
        let root = self.root(interface)?;
        let mut slots = self.slots.iter();
        let found = slots.find(|(_, slot, name)| slot.interface == root && name.as_str() == node);
        found.map(|(entity, ..)| entity)
    }

    /// A floating number / text at a world position ("+1.5K"). Pooled.
    pub fn float_text(&mut self, text: impl Into<String>, at: Vec3, color: Color) {
        self.floats.queue.push((text.into(), at, color));
    }
}

/// Gives roots without an interface the one of their name.
pub(crate) fn resolve(
    mut roots: Query<&mut UiRoot>,
    handles: Res<UiHandles>,
    server: Res<AssetServer>,
) {
    for mut root in &mut roots {
        if root.handle != Handle::default() {
            continue;
        }
        if let Some(handle) = handles.0.get(&root.name) {
            root.handle = handle.clone();
        } else if root.name.contains(".ui.") {
            root.handle = server.load(root.name.clone());
        }
    }
}

/// Forgets interfaces that were despawned from outside.
pub(crate) fn forget(event: On<Remove<UiRoot>>, mut shown: ResMut<Shown>) {
    let Shown { overlays, screens } = &mut *shown;
    overlays.retain(|(_, entity)| *entity != event.entity);
    screens.retain(|(_, entity)| *entity != event.entity);
}

pub(crate) fn block(shown: Res<Shown>, mut blocks: ResMut<UiBlocksGame>) {
    let wanted = UiBlocksGame(!shown.screens.is_empty());
    if *blocks != wanted {
        *blocks = wanted;
    }
}

#[cfg(feature = "picking")]
pub(crate) fn gate_world(
    blocks: Res<UiBlocksGame>,
    mut enabled: ResMut<crate::interact::InteractionEnabled>,
) {
    if blocks.is_changed() {
        enabled.0 = !blocks.0;
    }
}

/// Scales the ui by the window, the way the top interface asks for.
pub(crate) fn scale(
    shown: Res<Shown>,
    roots: Query<&UiRoot>,
    assets: Res<Assets<MgeUi>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut scale: ResMut<UiScale>,
) {
    let top = shown.screens.last().or(shown.overlays.last());
    let ui = top
        .and_then(|(_, entity)| roots.get(*entity).ok())
        .and_then(|root| assets.get(&root.handle));
    let (Some(ui), Ok(window)) = (ui, windows.single()) else {
        return;
    };
    let window = Vec2::new(window.width(), window.height());
    let wanted = ui.def.scale_mode.scale(ui.def.reference, window);
    if (scale.0 - wanted).abs() > 1e-4 {
        scale.0 = wanted;
    }
}
