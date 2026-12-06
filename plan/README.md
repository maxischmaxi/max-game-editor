# Plans: from editor to a shippable game

These files describe every feature that is missing before a real game (first target: the
incremental game in `/code/max-incremental`) can be released with this editor and runtime.
Each file is an implementation plan for exactly one feature and is written so that it can be
implemented on its own, in order, by someone who has not seen the discussion behind it.

**Read `00-conventions.md` first.** It holds the rules and checklists every plan relies on
(how to add a component, a document kind, a panel, a window, a workspace, how to test).
The plans refer to it as "conventions §n" instead of repeating it.

## Order

The numbers are the recommended order. "Needs" lists plans that must be finished first.

| # | File | What | Needs |
|---|------|------|-------|
| 01 | `01-hot-reload.md` | Hot reload, live save, launch variables, game configuration | – |
| 02 | `02-game-components.md` | Typed game components, entity references, enums, lists | 01 |
| 03 | `03-markers.md` | Visible, clickable markers for logic entities | 02 |
| 04 | `04-interaction.md` | Clickable and hoverable world objects at runtime | 02 |
| 05 | `05-trigger-zones.md` | Enter/exit events for sensor colliders | 02 |
| 06 | `06-big-numbers.md` | `mge_num`: numbers beyond f64, formatting, growth math | – |
| 07 | `07-data-tables.md` | Data tables (generators, upgrades, costs) with a table editor | 02, 06 |
| 08 | `08-ui-runtime.md` | Game UI documents and their runtime (`bevy_ui`) | 06 |
| 09 | `09-ui-editor.md` | UI workspace in the editor | 08 |
| 10 | `10-savegame.md` | `mge_save`: save files, slots, migration, autosave | 06 |
| 11 | `11-offline-progress.md` | Offline progress and prestige resets | 10 |
| 12 | `12-audio.md` | Sounds, music, buses, volume settings | 02 |
| 13 | `13-particles.md` | Particle effects and a VFX workspace | – |
| 14 | `14-build-packaging.md` | Build window: export + release build + distributable folder | 01 |
| 15 | `15-steam.md` | Steam: achievements, cloud saves, upload | 10, 14 |
| 16 | `16-input-mapping.md` | Actions, rebinding, gamepad | 08 (for the rebind menu) |
| 17 | `17-localization.md` | String tables and language switching | 07, 08 |
| 18 | `18-character-controller.md` | Kinematic character controller in the runtime | – |
| 19 | `19-navigation.md` | Navmesh bake and path following for NPCs | 18 |
| 20 | `20-paths.md` | Spline paths placed in maps | 02 |
| 21 | `21-water.md` | Water surfaces | – |
| 22 | `22-decals.md` | Decals | – |
| 23 | `23-sprites-2d.md` | Sprite atlas and sprite animation | – |
| 24 | `24-web-target.md` | Web (wasm) build | 10, 12, 14 |
| 25 | `25-impostor-verification.md` | The three open items of `TODO.md` | – |

Minimum for a first playable incremental game: 01, 02, 06, 07, 08, 10, 11.
Minimum for a release: add 12, 13, 14 (and 15 for Steam).

## How a plan file is built

Every file has the same sections:

1. **Goal** – what exists afterwards and why it is needed.
2. **Scope / not in scope** – hard limits. Do not implement things listed as not in scope.
3. **Current state** – what the code does today, with paths.
4. **Decisions** – what was chosen, what was rejected, and why. Do not re-decide these.
5. **Data format** – exact Rust types for `mge_format` (or the new crate).
6. **Runtime** – components, systems, events and the API game code calls.
7. **Editor** – where the UI lives, which helpers it uses, how edits are recorded.
8. **Export** – what the export has to write.
9. **Steps** – ordered; the workspace compiles and all tests pass after each step.
10. **Tests** – required tests with their names.
11. **Done when** – acceptance checklist.
12. **Pitfalls** – things that are easy to get wrong.

## Verified versions

All API names in these plans were checked against the sources on 2026-12-06:
Bevy 0.20.1, avian3d 0.8.0, bevy_egui 0.43.1, egui 0.36.2, egui_dock 0.21.1, Rust 1.97.1.
Bevy 0.20 differs a lot from older versions (see conventions §9). When a plan and the
compiler disagree, read the crate source in
`~/.cargo/registry/src/index.crates.io-*/<crate>-<version>/` instead of guessing.

Statements marked **UNVERIFIED** could not be checked and must be tested in the plan's
first step before anything is built on them.

## Deliberately not planned

- Cutscenes / sequencer, dialogue system, quest system: game specific, build in the game.
- Multiplayer, modding support, Android/iOS, consoles.
- Light baking (Bevy 0.20 can show lightmaps and irradiance volumes but has no baker).
- Visual scripting. Game logic is Rust code in the game crate.
- A play button or in-editor play mode. The game is its own crate and is started from a
  terminal; the editor only writes the files it reloads (see plan 01).
