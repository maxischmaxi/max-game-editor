# 25 – Impostor verification and the open TODO items

## Goal

Close the three items in `TODO.md`: confirm on a real GPU that baked impostors look
right, bake vertex-moving custom shaders correctly, and remove the brief overlap of
model and impostor when several cameras disagree.

This plan is verification first: a model implementing it must **look at rendered
output** (screenshots written to disk and inspected), not only run tests.

## Scope

1. A repeatable visual check for the impostor bake (reference vs impostor images).
2. Fixes for whatever the check finds (colour space, normals, the flat card, custom
   shaders).
3. Custom shaders with vertex motion in the normal bake.
4. Per-view LOD switching.

Not in scope: new impostor features (octahedral impostors, parallax), LOD generation
changes, bake speed.

## Current state

- `TODO.md`:
  - "With several cameras around a prefab its models and its impostor overlap for a
    moment where the cameras disagree. Exact switching needs ranges per view."
  - "A custom shader that moves vertices is baked without that in the normals of an
    impostor."
  - "Nothing of the impostor bake has run on a GPU yet: check colours, normals, the
    card that lies flat and custom shaders in the editor."
- Bake: `crates/mge_editor/src/impostor.rs` – render layers `COLOR_LAYER = 31`,
  `NORMAL_LAYER = 30`, `WARM_UP = 40` frames, `BLEED = 8` px, `PATIENCE = 60 s`,
  normal pass through `NormalMaterial` with `SHADER =
  "embedded://mge_editor/impostor_normal.wesl"`, `Msaa::Off` on the bake cameras;
  types `Setup`, `Job`, `Shape`, `Bake`, `Baked`; functions `request`, `begin`, `step`,
  `rows`, `fail`.
- Runtime: `crates/mge_runtime/src/lod.rs` – `MgeLod`, `LodSettings`, `LodCrossfade`,
  `LodLevel(u8)`, `LodOf`, `LodCopyOf`, `LodBias`, `LodOverride`, `MAX_EYES = 4`
  (several cameras are already considered when choosing a level; the choice is one
  level per entity, hence the overlap).
- Custom shaders: `crates/mge_runtime/src/shader_material.rs` (`MgeShaderExt`,
  `ShaderParams`, `TEMPLATE_SHADER`, `TEXTURE_SLOTS = 8`), `template.wesl`.
- The editor can render pictures without interaction: `--shoot` renders template
  pictures (`crates/mge_editor/src/main.rs`, `templates.rs`). This is the mechanism to
  extend for the check.
- Tests: `crates/mge_runtime/tests/lod.rs`, `scatter_lod.rs` run headless (no GPU).

## Part 1 – Visual check harness

### What to build: `mge_editor --check-impostors <out folder>`

A second non-interactive mode next to `--shoot` (read how `--shoot` sets up the app,
waits for assets, captures the frame and exits; copy that structure into
`crates/mge_editor/src/impostor_check.rs`).

For each **case** it writes PNGs and one `report.txt`:

| case | content | purpose |
|---|---|---|
| `colors` | a cube with six flat, saturated face colours (sRGB 255,0,0 etc.) + a mid-grey face (128) | colour space and exposure |
| `normals` | a UV sphere, smooth normals | normal encoding and handedness |
| `lit` | the sphere lit by one directional light from the upper left | lighting on the impostor matches the model |
| `flat` | a wide low model (a 4×0.2×4 slab with a pattern on top) | the card that lies flat |
| `alpha` | a quad with a cut-out leaf texture (alpha mask) | coverage and bleed |
| `shader` | a custom shader material that tints by a parameter | custom fragment shaders |
| `wind` | a custom shader that moves vertices (sway by height) | part 3 |
| `prefab` | a prefab with two models and a child transform | prefab baking |

The case assets are generated in code (meshes from Bevy primitives, textures from
`image` buffers) into a temporary project folder under the out folder, so the check
needs no external files and is deterministic.

Per case, for the views front, 45°, side, top:

1. `ref_<case>_<view>.png` – the real model rendered at the bake's lighting setup, at a
   distance where it covers ~256 px.
2. `imp_<case>_<view>.png` – the impostor (baked through the real `request` path, then
   forced with `LodOverride` to the impostor level) from the same camera.
3. `diff_<case>_<view>.png` – absolute difference ×4.
4. The baked atlas textures themselves: `atlas_<case>_color.png`,
   `atlas_<case>_normal.png`.

