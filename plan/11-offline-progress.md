# 11 – Offline progress and prestige

## Goal

When the player returns after hours, the game credits what would have been earned, shows
a "welcome back" summary, and cannot be cheated trivially by changing the system clock.
Prestige resets clear chosen parts of the state. Both are generic mechanics on top of the
save crate.

## Scope

- In `mge_save`: elapsed-time calculation with clamps, an `OfflineProgress` message,
  a simulation helper, clock sanity checks, reset groups for prestige.
- Game side: how to make the economy steppable (rules, with an example).

Not in scope: server-validated time, the economy itself, the welcome-back screen layout
(built with plan 08/09 from the data provided here).

## Current state

After plan 10 a save stores `saved_at` (unix seconds) and `PlayTime`. Nothing computes
elapsed time. The game's economy does not exist yet.

## Decisions

1. **The crate reports elapsed time; the game computes rewards** through a function it
   registers. The crate offers two ready strategies (analytic and stepped) because
   doing this wrong (simulating second by second for a week) is the classic mistake.
2. **Time source**: system wall clock (`SystemTime`), cross-checked with a monotonic
   counter stored in the save. No network time. Steam server time is used when plan 15
   is present (hook provided here).
3. **Clamps instead of trust**: negative elapsed time → 0; elapsed time above a
   game-defined cap → cap. A clock moved backwards flags the save, the game decides.
4. Prestige is "reset every section in group X to default, keep the rest", plus a
   message so game code can grant prestige currency before the reset.

## API (additions to `mge_save`)

```rust
pub struct OfflineSettings {
    /// Longest time that is credited, seconds. Default 8 hours.
    pub cap: f64,
    /// Shorter absences are ignored (alt-tab, restart). Default 60 s.
    pub minimum: f64,
    /// Share of normal production while away, 0..=1. Default 1.0.
    pub efficiency: f64,
}
// field `offline: Option<OfflineSettings>` on SavePlugin, None = feature off

/// Sent once after a save was loaded and enough time passed.
#[derive(Message, Debug, Clone)]
pub struct OfflineProgress {
    /// Seconds to credit, after clamps (not yet multiplied by efficiency).
    pub seconds: f64,
    /// Real seconds since the save, before the cap.
    pub away: f64,
    pub capped: bool,
    /// The clock went backwards since the last save.
    pub clock_suspicious: bool,
    pub efficiency: f64,
}

/// Where "now" comes from. Replaceable for tests and Steam.
#[derive(Resource)]
pub struct SaveClock { pub now: Box<dyn Fn() -> u64 + Send + Sync>, pub paused: bool }

pub fn elapsed(saved_at: u64, now: u64, settings: &OfflineSettings) -> Elapsed;   // pure
pub struct Elapsed { pub seconds: f64, pub away: f64, pub capped: bool, pub backwards: bool }
```

Additional fields written to the save document: `"last_seen": <unix seconds>` updated at
every save, and `"highest_seen"`: the largest `now` ever observed. `now < highest_seen − 300`
→ `clock_suspicious` (5 minutes tolerance for clock sync). When suspicious, `seconds`
is 0 and `highest_seen` is kept, so setting the clock forward, collecting, and setting it
back does not allow a second collection: the next legitimate credit only starts after
real time passes `highest_seen`.

### Simulation helpers (`offline.rs`)

```rust
/// Calls `step(dt)` with growing steps so that long absences cost few iterations:
/// at most `max_steps` calls, each at most `max_dt` unless the remaining time needs more.
pub fn simulate(seconds: f64, max_steps: u32, mut step: impl FnMut(f64));
```

Step plan: `n = min(max_steps, ceil(seconds / base_dt))`, equal steps of `seconds / n`.
Default recommendation `max_steps = 1000`. Document the two strategies:

- **Analytic** (preferred): production per second is constant while away →
  `gain = rate * seconds * efficiency`. Exact and free. Use when nothing is bought
  automatically.
- **Stepped**: when autobuyers/unlocks change rates over time → `simulate` with the same
  `tick(dt)` function the game uses online. Requires that `tick` is correct for large
  `dt` (see rules).

### Rules for the game's economy (write these into the crate docs)

