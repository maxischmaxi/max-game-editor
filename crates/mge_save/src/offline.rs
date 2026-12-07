//! Time away from the game, and what to do with it.
//!
//! The crate says how long the player was away, the game says what that is
//! worth. Two ways to do that:
//!
//! - **Analytic** (preferred): while away the production per second does not
//!   change, so `gain = rate * seconds * efficiency`. Exact and free. Use it
//!   when nothing is bought on its own.
//! - **Stepped**: autobuyers and unlocks change the rates over time, so the
//!   time is replayed with [`simulate`] and the same `tick(dt)` the game uses
//!   while it runs.
//!
//! # Rules for an economy that can be stepped
//!
//! 1. All economy state lives in resources that are save sections. None of it
//!    sits in components of interface or map entities, unless those are saved
//!    with `save_component`.
//! 2. One function `fn tick(state: &mut Economy, balance: &Balance, dt: f64)`
//!    advances the economy. The frame system calls it with the frame delta,
//!    offline progress with big steps. It never reads `Time`.
//! 3. `tick` is correct for a big `dt`: `production = rate * dt`, never an
//!    amount per frame. Timers are worked off arithmetically
//!    (`count = floor(timer / period)`) or in a loop with a limit.
//! 4. Buying inside `tick` buys in bulk (`Growth::affordable` of `mge_num`),
//!    not unit by unit.
//! 5. Chance during offline time pays its expected value, nothing is rolled.
//!
//! # Welcome back
//!
//! Take the currencies before the offline time is credited, compare after,
//! write the difference into the values of the interface (`offline_gold`,
//! `offline_time` with `mge_num::duration`) and push a "welcome back" screen.
//! Show "capped" to the player when [`OfflineProgress::capped`] is set: a cap
//! is game design, not a bug.
//!
//! Load the save only once the tables of the game are there, the rates are
//! zero before. For trying it out: `MGE_OFFLINE_SECONDS=3600 cargo run`.

use bevy::prelude::*;

/// The clock may be this far behind the latest time a save has seen, clocks
/// get synchronised.
pub const TOLERANCE: u64 = 300;
/// Env var with the seconds the next load takes the player to have been away.
pub const OVERRIDE: &str = "MGE_OFFLINE_SECONDS";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfflineSettings {
    /// Longest time that is credited, seconds.
    pub cap: f64,
    /// Shorter absences are ignored (alt-tab, restart).
    pub minimum: f64,
    /// Share of normal production while away, 0..=1.
    pub efficiency: f64,
}

impl Default for OfflineSettings {
    fn default() -> Self {
        Self {
            cap: 8.0 * 3600.0,
            minimum: 60.0,
            efficiency: 1.0,
        }
    }
}

/// Sent once after a save was loaded and enough time passed.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct OfflineProgress {
    /// Seconds to credit, after clamps (not yet multiplied by efficiency).
    pub seconds: f64,
    /// Real seconds since the save, before the cap.
    pub away: f64,
    pub capped: bool,
    /// The clock went backwards since the last save, nothing is credited.
    pub clock_suspicious: bool,
    pub efficiency: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Elapsed {
    /// Seconds to credit.
    pub seconds: f64,
    /// Seconds since the save, never negative.
    pub away: f64,
    pub capped: bool,
    /// The save is from after `now`.
    pub backwards: bool,
}

/// What an absence of `away` seconds is credited as.
pub fn clamped(away: f64, settings: &OfflineSettings) -> Elapsed {
    let backwards = away < 0.0;
    let away = if away.is_finite() { away.max(0.0) } else { 0.0 };
    let capped = away > settings.cap;
    let seconds = if away < settings.minimum {
        0.0
    } else {
        away.min(settings.cap.max(0.0))
    };
    Elapsed {
        seconds,
        away,
        capped,
        backwards,
    }
}

