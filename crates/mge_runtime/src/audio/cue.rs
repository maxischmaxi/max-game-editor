//! How a cue varies and limits itself. Plain data, no audio backend.

use std::collections::VecDeque;

use mge_format::CueDef;

/// What a cue remembers between plays.
#[derive(Debug, Clone)]
pub struct CueState {
    seed: u64,
    last_file: Option<usize>,
    last_played: Option<f64>,
    /// Ids of what still plays, the oldest first.
    live: VecDeque<u64>,
}

impl Default for CueState {
    fn default() -> Self {
        Self::new(0x9E37_79B9_7F4A_7C15)
    }
}

/// One play of a cue.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Variation {
    /// Index into the files of the cue.
    pub file: usize,
    pub volume: f32,
    pub pitch: f32,
    /// An older play that has to end for this one.
    pub stolen: Option<u64>,
}

impl CueState {
    pub fn new(seed: u64) -> Self {
        Self {
            // xorshift never leaves zero
            seed: seed.max(1),
            last_file: None,
            last_played: None,
            live: VecDeque::new(),
        }
    }

    fn next(&mut self) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }

    /// From -1 to 1.
    fn spread(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }

    /// Decides whether the cue plays at `now` (seconds) and how. `id` names
    /// the new play, `alive` says which earlier ones still sound.
    pub fn start(
        &mut self,
        def: &CueDef,
        now: f64,
        id: u64,
        alive: impl Fn(u64) -> bool,
    ) -> Option<Variation> {
        if def.files.is_empty() {
            return None;
        }
        if (self.last_played).is_some_and(|last| now - last < f64::from(def.cooldown)) {
            return None;
        }
        self.live.retain(|id| alive(*id));
        let mut stolen = None;
        let limit = usize::from(def.max_instances);
        if limit > 0 && self.live.len() >= limit {
            if !def.steal_oldest {
                return None;
            }
            stolen = self.live.pop_front();
        }
        let count = def.files.len();
        let file = match self.last_file {
            // never the same file twice in a row
            Some(last) if count > 1 => {
                let pick = (self.next() % (count as u64 - 1)) as usize;
                if pick >= last { pick + 1 } else { pick }
            }
            _ => (self.next() % count as u64) as usize,
        };
        let volume = def.volume * (1.0 + def.volume_jitter * self.spread());
        let pitch = def.pitch * (1.0 + def.pitch_jitter * self.spread());
        self.last_file = Some(file);
        self.last_played = Some(now);
        self.live.push_back(id);
        Some(Variation {
            file,
            volume: volume.max(0.0),
            pitch: pitch.max(0.01),
            stolen,
        })
    }
}

#[cfg(test)]
mod tests {
    use mge_format::AssetRef;

    use super::*;

    fn cue(files: usize) -> CueDef {
        CueDef {
            files: (0..files)
                .map(|file| AssetRef::new(format!("assets/{file}.ogg")))
                .collect(),
            max_instances: 0,
            ..Default::default()
        }
    }

    #[test]
    fn the_same_file_is_not_picked_twice_in_a_row() {
        let def = cue(3);
        let mut state = CueState::default();
        let mut last = usize::MAX;
        let mut seen = [false; 3];
        for play in 0..200 {
            let file = state.start(&def, play as f64, play, |_| true).unwrap().file;
            assert_ne!(file, last);
            seen[file] = true;
            last = file;
        }
        assert_eq!(seen, [true; 3]);
        // a single file has no choice
        let def = cue(1);
        assert_eq!(state.start(&def, 500.0, 0, |_| true).unwrap().file, 0);
        assert_eq!(state.start(&def, 501.0, 0, |_| true).unwrap().file, 0);
        assert_eq!(state.start(&cue(0), 502.0, 0, |_| true), None);
    }

    #[test]
    fn jitter_stays_in_range() {
        let def = CueDef {
            volume: 0.8,
            volume_jitter: 0.25,
            pitch: 1.2,
            pitch_jitter: 0.1,
            ..cue(2)
        };
        let mut state = CueState::default();
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for play in 0..500 {
            let varied = state.start(&def, play as f64, play, |_| true).unwrap();
            assert!((0.6..=1.0).contains(&varied.volume), "{}", varied.volume);
            assert!((1.08..=1.32).contains(&varied.pitch), "{}", varied.pitch);
            low = low.min(varied.pitch);
            high = high.max(varied.pitch);
        }
        // the range is used, not only its middle
        assert!(low < 1.1 && high > 1.3);
    }

    #[test]
    fn a_cooldown_drops_fast_repeats() {
        let def = CueDef {
            cooldown: 0.5,
            ..cue(1)
        };
        let mut state = CueState::default();
        assert!(state.start(&def, 10.0, 1, |_| true).is_some());
        assert!(state.start(&def, 10.2, 2, |_| true).is_none());
        assert!(state.start(&def, 10.49, 3, |_| true).is_none());
        assert!(state.start(&def, 10.5, 4, |_| true).is_some());
    }

    #[test]
    fn the_instance_limit_steals_the_oldest() {
        let mut def = CueDef {
            max_instances: 2,
            ..cue(1)
        };
        let mut state = CueState::default();
        assert_eq!(state.start(&def, 0.0, 1, |_| true).unwrap().stolen, None);
        assert_eq!(state.start(&def, 1.0, 2, |_| true).unwrap().stolen, None);
        assert_eq!(state.start(&def, 2.0, 3, |_| true).unwrap().stolen, Some(1));
        // what ended on its own makes room
        assert_eq!(
            state.start(&def, 3.0, 4, |id| id != 2).unwrap().stolen,
            None
        );
        def.steal_oldest = false;
        assert_eq!(state.start(&def, 4.0, 5, |_| true), None);
        assert!(state.start(&def, 5.0, 6, |id| id != 3).is_some());
    }
}