1. All economy state lives in resources that are save sections; no economy state in
   components of UI or map entities (or use `save_component`).
2. One function `fn tick(state: &mut Economy, tables: &Balance, dt: f64)` advances the
   economy; the frame system calls it with the frame delta, offline progress with big
   steps. No `Time` access inside.
3. `tick` must be linear-safe: `production = rate * dt`, never "per frame" amounts,
   and timers handled as `while timer >= period { .. }` with a cap on iterations, or
   arithmetically (`count = floor(timer / period)`).
4. Buying inside `tick` (autobuyers) uses `Growth::affordable` (plan 06) for bulk, not a
   loop per unit.
5. Random outcomes during offline time use expected values, not rolls.

### Prestige / reset groups

```rust
pub trait SaveAppExt {
    /// As `save_resource`, and the resource is reset by `Saves::reset(group)`.
    fn save_resource_in<T: Resource + SaveSection>(&mut self, group: &'static str) -> &mut Self;
}
impl Saves<'_, '_> {
    /// Resets every section of the group to its default and saves.
    pub fn reset(&mut self, group: &str);
}
#[derive(Message, Debug, Clone)] pub struct BeforeReset { pub group: String }
#[derive(Message, Debug, Clone)] pub struct AfterReset { pub group: String }
```

`reset` is deferred: it writes `BeforeReset`, and an exclusive system in the next
`PostUpdate` performs the reset, then writes `AfterReset` and saves. Game code grants
prestige currency in a system reading `BeforeReset` (it still sees the old state; the
currency lives in a section of another group). Entity state (`save_component`) takes a
group the same way.

Before a reset the crate copies the slot to `<slot>.before-<group>.json` (one file,
overwritten each time) – cheap insurance against an accidental prestige.

### Welcome-back data

`OfflineProgress` plus whatever the game measured. Recommended pattern (docs + example):
snapshot the currencies before applying offline progress, diff after, write the diffs to
`UiValues` (`offline_gold`, `offline_time`) and `ui.push("welcome_back")`.
`mge_num::duration` (plan 06) formats the time.

## Editor

None. As a testing aid `mge_save` reads the env var `MGE_OFFLINE_SECONDS`: when set, the
next load reports that many seconds as away time regardless of the clock
(`MGE_OFFLINE_SECONDS=3600 cargo run`).

## Steps

1. `elapsed` pure function + clock fields in the document + tests.
2. `OfflineProgress` message after load; `SaveClock`; env override.
3. `simulate` + docs for the rules.
4. Reset groups, `BeforeReset`/`AfterReset`, pre-reset copy.
5. Game: `Economy` section, `tick`, analytic offline gain, welcome-back interface,
   one prestige reset.

## Tests

- `elapsed_is_zero_for_a_clock_in_the_past`, `elapsed_is_capped`,
  `short_absences_are_ignored`, `a_clock_set_back_is_suspicious`,
  `collecting_twice_by_moving_the_clock_fails` (sequence: save at T, load at T+8h, save,
  load at T+1h → 0 seconds, load at T+9h → 1h),
  `simulate_never_exceeds_the_step_limit`, `simulate_covers_the_whole_time`
  (sum of dt equals seconds within 1e-6), `the_override_wins_over_the_clock`,
  `a_reset_only_touches_its_group`, `before_reset_sees_the_old_state`,
  `a_reset_keeps_a_copy`.

## Done when

- Setting "simulate offline seconds" to 28 800 and pressing Play shows the welcome-back
  screen with 8 hours of earnings.
- Moving the system clock back does not credit time twice.
- A prestige resets the run sections and keeps the prestige section.

## Pitfalls

- Use unix seconds as `u64`; never store `Instant` (not comparable across runs).
- `SystemTime::now()` can be before `UNIX_EPOCH` on broken clocks: handle the `Err`.
- Do not apply offline progress before tables are loaded (`Tables::ready()`), otherwise
  rates are zero. Order: tables ready → load save → `OfflineProgress`.
- Autosave must be paused (`SaveClock::paused`) until the first load finished.
- A cap is game design, not a bug; show "capped at 8h" to the player when `capped`.