/// The time between a save and now, both in unix seconds.
pub fn elapsed(saved_at: u64, now: u64, settings: &OfflineSettings) -> Elapsed {
    if now < saved_at {
        return Elapsed {
            backwards: true,
            ..clamped(0.0, settings)
        };
    }
    clamped((now - saved_at) as f64, settings)
}

/// Whether the clock was set back behind what a save has already seen.
pub fn suspicious(highest_seen: u64, now: u64) -> bool {
    now.saturating_add(TOLERANCE) < highest_seen
}

/// Calls `step(dt)` for the whole of `seconds` in equal steps: steps of one
/// second, or longer ones when that would take more than `max_steps` calls.
/// 1000 steps are a good limit.
pub fn simulate(seconds: f64, max_steps: u32, step: impl FnMut(f64)) {
    simulate_from(seconds, 1.0, max_steps, step);
}

/// As [`simulate`], with steps of `base_dt` seconds where the limit allows.
pub fn simulate_from(seconds: f64, base_dt: f64, max_steps: u32, mut step: impl FnMut(f64)) {
    if !seconds.is_finite() || seconds <= 0.0 || max_steps == 0 {
        return;
    }
    let wanted = (seconds / base_dt.max(f64::MIN_POSITIVE)).ceil();
    let steps = wanted.clamp(1.0, f64::from(max_steps)) as u32;
    let dt = seconds / f64::from(steps);
    for _ in 0..steps {
        step(dt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3600;

    #[test]
    fn elapsed_is_zero_for_a_clock_in_the_past() {
        let found = elapsed(10 * HOUR, 9 * HOUR, &OfflineSettings::default());
        assert_eq!(found.seconds, 0.0);
        assert_eq!(found.away, 0.0);
        assert!(found.backwards);
    }

    #[test]
    fn elapsed_is_capped() {
        let found = elapsed(0, 20 * HOUR, &OfflineSettings::default());
        assert_eq!(found.seconds, 8.0 * 3600.0);
        assert_eq!(found.away, 20.0 * 3600.0);
        assert!(found.capped);
        assert!(!elapsed(0, 2 * HOUR, &OfflineSettings::default()).capped);
    }

    #[test]
    fn short_absences_are_ignored() {
        let settings = OfflineSettings::default();
        assert_eq!(elapsed(100, 159, &settings).seconds, 0.0);
        assert_eq!(elapsed(100, 159, &settings).away, 59.0);
        assert_eq!(elapsed(100, 160, &settings).seconds, 60.0);
    }

    #[test]
    fn a_clock_set_back_is_suspicious() {
        assert!(suspicious(10 * HOUR, 9 * HOUR));
        // clocks get corrected by a few minutes
        assert!(!suspicious(10 * HOUR, 10 * HOUR - 200));
        assert!(!suspicious(10 * HOUR, 11 * HOUR));
    }

    #[test]
    fn simulate_never_exceeds_the_step_limit() {
        for (seconds, limit) in [(7.0 * 86400.0, 1000), (0.5, 1000), (2000.5, 10), (3.0, 1)] {
            let mut calls = 0;
            simulate(seconds, limit, |_| calls += 1);
            assert!(calls >= 1 && calls <= limit, "{seconds}: {calls}");
        }
        let mut calls = 0;
        simulate(-5.0, 1000, |_| calls += 1);
        simulate(f64::NAN, 1000, |_| calls += 1);
        assert_eq!(calls, 0);
    }

    #[test]
    fn simulate_covers_the_whole_time() {
        for seconds in [0.3, 59.0, 3600.7, 7.0 * 86400.0] {
            let mut sum = 0.0;
            simulate(seconds, 1000, |dt| sum += dt);
            assert!((sum - seconds).abs() < 1e-6, "{seconds}: {sum}");
        }
        // short times are not stretched into long steps
        let mut longest: f64 = 0.0;
        simulate(90.5, 1000, |dt| longest = longest.max(dt));
        assert!(longest <= 1.0);
    }
}
