//! What the player bound: kept in a file and changed by listening for the
//! next thing that is pressed.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

use bevy::input::keyboard::KeyCode;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::{ALWAYS, ActionKind, Actions, Binding, Snapshot, Source};

/// A stick has to go this far to be taken as the new binding.
const CLEARLY: f32 = 0.7;

/// The bindings of the player and how the devices feel.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bindings {
    /// Actions that are not bound the way the game binds them.
    pub overrides: BTreeMap<String, Vec<Binding>>,
    pub pad_deadzone: f32,
    pub mouse_sensitivity: f32,
    /// Turns mouse motion upside down.
    pub invert_y: bool,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            overrides: BTreeMap::new(),
            pad_deadzone: 0.15,
            mouse_sensitivity: 1.0,
            invert_y: false,
        }
    }
}

impl Bindings {
    /// A file that is missing or broken gives the defaults.
    pub fn load_or_default(path: &Path) -> Self {
        let Some(text) = crate::platform::read_text(path) else {
            return Self::default();
        };
        ron::from_str(&text).unwrap_or_else(|error| {
            warn!("{}: {error}, the bindings start over", path.display());
            Self::default()
        })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(io::Error::other)?;
        // never leaves half a file behind
        crate::platform::write_text(path, &text)
    }

    /// Back to what the game binds, for one action or for all.
    pub fn reset(&mut self, action: Option<&str>) {
        match action {
            Some(action) => _ = self.overrides.remove(action),
            None => self.overrides.clear(),
        }
    }
}

/// Where [`Bindings`] are written whenever they change. The game loads them:
/// `app.insert_resource(Bindings::load_or_default(&file)).insert_resource(BindingsFile(file))`
#[derive(Resource, Debug, Clone)]
pub struct BindingsFile(pub PathBuf);

pub(super) fn keep(bindings: Res<Bindings>, file: Option<Res<BindingsFile>>) {
    let Some(file) = file else {
        return;
    };
    if bindings.is_changed()
        && !bindings.is_added()
        && let Err(error) = bindings.save(&file.0)
    {
        warn!("{}: {error}", file.0.display());
    }
}

/// How listening for a new binding ended.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub enum RebindDone {
    Bound {
        action: String,
        /// The action that lost what was pressed.
        replaced: Option<String>,
    },
    Cancelled,
}

/// Listens for the next thing that is pressed and binds it. All actions are
/// up meanwhile, Escape cancels.
#[derive(Resource, Debug, Default)]
pub struct Rebind {
    target: Option<(String, usize)>,
    /// Everything was let go since the start.
    armed: bool,
    cancelled: bool,
}

impl Rebind {
    /// `slot` is the place among the bindings of a button, one past the last
    /// adds one. For an axis it is 0 negative, 1 positive of its first pair,
    /// for a stick 0 up, 1 down, 2 left, 3 right of its first cross.
    pub fn start(&mut self, action: &str, slot: usize) {
        *self = Self {
            target: Some((action.to_owned(), slot)),
            ..default()
        };
    }

    pub fn cancel(&mut self) {
        self.cancelled = self.target.is_some();
    }

    pub fn active(&self) -> Option<(&str, usize)> {
        let (action, slot) = self.target.as_ref()?;
        Some((action, *slot))
    }

    pub(crate) fn step(
        &mut self,
        actions: &mut Actions,
        bindings: &mut Bindings,
        snapshot: &Snapshot,
    ) -> Option<RebindDone> {
        let result = self.listen(actions, bindings, snapshot)?;
        *self = Self::default();
        // what was pressed for this does not reach the game
        actions.block_all();
        Some(result)
    }

    /// None while it still listens.
    fn listen(
        &mut self,
        actions: &mut Actions,
        bindings: &mut Bindings,
        snapshot: &Snapshot,
    ) -> Option<RebindDone> {
        let (action, slot) = self.target.clone()?;
        let Some(place) = actions.place(&action).filter(|_| !self.cancelled) else {
            return Some(RebindDone::Cancelled);
        };
        if actions.entries[place].def.fixed {
            warn!("the action \"{action}\" cannot be rebound");
            return Some(RebindDone::Cancelled);
        }
        let clearly = |source: &&Source| match source {
            Source::PadAxis(..) => snapshot.amount(source) > CLEARLY,
            _ => true,
        };
        // the same press gives the same source on every run
        let pressed =
            (snapshot.down.iter().filter(clearly)).min_by_key(|source| format!("{source:?}"));
        if !self.armed {
            self.armed = pressed.is_none();
            return None;
        }
        let source = *pressed?;
        if source == Source::Key(KeyCode::Escape) {
            return Some(RebindDone::Cancelled);
        }
        let entry = &actions.entries[place];
        let mut wanted = entry.active.clone();
        if !put(entry.def.kind, &mut wanted, slot, source) {
            warn!("the action \"{action}\" has nothing to bind at {slot}");
            return Some(RebindDone::Cancelled);
        }
        let context = entry.def.context;
        bindings.overrides.insert(action.clone(), wanted);
        let mut replaced = None;
        for (index, other) in actions.entries.iter().enumerate() {
            let near = [context, ALWAYS].contains(&other.def.context) || context == ALWAYS;
            let mut kept = other.active.clone();
            kept.retain(|binding| *binding != Binding::Press(source));
            if index != place && !other.def.fixed && near && kept.len() != other.active.len() {
                bindings.overrides.insert(other.def.name.to_owned(), kept);
                replaced.get_or_insert(other.def.name.to_owned());
            }
        }
        actions.adopt(&bindings.overrides);
        Some(RebindDone::Bound { action, replaced })
    }
}

/// Puts a source where the slot of a rebind points to.
fn put(kind: ActionKind, bindings: &mut Vec<Binding>, slot: usize, source: Source) -> bool {
    match kind {
        ActionKind::Button => match bindings.get_mut(slot) {
            Some(binding) => *binding = Binding::Press(source),
            None => bindings.push(Binding::Press(source)),
        },
        ActionKind::Axis => {
            let pair = bindings.iter_mut().find_map(|binding| match binding {
                Binding::Pair { negative, positive } => Some([negative, positive]),
                _ => None,
            });
            match pair.and_then(|pair| pair.into_iter().nth(slot)) {
                Some(place) => *place = source,
                None => return false,
            }
        }
        ActionKind::Stick => {
            let cross = bindings.iter_mut().find_map(|binding| match binding {
                Binding::Cross {
                    up,
                    down,
                    left,
                    right,
                } => Some([up, down, left, right]),
                _ => None,
            });
            match cross.and_then(|cross| cross.into_iter().nth(slot)) {
                Some(place) => *place = source,
                None => return false,
            }
        }
    }
    true
}
