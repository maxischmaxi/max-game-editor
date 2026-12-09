//! How long the frames take, and which part of the runtime takes how much of them.
//!
//! [`Profile`] times the sections of the runtime by systems that run right
//! before and right after their sets. What runs alongside a section on other
//! threads counts as part of it, so the times say where a frame waits, not
//! how much work each part does alone; spans for a real profiler come with
//! the feature `trace_tracy`.
//!
//! The editor sets [`MgePlugin::profile`](crate::MgePlugin::profile) and reads
//! [`Profile::snapshot`]. A game it starts gets `MGE_PROFILE=<file>` and writes
//! its snapshot there as RON a few times a second.

use std::collections::VecDeque;
use std::path::PathBuf;

use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::entity::Entities;
use bevy::ecs::schedule::{InternedScheduleLabel, InternedSystemSet, ScheduleLabel, SystemSet};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::anim::MgeAnimSystems;
use crate::behavior::BehaviorTick;
use crate::controller::CharacterTick;
use crate::joint::JointTick;
use crate::nav::NavTick;
use crate::perception::PerceptionTick;
use crate::ragdoll::RagdollTick;
use crate::vehicle::VehicleTick;

/// How many frames the graph and the times look back.
pub const FRAMES: usize = 240;
/// Seconds between two snapshots.
const EVERY: f32 = 0.25;

/// The times of a moment, for the profiler of the editor.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileSnapshot {
    /// Milliseconds of the last frames, the oldest first.
    pub frames: Vec<f32>,
    /// The sections of the runtime, in the order they run.
    pub sections: Vec<SectionTime>,
    /// Passes of the renderer, when it measures them.
    pub passes: Vec<PassTime>,
    pub entities: u32,
}

impl ProfileSnapshot {
    /// The mean of the frames and the slowest of them, in milliseconds.
    pub fn frame_times(&self) -> (f32, f32) {
        if self.frames.is_empty() {
            return (0.0, 0.0);
        }
        let mean = self.frames.iter().sum::<f32>() / self.frames.len() as f32;
        (mean, self.frames.iter().copied().fold(0.0, f32::max))
    }

    /// The frame time that only one frame in `share` is slower than, like 0.01.
    pub fn slow_frame(&self, share: f32) -> f32 {
        let mut sorted = self.frames.clone();
        sorted.sort_by(f32::total_cmp);
        let Some(last) = sorted.len().checked_sub(1) else {
            return 0.0;
        };
        sorted[((last as f32) * (1.0 - share)).round() as usize]
    }
}

/// Milliseconds a frame spends in a section.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SectionTime {
    pub name: String,
    pub mean: f32,
    pub peak: f32,
}

/// Milliseconds of a pass of the renderer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PassTime {
    pub name: String,
    pub cpu: f32,
    pub gpu: Option<f32>,
}

/// One section: its name, the schedule its sets run in and the sets it spans.
/// `last` has to run after `first`.
struct Section {
    name: &'static str,
    schedule: InternedScheduleLabel,
    first: InternedSystemSet,
    last: InternedSystemSet,
}

fn sections() -> Vec<Section> {
    let one = |name, schedule: InternedScheduleLabel, set: InternedSystemSet| Section {
        name,
        schedule,
        first: set,
        last: set,
    };
    let fixed = FixedUpdate.intern();
    #[allow(unused_mut)]
    let mut list = vec![
        one("perception", fixed, PerceptionTick.intern()),
        one("behavior", fixed, BehaviorTick.intern()),
        one("navigation", fixed, NavTick.intern()),
        one("characters", fixed, CharacterTick.intern()),
        one("vehicles", fixed, VehicleTick.intern()),
        one("ragdolls", fixed, RagdollTick.intern()),
        one("joints", fixed, JointTick.intern()),
    ];
    #[cfg(feature = "avian3d")]
    list.push(Section {
        name: "physics",
        schedule: FixedPostUpdate.intern(),
        first: avian3d::prelude::PhysicsSystems::First.intern(),
        last: avian3d::prelude::PhysicsSystems::Last.intern(),
    });
    list.push(Section {
        name: "animation",
        schedule: PostUpdate.intern(),
        first: MgeAnimSystems::Advance.intern(),
        last: MgeAnimSystems::Ik.intern(),
    });
    list
}

