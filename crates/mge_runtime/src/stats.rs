//! Stats of the game and what changes them: upgrades, buffs, items.
//!
//! A source hands in its modifiers, usually a list column of a table row,
//! and the game asks for a base value with everything on top:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use mge_runtime::prelude::*;
//! #[derive(Reflect, Default, Clone)]
//! struct UpgradeRow {
//!     id: String,
//!     effects: Vec<Modifier>,
//! }
//!
//! fn bought(tables: Tables, mut stats: ResMut<Stats>) {
//!     for (id, row) in tables.rows::<UpgradeRow>("upgrades") {
//!         stats.set(&id, &row.effects, 1);
//!     }
//! }
//!
//! fn produce(stats: Res<Stats>) {
//!     let per_second = stats.value("production/cursor", Big::from(0.1));
//! }
//! ```
//!
//! The result is `(base + add) * (1 + increase) * more`. A modifier on
//! `production` also changes `production/cursor`.

use bevy::prelude::*;
use mge_num::{Big, Modifier, Total};

/// What one source changes.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    name: String,
    modifiers: Vec<Modifier>,
    level: u64,
}

impl Source {
    /// What it adds to `stat`, `None` when it does not touch it.
    fn total(&self, stat: &str) -> Option<Total> {
        let mut total = None;
        for modifier in &self.modifiers {
            if modifier.applies_to(stat) {
                total
                    .get_or_insert_with(Total::default)
                    .stack(modifier, self.level);
            }
        }
        total
    }
}

/// Every modifier that is active, by the source it comes from.
#[derive(Resource, Debug, Default)]
pub struct Stats {
    /// In the order they were first set.
    sources: Vec<Source>,
    revision: u64,
}

impl Stats {
    /// Sets what a source (an upgrade, a buff, ...) changes, replacing what
    /// it changed before. Level 0 removes it.
    pub fn set(&mut self, source: &str, modifiers: &[Modifier], level: u64) {
        if level == 0 || modifiers.is_empty() {
            self.remove(source);
            return;
        }
        match self.sources.iter_mut().find(|known| known.name == source) {
            Some(known) if known.level == level && known.modifiers == modifiers => return,
            Some(known) => {
                known.modifiers = modifiers.to_vec();
                known.level = level;
            }
            None => self.sources.push(Source {
                name: source.to_owned(),
                modifiers: modifiers.to_vec(),
                level,
            }),
        }
        self.revision += 1;
    }

    pub fn remove(&mut self, source: &str) {
        let before = self.sources.len();
        self.sources.retain(|known| known.name != source);
        if self.sources.len() != before {
            self.revision += 1;
        }
    }

    pub fn clear(&mut self) {
        if !self.sources.is_empty() {
            self.sources.clear();
            self.revision += 1;
        }
    }

    /// The level a source was set with, 0 when it is not there.
    pub fn level(&self, source: &str) -> u64 {
        let found = self.sources.iter().find(|known| known.name == source);
        found.map_or(0, |known| known.level)
    }

    /// `base` with everything that applies to `stat`.
    pub fn value(&self, stat: &str, base: Big) -> Big {
        self.total(stat).apply(base)
    }

    /// Everything that applies to `stat` put together.
    pub fn total(&self, stat: &str) -> Total {
        let mut total = Total::default();
        for source in &self.sources {
            if let Some(part) = source.total(stat) {
                total.merge(&part);
            }
        }
        total
    }

    /// The sources that change a stat with what each one adds, for tooltips.
    /// In the order they were first set.
    pub fn sources(&self, stat: &str) -> Vec<(&str, Total)> {
        let sources = self.sources.iter();
        sources
            .filter_map(|source| Some((source.name.as_str(), source.total(stat)?)))
            .collect()
    }

    /// Counts up on every change, so games can recompute only then.
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