`report.txt` per image pair: mean absolute error per channel (0–255), share of pixels
with error > 32, coverage (alpha > 0.5) of ref vs impostor, and PASS/FAIL against
thresholds: mean error ≤ 12, coverage difference ≤ 6 %, for `colors` additionally the
centre pixel of each visible face within ±6 of the expected sRGB value.
Pure function `pub fn compare(a: &RgbaImage, b: &RgbaImage) -> Metrics` with unit
tests.

The process exits with code 0 when all cases pass, 1 otherwise, and prints the report
path. It needs a GPU and a display (or a headless Vulkan device); it is **not** part of
`cargo test`. Add a script `tools/check-impostors.sh` that runs it into
`target/impostor-check/`.

### How to work with it

1. Run it. Open the PNGs (the implementing model must read the images, not just the
   numbers) and write down per case what is wrong.
2. Fix one defect at a time in `impostor.rs` / `impostor_normal.wesl` / the runtime's
   impostor material, re-run, compare.
3. Likely defects and where to look (hypotheses, verify before changing anything):
   - **Colours too dark or washed out**: the bake target's format vs how the atlas is
     saved and loaded (sRGB vs linear; `rows()` reads the target bytes; the image
     asset's `is_srgb`/texture format on load in the runtime; tonemapping applied
     during the bake – the bake camera should use `Tonemapping::None` and no bloom,
     exposure neutral; ambient light during the bake vs unlit albedo capture).
   - **Normals wrong**: encoding `n * 0.5 + 0.5` and decode; view-space vs world-space
     vs card-space convention between `impostor_normal.wesl` and the runtime shader
     that lights the impostor; green channel sign; normal atlas must be loaded as
     **linear**; normals of mirrored/negatively scaled meshes.
   - **Flat card**: orientation and UVs of the horizontal card, which views it is
     blended with, culling (double sided), its bounds when the model is wide.
   - **Alpha/bleed**: `BLEED = 8` px dilation working on premultiplied vs straight
     alpha; dark halos mean colour was not dilated under transparent texels; mip
     levels of the atlas.
   - **Warm-up**: `WARM_UP = 40` frames may be too few for large textures → blurry or
     missing textures in the bake; the check's `shader`/`alpha` cases expose it. Prefer
     waiting for asset load state over a frame count where possible.
4. Each fixed defect gets a line in `report.txt`'s thresholds if it was not caught
   before (tighten the check so it stays fixed).

## Part 2 – Regression safety without a GPU

Whatever is pure in the bake gets unit tests in `impostor.rs` if missing:
atlas layout (`Shape` → cell rects), view directions per cell, bleed/dilation on a
small buffer (`a_transparent_border_takes_the_neighbour_colour`), row flipping in
`rows()`, normal encode/decode round trip (mirror the WESL math in a Rust function
used by the test and by the comparison harness).

## Part 3 – Vertex-moving custom shaders in the normal bake

Problem: the colour pass renders with the model's real material (including a custom
vertex stage), the normal pass swaps in `NormalMaterial`, which uses the plain vertex
transform → normals (and silhouette) of the normal atlas do not match the colour
atlas for swaying foliage etc.

Decision: **bake at rest pose.** An impostor is a static picture; animating vertex
motion cannot be represented in it anyway. So both passes must agree on the
*undisplaced* mesh:

1. Custom shaders get a documented uniform/shader def `MGE_BAKE` (set by the bake for
   both passes); the template (`template.wesl`) and docs state: "vertex motion must be
   skipped when `MGE_BAKE` is defined". The colour pass sets the def through the
   material key (`ShaderKey` in `shader_material.rs` → add a `bake: bool` bit that the
   bake toggles on the materials of the bake scene only – they are separate entities
   on `COLOR_LAYER`, so cloning the material handle for the bake scene is safe).
2. With the def set, colour and normal passes use the same positions; the normal pass
   stays as is.
3. If a shader ignores the def, the result is as today (documented limitation), and
   the check's `wind` case – whose shader honours the def – verifies the mechanism:
   silhouette coverage of colour vs normal atlas must match within 1 %.
4. At run time, the impostor card may apply a cheap whole-card sway if the source
   material declares wind (not planned; note only).

Alternative considered and rejected: running the custom vertex stage in the normal
pass (needs composing arbitrary user WESL into `impostor_normal.wesl`; fragile).

## Part 4 – Per-view LOD switching

Problem: one `LodLevel` per entity chosen from up to `MAX_EYES` cameras. When camera A
is near (wants the model) and camera B far (wants the impostor), the entity shows one
of them in both views; during the crossfade both are visible → overlap.

Target behaviour: each camera sees the level appropriate for *its* distance.

Approach (verify against how `lod.rs` hides/shows level entities before coding):