/// What the profiler measured.
#[derive(Resource)]
pub struct Profile {
    /// Measures while set. Nothing costs more than a look at it when not.
    pub on: bool,
    names: Vec<&'static str>,
    frames: VecDeque<f32>,
    /// Milliseconds per section of the frames, like `frames`.
    spent: Vec<VecDeque<f32>>,
    /// Milliseconds of the frame that runs, fixed steps add up.
    now: Vec<f32>,
    started: Vec<Option<Instant>>,
    /// The game writes its snapshots here, the browser has no files.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    file: Option<PathBuf>,
    wait: f32,
    snapshot: ProfileSnapshot,
}

impl Profile {
    fn new(names: Vec<&'static str>, file: Option<PathBuf>) -> Self {
        let count = names.len();
        Self {
            on: true,
            names,
            frames: VecDeque::with_capacity(FRAMES),
            spent: vec![VecDeque::with_capacity(FRAMES); count],
            now: vec![0.0; count],
            started: vec![None; count],
            file,
            wait: 0.0,
            snapshot: ProfileSnapshot::default(),
        }
    }

    /// The times as of the last snapshot.
    pub fn snapshot(&self) -> &ProfileSnapshot {
        &self.snapshot
    }

    fn start(&mut self, section: usize) {
        if self.on {
            self.started[section] = Some(Instant::now());
        }
    }

    fn stop(&mut self, section: usize) {
        if let Some(started) = self.started[section].take() {
            self.now[section] += started.elapsed().as_secs_f32() * 1000.0;
        }
    }

    /// Ends a frame of `ms` milliseconds.
    fn turn(&mut self, ms: f32) {
        let keep = |ring: &mut VecDeque<f32>, value| {
            if ring.len() == FRAMES {
                ring.pop_front();
            }
            ring.push_back(value);
        };
        keep(&mut self.frames, ms);
        for (ring, now) in self.spent.iter_mut().zip(&mut self.now) {
            keep(ring, std::mem::take(now));
        }
    }

    fn take_snapshot(&self, passes: Vec<PassTime>, entities: u32) -> ProfileSnapshot {
        let sections = (self.names.iter().zip(&self.spent))
            .map(|(name, ring)| SectionTime {
                name: (*name).to_owned(),
                mean: ring.iter().sum::<f32>() / ring.len().max(1) as f32,
                peak: ring.iter().copied().fold(0.0, f32::max),
            })
            .collect();
        ProfileSnapshot {
            frames: self.frames.iter().copied().collect(),
            sections,
            passes,
            entities,
        }
    }
}

/// The passes of the renderer at the top, without the ones nested in them.
fn passes(diagnostics: &DiagnosticsStore) -> Vec<PassTime> {
    let mut passes: Vec<PassTime> = Vec::new();
    for diagnostic in diagnostics.iter() {
        let Some(value) = diagnostic.smoothed() else {
            continue;
        };
        let path = diagnostic.path().as_str();
        let Some(pass) = path.strip_prefix("render/") else {
            continue;
        };
        if pass.matches('/').count() != 1 {
            continue;
        }
        let (name, gpu) = match (
            pass.strip_suffix("/elapsed_cpu"),
            pass.strip_suffix("/elapsed_gpu"),
        ) {
            (Some(name), _) => (name, false),
            (_, Some(name)) => (name, true),
            _ => continue,
        };
        let index = match passes.iter().position(|known| known.name == name) {
            Some(index) => index,
            None => {
                passes.push(PassTime {
                    name: name.to_owned(),
                    ..default()
                });
                passes.len() - 1
            }
        };
        let value = value as f32;
        if gpu {
            passes[index].gpu = Some(value);
        } else {
            passes[index].cpu = value;
        }
    }
    passes.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    passes
}

fn turn(time: Res<Time<Real>>, mut profile: ResMut<Profile>) {
    if profile.on && time.delta_secs() > 0.0 {
        profile.turn(time.delta_secs() * 1000.0);
    }
}

fn publish(
    time: Res<Time<Real>>,
    mut profile: ResMut<Profile>,
    diagnostics: Option<Res<DiagnosticsStore>>,
    entities: &Entities,
) {
    if !profile.on {
        return;
    }
    profile.wait -= time.delta_secs();
    if profile.wait > 0.0 {
        return;
    }
    profile.wait = EVERY;
    let passes = diagnostics.map_or_else(Vec::new, |diagnostics| passes(&diagnostics));
    let snapshot = profile.take_snapshot(passes, entities.count_spawned());
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(file) = &profile.file {
        write(file, &snapshot);
    }
    profile.snapshot = snapshot;
}

/// Writes a snapshot so that a reader never sees half of it.
#[cfg(not(target_arch = "wasm32"))]
fn write(file: &std::path::Path, snapshot: &ProfileSnapshot) {
    let Ok(text) = ron::to_string(snapshot) else {
        return;
    };
    let fresh = file.with_extension("new");
    if std::fs::write(&fresh, text).is_ok() {
        let _ = std::fs::rename(&fresh, file);
    }
}

/// Bytes a snapshot is read from at most, a real one has a few kilobytes.
const MOST: u64 = 1 << 20;

/// Reads what a game wrote with `MGE_PROFILE`.
pub fn read(file: &std::path::Path) -> Option<ProfileSnapshot> {
    use std::io::Read;
    let mut text = String::new();
    (std::fs::File::open(file).ok()?.take(MOST))
        .read_to_string(&mut text)
        .ok()?;
    let mut snapshot: ProfileSnapshot = ron::from_str(&text).ok()?;
    let len = snapshot.frames.len();
    snapshot.frames.drain(..len.saturating_sub(FRAMES));
    snapshot.sections.truncate(64);
    snapshot.passes.truncate(64);
    Some(snapshot)
}

pub(crate) fn plugin(app: &mut App, file: Option<PathBuf>) {
    let list = sections();
    let names = list.iter().map(|section| section.name).collect();
    for (index, section) in list.into_iter().enumerate() {
        app.add_systems(
            section.schedule,
            // chained, so the stop never runs first, also around a set without systems
            (
                (move |mut profile: ResMut<Profile>| profile.start(index)).before(section.first),
                (move |mut profile: ResMut<Profile>| profile.stop(index)).after(section.last),
            )
                .chain(),
        );
    }
    let measured = file.is_some();
    app.insert_resource(Profile::new(names, file))
        .add_systems(First, turn)
        .add_systems(Last, publish);
    // the passes of a game started to be measured; the editor does without
    if measured
        && app.is_plugin_added::<bevy::render::RenderPlugin>()
        && !app.is_plugin_added::<bevy::render::diagnostic::RenderDiagnosticsPlugin>()
    {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_sections_are_kept_for_a_while() {
        let mut profile = Profile::new(vec!["a", "b"], None);
        for frame in 0..FRAMES + 10 {
            profile.now[0] = 1.0;
            profile.now[1] = if frame == FRAMES { 9.0 } else { 0.0 };
            profile.turn(frame as f32);
        }
        let snapshot = profile.take_snapshot(Vec::new(), 3);
        assert_eq!(snapshot.frames.len(), FRAMES);
        assert_eq!(snapshot.frames[0], 10.0);
        assert_eq!(snapshot.sections[0].mean, 1.0);
        assert_eq!(snapshot.sections[1].peak, 9.0);
        assert!((snapshot.sections[1].mean - 9.0 / FRAMES as f32).abs() < 1e-6);
        assert_eq!(snapshot.entities, 3);
    }

    #[test]
    fn slow_frames_are_found() {
        let snapshot = ProfileSnapshot {
            frames: (1..=100).map(|ms| ms as f32).collect(),
            ..default()
        };
        assert_eq!(snapshot.frame_times(), (50.5, 100.0));
        assert_eq!(snapshot.slow_frame(0.01), 99.0);
        assert_eq!(ProfileSnapshot::default().slow_frame(0.01), 0.0);
    }
}