1. Read `crates/mge_runtime/src/lod.rs` fully. Determine the mechanism used to show a
   level: separate child entities per level toggled by `Visibility`, or mesh swapping,
   or `VisibilityRange`.
2. Bevy has per-view distance culling built in: `VisibilityRange { start_margin:
   Range<f32>, end_margin: Range<f32>, use_aabb }` (`bevy::camera::visibility`),
   evaluated per view on the GPU with dithered crossfade. If level entities are
   separate entities, giving each level a `VisibilityRange` from the LOD distances
   (scaled by `LodBias` and the settings' quality factor) yields exact per-view
   switching **and** removes the CPU-side level choice for cameras. Check limits:
   crossfade dithering needs the material's `VisibilityRange` support in custom
   materials (`MgeShaderExt`, impostor material) – Bevy's StandardMaterial supports it;
   an extended material inherits the visibility range dither in the prepass/main pass
   only if the shader calls the corresponding function. Test with the multi-camera
   scene.
3. If `VisibilityRange` cannot be used (e.g. the crossfade there conflicts with
   `LodCrossfade`, or impostor cards need view-dependent atlas cells anyway): fall back
   to **render-layer-free per-view visibility** by computing, per camera, the level and
   writing it into that camera's `VisibleEntities` in a system after visibility
   checking (`CheckVisibility`) – remove entities of the wrong level from each view's
   list. This is exact but touches Bevy internals; prefer 2.
4. `LodOverride` (editor preview, plan part 1) must keep working: with an override all
   views show the forced level (set ranges to 0..∞ for it and hide the others).
5. Scatter instances (`scatter_lod.rs` test, terrain scatter) use their own path;
   check whether the overlap exists there too and apply the same fix or note why not.

Acceptance scene (add to the check harness as case `two_cameras`, split-screen
rendering into one image with two viewports): camera A at 5 m, camera B at 200 m from
the same prefab; A's half must match `ref`, B's half must match `imp` (same metrics),
during a slow dolly through the switch distance no frame has both fully visible
(coverage never exceeds 1.3× the reference coverage).

## Steps

1. Read `impostor.rs`, `impostor_normal.wesl`, the runtime impostor material and
   `lod.rs` end to end; write a 20-line summary of the pipeline as a doc comment at the
   top of `impostor_check.rs`.
2. `compare` + unit tests. 3. Case generation (temp project, assets in code).
4. Harness: bake through `request`, capture ref/imp/diff/atlas images, report, exit
   code; `tools/check-impostors.sh`.
5. Run; fix colour defects; re-run. 6. Normals. 7. Flat card. 8. Alpha/bleed,
   warm-up. 9. Custom shader case.
10. Part 3: `MGE_BAKE` def, template + docs, `wind` case.
11. Part 4: investigation note (which mechanism, why), implementation, `two_cameras`
    case, multi-camera test in `crates/mge_runtime/tests/lod.rs` (CPU-checkable part:
    ranges assigned per level are contiguous and scale with bias).
12. Pure-function tests of part 2. 13. Remove the three lines from `TODO.md`, each
    in the commit that resolves it; anything left unresolved stays there with a more
    precise description.

## Tests

- `compare`: `identical_images_have_no_error`, `a_shifted_image_fails`,
  `coverage_counts_opaque_pixels`.
- impostor pure: listed in part 2.
- runtime: `levels_get_contiguous_ranges`, `bias_scales_the_ranges`,
  `an_override_shows_one_level_everywhere`.
- The harness itself is the GPU test; its thresholds are the acceptance criteria.

## Done when

- `tools/check-impostors.sh` exits 0 on the development machine and the images have
  been looked at: impostors are visually indistinguishable from the models at the
  switch distance in all cases.
- A swaying-foliage shader honouring `MGE_BAKE` bakes with matching colour and normal
  silhouettes.
- Two cameras at different distances each see the right level, without overlap.
- `TODO.md` no longer lists the three items.

## Pitfalls

- Do not "fix" numbers by loosening thresholds; a failing case is information.
- Screenshots depend on the GPU/driver: thresholds are tolerant (mean error 12), exact
  pixel equality is never asserted.
- The bake runs over many frames (`WARM_UP`, `PATIENCE`); the harness must wait for
  `Baked`, not a fixed time, and fail with the bake's own error text (`fail`).
- The hyprland tiling window manager may resize the window: the harness renders to
  off-screen images (render targets), never reads the window surface.
- Changing the atlas encoding (colour space, normal convention) invalidates impostors
  baked earlier in user projects: bump whatever version/hash the editor uses to decide
  "impostor out of date" (`stand_in`/`path_for` logic) so they are re-baked.
