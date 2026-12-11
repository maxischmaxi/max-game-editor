# Roadmap

The engine is close to complete for an incremental game: interface documents
with data binding, big numbers, saves with offline progress, localization,
audio, Steam, builds for Linux, Windows, macOS and the web. The blocks a
shooter and an open world need are there too: play in editor, hot patching,
networking, world streaming, shooter physics, AI, light volumes. What is left
is in the table below.

Decisions:

- Every milestone has a game track (max-incremental) and an engine track.
- Rust stays the only gameplay language, with hot patching and play in editor.
  No scripting language, no visual scripting.
- max-incremental stays a 3d hybrid: a world to walk in plus a hud.
- Every engine block is accepted by a real project: max-incremental first, from
  m4 on also a small shooter testbed in this repository.

The order pulls forward what shapes the architecture (workflow, network,
streaming) and leaves plain breadth for later.

## Open points

As of 2026-12-10. The table of m0 listed whole blocks (no play in editor, no
network, no streaming, no gi, ...); those are done, see the milestones. What is
left, by how much a shooter or an open world misses it:

| #   | area       | gap                                                                                                                         | where     |
| --- | ---------- | --------------------------------------------------------------------------------------------------------------------------- | --------- |
| 1   | rendering  | realtime gi beyond light volumes: bevy_solari tried and put off (no lamps, noisy without dlss, see m5); live volumes follow what moves a second or so later | m5 |
| 2   | network    | no transport for the web (WebTransport decided, not before the web is wanted)                                               | m2        |
| 3   | 2d         | 2d physics is thin: bodies and colliders only, no casts, joints or character controller in 2d                              | m7        |
| 4   | animation  | retargeting between two different skeletons untried                                                                         | agents    |
| 5   | platforms  | Linux, Windows, macOS and the web; no mobile, no consoles                                                                   | m7        |
| 6   | game       | max-incremental: workers that walk, its own Steam app and builds (the game is paused)                                      | m2, m3    |
| 7   | acceptance | tried only through scripts and tests, never by hand at a window: the shooter testbed with keys and mouse, box select drag, key bindings, a click on a beside map | m2–m4 |
| 8   | performance| the first frame of a window (~70 ms) and a few 20–25 ms frames while a map spawns; wind not measured with the bench suite   | m3, m5    |

## Milestones

### m0 — foundation (done)

- [x] bench baseline in `tools/bench-baseline.jsonl`, `tools/bench-report.py <folder> --baseline` compares against it
- [x] ci: clippy, build, `cargo test --workspace`
- [x] `README.md` and this roadmap

### m1 — workflow: from the editor into the running game

Engine:

- [x] game config in the project folder (`crates/mge_editor/src/game_config.rs`), the config of the machine only overrides it
- [x] templates optionally create a game crate (`crates/mge_editor/src/templates.rs`); a new template "incremental"
- [x] play in editor as a child process: play and stop in the toolbar, the game starts with `MGE_PROJECT`, `MGE_WORLD` and `MGE_MAP`, its output lands in the output window, live save reloads the data
- [x] hot patching (subsecond): new game crates have a `hotpatch` feature, with "Hot patching" in the game settings the play button runs `dx serve --hot-patch --features hotpatch` and a changed system is in the running game after a few seconds; needs `cargo install dioxus-cli@0.7.10`, the version Bevy 0.20 patches with
- [x] schema refresh after every build, a warning in the inspector for field types it cannot show

Game:

- [x] repository cleaned up and committed
- [x] project data: `generators` table, languages en and de, cues `music` and `purchase`, effects `click_burst` and `coin_pop`

Accepted when the game starts from the play button with a filled generator
list and buying, prestige and offline progress work.

Play in editor ran on a machine with a working graphics driver (2026-12-10,
RTX 5070, Vulkan) with `examples/shooter_testbed`: `game build`, `game run`
(the same request as the play button) started the game on the open map, a
saved change was reloaded in the running game, `game stop` ended it. The
incremental game itself was not played that way.

### m2 — game content and network foundation

Game (paused 2026-12-09: the editor comes first, `max-incremental` stays as it is):

- [x] upgrades as a table of modifiers, autobuyers that also buy while the player is away, stars as a second prestige layer, a building per generator on a marker of the map that grows with the number owned
- [x] new widgets in the hud: tabs for the pages, a text field for the save as text; export, prestige and ascension were played by a script in a window, typing into the field and the import were not
- [x] autobuyers spend a tenth of what comes in, no longer a tenth of the money every frame: a pile saved up stays the player's (`max-incremental` `Budget`, `a_pile_saved_up_is_left_to_the_player`)
- [ ] open: the map has no workers that walk

Engine:

- [x] new crate `mge_net`: server authoritative, replication of components by the stable entity ids, over plain `renet`; lightyear and bevy_replicon were looked at and left, the map entities exist on both sides already
- [x] entities inside a prefab placed in a map have an id on the wire: the id of the instance and the one inside the prefab, mixed the same on both sides (`ids::nested`, top bit set so it never meets an id of the editor). Found with it: a value that waited for its entity could come after a newer one and put it back, now it is dropped (`what_a_placed_prefab_spawned_moves_on_the_clients`)
- [x] a join no longer carries what the map gives anyway: the server notes the values a placed entity had when it got its `NetId`, a client that joins is sent only those that changed since, the rest comes from its own copy of the map (`Sent::joining`)
- [ ] open: no transport for a page. Decided: WebTransport (QUIC, datagrams without head-of-line blocking, unreliable datagrams like the UDP of the native game), no WebSocket. Not before the web is wanted
- [x] headless dedicated server as a build target: the game itself with `--server`, the multiplayer template shows it
- [x] editor: box select, hide and lock in the hierarchy; both live in the session and not in the map
- [ ] open: dragging the rectangle was not tried by hand

Accepted when two clients and a server show the same map and moving entities.

### m3 — first release and world streaming

Game:

- [x] ready for 0.1: achievements for everything the game has, both languages complete (`texts check` is clean), the app id of Steam comes from `MAX_STEAM_APP_ID` when the game is built
- [ ] open: the game has no app of its own on Steam yet, the builds for the web and Steam were not made, the achievements have to be entered on the Steamworks site

Engine:

- [x] terrain streaming: a terrain with a load distance keeps only the tiles near its stream anchors or cameras; `open_l` holds about 550 MB less and its worst frame while loading went from about 200 ms to about 80 ms
- [x] a map with a load distance tells `MapGrounded` once the terrain tiles around its anchors or cameras stand and their colliders were asked for, `MapReady` still comes when its entities are there; any other map tells it right after (`the_map_has_ground_once_the_tiles_around_the_anchor_stand`)
- [x] the first second of a streaming terrain, measured with tracy on `open_l`: the textures of the layers are copied a few milliseconds a frame (`GATHER_BUDGET_MS`), the narrowing of 16 bit ones went to the thread, the finished tiles are taken six a frame (`TILES_PER_FRAME`). Worst frame of the load 95.6 to 61.2 ms with tracy, 7 to 5 frames over 16.7 ms; without tracy 51 to 55 ms, 4 to 5 slow frames
- [x] the uploads of the load, measured with tracy on `open_l`: textures of materials reach the gpu only once their mip chain is built, not a second time with it (`mipmaps::BEFORE_CHAIN`); textures inside models stay only on the gpu (`DepLoader::load_model`), the render world no longer clones 192 MB of them in one frame; at most 64 MB of uploads a frame (`UPLOAD_BYTES_PER_FRAME`); mesh buffers start at 32 MB and double (`MESH_SLAB_BYTES`); the threads that build tile meshes get the tiles without their scatter, the scatter of all tiles is placed on the threads. Worst frame of the load without tracy 51–55 to 39–47 ms, `sync_terrain` 12–17 to 1–6 ms
- [ ] open: the frame the window comes up (surfaces and shaders, ~70 ms, once per start) and a few frames of 20–25 ms with mesh placement, colliders and the bounds of new entities
- [x] entity cells: the scenery of a map with streaming settings is partitioned into squares that spawn and despawn by distance with a margin; colliders come and go with their entities and with the terrain tiles
- [x] decided, measured: the nav mesh of a map stays one asset. A made-up mesh of 150 000 polygons over 1.5 km (the largest bake allowed is 1.6 km at the default cells), 11 MB of text, is read in 169 ms on a thread of the asset server and made searchable in 10 ms in one frame, it stays a few MB in memory. Cutting it into pieces would cost more seams than it saves
- [x] origin shifting: a map with an origin distance moves the whole scene back by a multiple of 64 when its stream anchor or camera is farther out; physics, nav meshes and agents, follow cameras and particles move along, `WorldOrigin` tells where the scene is and `OriginShifted` when it moved
- [x] terrain layers and waves no longer jump at a shift: a terrain material gets for every layer where in its pattern the origin lies (worked out in f64, `TerrainParams::shifted`), the water gets the origin itself; both follow `WorldOrigin` (`a_layer_looks_the_same_after_the_scene_moved`, 1e6 m out). The shaders compiled in a window on `open_s`
- [x] decided: a game with `mge_net` does not shift. Server and clients would each move on their own and every place on the wire would be wrong for the others; `NetPlugin` puts in `OriginHeld`, which keeps the origin where it is (`a_held_origin_stays_on_a_map_with_a_distance`). A game that keeps places of its own watches `OriginShifted` or keeps them with `WorldOrigin::to_world`, as documented there
- [x] a shift in a window: the bench flies 1200 m over `open_s` with an origin distance of 300 m, the scene moved back by 320 m and forth again, no error, the worst frame 9.4 ms (the camera of the bench now flies in the world, not in the scene). Whether a layer jumps was not compared picture by picture
- [x] editor: other maps of the project are shown beside the open one (Map > Show Beside), the stream cells of the open map and its distances are drawn around the focus of the view (View > Show Stream Cells), both also as the operation `overlay_set`; seen in a window
- [x] a click on a map beside opens it with what was clicked selected, the map that was open is shown beside from then on (`Editor::open_beside`, `BesideMap` on its root)
- [x] a map beside shows its terrain as it is in the editor: tiles changed since the save come from its field instead of the files, again whenever more of them changed
- [ ] open: the click on a map beside and its unsaved terrain were not tried in a window

Accepted when the stress map `open_l` is flown through without a loading hitch
above 16.7 ms and with constant memory.

### m4 — shooter basics and network prediction

- [x] physics queries (raycast, shapecast, overlap) as an engine layer over avian: `Casts`, `CastFilter` and `Hit` in `mge_runtime::cast`
- [x] hitboxes per bone, hitscan and ballistics, damage events: `Health`, `Damage`, `Weapon`, `Projectile` and `HitZones` in `mge_runtime::combat`, tested without a window
- [x] a game may have a component called `Health`, `Weapon` or like another: the engine keeps its short names, the component of the game is known in the editor and the files by its whole path (`my_game::Health`), whatever order the plugins come in
- [x] first person and shoulder camera, weapon and inventory building blocks: `FollowMode::FirstPerson` and `Shoulder`, `Inventory`, `Loadout` and reloading from a reserve in `mge_runtime::combat`, tested without a window
- [x] `mge_net`: client prediction and reconciliation on `MoveIntent`, interpolation, lag compensation for hits: `NetCharacter` on a character of the server, `replicate_smooth`, `NetClient::simulate_ping`, `Prediction` counts the corrections; needs the feature `avian3d`, tested with two apps at 100 and 200 ms without a window
- [x] players bump into each other where the one who walks saw the others: the client steps among them as it shows them, the server among them as they were at the view of that client (`Past`), both push the capsules apart the same way (`mge_net::apart`, `CharacterSim::shove`). Two bots at 100 and 200 ms walked into each other down to 0.98 m (the capsules are 1.0 m across) and nobody was put right; the test `players_bump_into_each_other_without_being_put_right` had 8 corrections before
- [x] moving platforms over the network: the server says which floor of the network a player stands on and where on it (`CharacterSync::ground`, `Footing`), the client steps on the floor where it shows it and is carried as that one moves. A player who rides, turns with and walks on a platform at 150 ms was put right once (0.035 m) where it was 36 times before (`a_platform_carries_who_stands_on_it_without_corrections`). A kinematic body on a path is now moved by velocities, before it carried nobody
- [x] the magazine over the network: the server says how many shots are left in the weapon in the hand and how long it still reloads (`CharacterSync::rounds`), a client that counted otherwise takes that, less the shots the server has not seen yet; `Prediction::rounds` counts it. Tested with shots the server took away while the client went on shooting
- [x] a correction is no jump: the own character is shown between its last two steps and off by what the correction moved it, which melts away in about 0.1 s; further than 2 m, a respawn, it is shown at once (`a_small_correction_is_worked_off_over_a_few_frames`: 0.6 m in one frame before, under 0.2 m a frame now)
- [x] projectiles hit where the shooter saw: one takes the `Rewind` of its shooter along, which fades over half a second of flight (`REWIND_FADES`), a slow one hits the targets where they are then; tested with 400 m/s shots at a runner seen 200 ms late, they all missed before
- [x] decided: a floor that moves is known on both sides only with a `NetId`, everything a map places has one, a game spawns it with `NetSpawn`; a floor without one is predicted as the physics of the client has it (documented on `CharacterSync::ground`)
- [x] `examples/shooter_testbed`: a crate and an editor project in this repository: `cargo run -p shooter_testbed` hosts, `-- --connect` joins, `-- --server` serves; with `--bot --no-window --ping 100 --seconds 20` it plays and measures by itself. A server and two such clients at 100 and at 200 ms: nobody was put right but for the respawns and nobody was shown further in a frame than it can run
- [ ] open: nobody played the testbed at a window with the keys and the mouse yet; (done: a character with a larger `push_force` walks on and the others are pushed out of it in their own steps, `a_stronger_player_pushes_another_one_away`)
- [x] editor: prefab apply and revert, configurable key bindings: Apply to Prefab and Revert on an instance, the keys of 19 commands under Settings > Keys, kept in `settings.ron` where they differ from the start
- [x] editor: Open on a text file (shaders, ron, tables) goes to the text editor of Settings > Asset Browser > Text editor, else `$VISUAL`, else `$EDITOR`; one that lives in a terminal (vim, nvim, nano, helix, ...) is started in `$TERMINAL` or the first terminal found. Before, vim got no terminal and quit at once
- [x] the fixed keys of the editor are commands too: flying the camera (held, by the letter printed on the key, learned from what the keys print), the playhead of a clip (frame, key, start, end) and removing a point of a path; 32 commands under Settings > Keys. Escape stays fixed, it ends what is going on everywhere, shift stays the fast flight
- [ ] open: nobody set a key at the window of the settings yet, the page is only tested through its parts

Accepted when two or more players walk and shoot in the testbed at 100 ms of
simulated ping without visible rubberbanding.

### m5 — rendering

- [x] the look of a map: auto exposure, color grading and fog the sun shines through, set per map (`MapSettings.look`), put on the cameras by `LookSettings`, each with a switch in the graphics settings
  - auto exposure needs hdr and is off on the web and the low preset, the fog is too
  - bevy 0.20 sorts directional lights so that one without shadows keeps the others out of the fog; `scatter_past_plain_lights` in `look.rs` works around it and can go once bevy sorts them the other way
  - the fog of the map can thin out going up (`VolumetricFogDef.falloff` above `floor`): a height profile as density texture, shifted with the camera
  - boxes of fog of their own (`FogVolume`, `fog.rs`): size, color, density, falloff going up and a soft edge, made as a small density texture; they bring the fog to the cameras even when the map has none; in the editor with icon, gizmo and inspector, the example `fog` shows both
  - the fog shader of bevy is replaced (`volumetric_fog.wesl`): the light reaching a point is dimmed by the fog between the point and the light, not by that of the whole box, and the ambient light of the fog follows its density; without it a box of fog made the sky behind it dark and showed its edges
- [x] the light of the sky from all around: its colors are blurred into two small cubes on the cpu (`sky/light.rs`, `SkyLight`) and light the cameras in place of the flat ambient light, as bright as that was; a switch per sky (`lighting.sky_light`), per camera (`SkyCamera.light`) and in the graphics settings
  - clouds grey and dim it and the stars brighten the night; the bodies are not in it, and nothing of the map is: a room is lit by the sky as the open is unless a light volume fills it
- [x] clouds as weather (`sky/clouds.rs`): presets (`CloudPreset`: fair, scattered, broken, overcast, storm, cirrus) to start from and darkness, detail, stretch, shadows, shadow size and sun dimming to tune, in the sky panel of the editor
  - `CloudWeather` blends to other clouds or a preset over seconds and back to those of the map; `SkyClouds` holds the clouds as they are now, drift and morph included, for everything else to follow
  - the clouds throw shadows that drift over the ground: a tiling texture on the sun (`DirectionalLightTexture`, bevy feature `pbr_light_textures`); on the web, macOS and iOS they dim the sun as it passes behind them instead
  - a game can draw clouds of its own, real volumes say: `SkyClouds::draw_in_sky` off, then `cover_at`, `drift` and `current` say where the sky would have drawn them, and the sun cover and the shadow image can be set by the game; the example `clouds` shows it with simple puffs
  - the shadow tile ignores the stretch and the wind direction of the clouds
  - it costs a quarter of a millisecond a frame in 4k (the test map 3.24 ms with it, 2.98 without, which is what it took before m5) and is off on the low preset; the bench has `no_sky_light`, `no_auto_exposure` and `no_volumetric_fog` to measure the parts
- [x] reflection probes: the component `ReflectionProbe` (size, falloff, intensity, resolution) is a box in which surfaces mirror and are lit by what is seen from its middle, for rooms and for what mirrors
  - the runtime takes the picture itself with six cameras once the map is loaded, and anew when the probe, the time of day or a model near it changes (`probe.rs`); it is blurred on the cpu (`cubemap.rs`), so nothing is baked into files and a picture always fits its map
  - the cameras draw directly: culled on the gpu the tiles of a terrain went missing from the pictures
  - a switch in the graphics settings (`effects.reflection_probes`), off on the low preset and on webgl2
  - the gizmos and the grid of the editor draw on a layer of their own (`EDITOR_LAYER` in `camera.rs`) and stay out of the pictures
  - a view is lit by at most 8 probes (bevy); nothing takes a picture anew when another entity is edited, `ReflectionProbe::rebake`, Retake Light in the tools menu and the op `light_rebake` do; what moves is in the picture where it stood
- [x] light volumes, a first step of global illumination: the component `LightVolume` (size, spacing, falloff, intensity, bounces) is a box filled with a grid of points that each take in the light from all around them; matte surfaces in it are lit by the points near them instead of by the sky, so a room is darker than the open and takes the color of what the sun shines on (`volume.rs`, bevy's `IrradianceVolume`)
  - the runtime takes the light in itself, a few points a frame with six small cameras each, like the probes (the cameras and the order between probes and volumes are shared, `capture.rs`); the first pass sees lamps and the sun only, each further one also the volume, a bounce more each
  - kept in a file next to the map (`maps/<map>_<id>.light`, `LightBakeDef`, written by the editor whenever a volume took its light in, the field `baked` of the volume points at it); the game and the next opening of the map light with it at once and take it in only when the volume, its place or the time of day no longer fit what was kept (in the example 61 frames instead of 962, `--keep`/`--stored`)
  - Fit to Room on the volume in the inspector and the op `light_volume_fit` cast rays from its middle along its axes, five a side, the middle one of the hits is the wall (a post in front of it is outvoted); the box fills the room between the walls, a side without a wall within 100 m is left open 4 m
  - taken in anew when the volume, the time of day or a model near it changes, `LightVolume::rebake`, Retake Light in the tools menu or the op `light_rebake` ask for it, the status bar shows while it runs; the old light stays until the new is done
  - points inside static colliders or under the terrain take the light of their neighbours, so walls do not darken what is near them; the editor shows them red among the points of the selected volume
  - the box that lights reaches a quarter metre past the box of the volume: bevy weighs a volume 0 on its edge, walls lying on it flickered between lit and unlit
  - a switch in the graphics settings (`effects.light_volumes`), off on the low and web presets and on webgl2; `no_volumes` in the bench, `examples/light_volume.rs` shows a room with a window (`--off` to compare)
  - the room of the example, 8 by 4 by 8 metres with a point every metre, takes 8 s for two passes, 4 points a batch read after one frame (measured without vsync: 2 points 9.4 s at 4.4 ms a frame, 4 points 6.8 ms, 8 points 14 s at more than 20 ms; three frames before reading took 11 s for the same picture); once taken in a frame costs as much as without the volume (1.1–1.4 ms against 1.2 ms)
  - lamps bounce as the sun does (`--lamp` in the example); what moves is lit by it and is in it only when the volume is live
  - no light through thin walls: each point knows how far it sees along the six axes of the volume (the middle of five rays a side against static colliders and the terrain, `LightBakeDef.reach`, in the alpha of the texture); the shader of this crate (`irradiance_volume.wesl`, put in place of bevy's once that is loaded) leaves out the points a surface lies behind, and the cameras of a point right at a wall stand 15 cm off it; light kept before has no reach and is taken in anew; `--wall` in the example parts the room by a wall of 10 cm, the dark half stays dark
  - live volumes (`LightVolumeDef.live`): once taken in they keep taking it in, `effects.live_light` points a frame (1, 2 on ultra, off on low and web), those near a lamp or a model that moved first, the others in turn; the new light is blended over the old, so a lamp that moves lights the room a moment later and the time of day no longer takes it all in anew; in the example (`--move`, a lamp circling the room, `--live n`) the room is taken in anew about every second at one point a frame, `no_live_volumes` in the bench; measured with `--measure` (frames timed without the window held back and the render schedule timed, rtx 5070, a window of about 1900 by 2150, the lamp circling): 1.46 ms a frame with it off, 2.01 at one point a frame, 2.58 at two, 3.74 at four; the render world is what grows, by about 0.19 ms a view a frame drawn, six views a point, the gpu passes and the clusters of lights do not count
  - where nothing changed a live volume takes a point in only every half second (`CALM`), what was not seen to change is still caught: with the lamp still it costs nothing measurable
  - the cameras of live volumes are kept between pictures (`capture::Rig`) and moved there with their global transform, as pictures are taken after transforms are passed on; they draw once and are read back in that frame (`Shot::at_once`) instead of drawing two frames: a fifth less a point (2.14 → 2.01 ms at one, 4.31 → 3.74 at four), and the light is nearer to a bake, the first of the two frames had drawn from the last place
  - what is left is the cost bevy has for each view; fewer views a point would need another way to take the light in than six cameras
  - the cameras of a picture stop drawing once it is drawn, the read-back takes frames more without them
  - the first picture of each pass waits as the very first does: lit by the volume the cameras need pipelines of their own and the volume just shown is not on the gpu yet; before, with fast frames the first points of the second pass saw the room without bounce and a wall of the example stayed grey
  - bevy_solari (bevy 0.20) tried as raytraced gi for ultra, put off: the feature `solari` and `--solari` in the example light the room by rays (`--restir` for restir, `--measure` for the cost). On the rtx 5070 at about 1900 by 2150 the rays cost 1.7–1.8 ms of gpu a frame, 4.4–4.6 with restir, the frame 2.8 ms against 1.1 with the volume. Against it: it knows only the sun and glowing meshes, no point or spot lamps; without dlss ray reconstruction (the feature `dlss` and nvidia's sdk, not tried) the picture is grainy even with restir; it lights only `StandardMaterial`, so terrain, the material graph, ground cover and decals would need stand-ins; meshes need tangents and 32 bit indices; it turns the whole app to deferred and multisampling off; the pipelines of restir take more than ten seconds to build, one run ended in a double free. To try again when lamps and a denoiser of its own come
- [x] reflections on screen: the switch `effects.screen_reflections` draws the scene deferred and mirrors what is on screen in smooth surfaces (`ScreenSpaceReflections`, down to roughness 0)
  - the materials of the engine have a deferred path: terrain, surface shader, custom shaders and node graphs fill the gbuffer with the same shader (`@if(PREPASS_PIPELINE)` → `deferred_output`), wind sways in it too
  - for the whole app, a material is prepared for one way of drawing; switching prepares all of them anew, cameras outside the options get the deferred pass so they still draw
  - not with msaa and not on webgl2, off by default; `examples/reflections.rs` shows it, `ssr` in the bench
  - water is blended and stays forward: it goes into bevy's transmissive pass (a tiny `specular_transmission`, its blur stripped from the pipeline), takes the copy of the lit scene there and marches its own reflection ray through the depth; fresnel, calm water mirrors, rough scatters
  - glass: while the reflections are on, every blended, lit, smooth `StandardMaterial` without a transmission of its own is swapped for a `GlassMaterial` (`glass.rs`) that looks the same and runs the shared march of `screen_reflection.wesl`; the entity keeps its material in `Glassed`, lod and highlight read it from there, it comes back when the reflections go off
  - decals and particles do not mirror, it would hardly show
- [x] occlusion culling: a third way to draw (`DrawCalls::Culled`, "Draw calls" in the graphics settings), meshes behind others are left out on the gpu; it brings indirect drawing and a depth prepass
  - not the default, measured it is slower where little hides little: the test map 290 fps direct, 251 indirect, 177 culled; the open stress world 129, 123, 86. A map of rooms or streets is where it can pay
  - not on the web
- [x] gpu texture compression in builds: an export packs the textures of materials into bc7 and bc5 blocks, and now those inside models (`.glb`) too, which are written as `.mgetex` files beside the model (`glb_textures.rs`); a gpu without blocks unpacks them at load
  - the test map: 1673 mb of graphics memory before, 1353 mb after, loaded in 304 ms instead of 451
  - left as they are: pictures whose edges are no multiple of four, those with 16 bits, those a model uses as color and as data at once, and models of text (`.gltf`)
  - the terrain mixes the textures of its layers itself at load, those stay rgba; no ktx2, the own format carries its levels and falls back
- [x] wind for scatter: a map has a wind (heading, strength, gusts, under "Wind" in its settings), a kind of scatter a `sway`; what has one bends from its foot to its top in the vertex shader (`wind.rs`, `wind.wesl`), its shadow with it. Grass is a kind with a high sway
  - only up to 90 m from the camera, fading out from 54 m; nearer than that what sways is not merged into one mesh, so a windy kind costs its draw calls there
  - a kind that is spawned as a whole scene (animated, with lights) stays stiff, so do merged and impostor levels
  - seen in a window of the bench on the stress world: the trees move between two pictures, boulders and ground do not. The editor shows it only while something moves, its clock rests otherwise
  - not measured with the bench suite yet
- [x] ground cover: grass, flowers or stones grow by themselves where a terrain layer is painted (`GroundCoverDef` in the terrain, `terrain/cover.rs`). Nothing is stored: chunks of 16 m grow on other threads near the camera and go again behind it, far ones thinner with wider blades, and fade out at their distance
  - a blade is five vertices in one mesh per chunk, coloured from foot to tip and swaying with the wind of the map; a cover with a model merges that model instead (stones, flowers)
  - follows the paint: density by the weight of the layer, nothing in holes or on slopes steeper than `max_slope`; painting grows it anew once the brush lets go
  - editor: "Ground Cover" under the layers of the terraform panel, op `terrain_cover`; clicks, decals, paths and "Fit to Room" go through it to the ground
  - graphics setting `effects.ground_cover` (1.0, medium and web 0.7, low 0.4) thins it and shortens its reach; `no_cover` in the bench
  - the demo island grows grass and flowers (`examples/terrain.rs`, `--low` looks over it, `--bare` without, `--free` measures): about 0.25 ms a frame on an RTX 5070 looking over it, nothing measurable from above
  - open: grass does not bend away from the player, casts no shadow, no impostors for far meadows

Accepted when the bench suite shows no regression against the baseline and
graphics memory drops through compression.

### m6 — ai, audio, physics gameplay

- [x] behavior trees with a blackboard (`crates/mge_runtime/src/behavior.rs`): a `behavior` component points at a `.behavior.ron` file and can start with its own values; rows, parallels, repeat, cooldown, time limit, checks on keys, wait, move to, pick a place, face, set, shoot, and actions the game answers (`BehaviorAction`, `finish`); the workspace "AI" draws the tree, `doc create|update|open --kind behavior` writes one from outside
- [x] perception (`crates/mge_runtime/src/perception.rs`): a `perception` component sees entities with its tags inside a cone and with nothing in between, hears a `Noise` (shots make one), remembers for a while, and writes who and where into keys of the behavior tree; `Spotted`, `Lost`, `Heard`
- [x] avoidance and a navmesh that changes (`crates/mge_runtime/src/nav.rs`): agents look `avoidance` seconds ahead and step aside of whom they would run into; a `nav obstacle` is a box that is cut out of the mesh while the game runs, it may move, appear and go, and agents find a new way
- [x] audio buses, reverb zones, occlusion (`crates/mge_runtime/src/audio/`): a world names buses of its own that play into each other, each with a volume and a slider in the settings of the player; inside a `reverb zone` what has a place echoes; what stands between a placed sound and who listens muffles it (needs the physics)
- [x] joints, ragdolls, vehicles: a `joint` joins two bodies or a body to the world (fixed, hinge, ball, slider, distance; limits, motor, breaking); a `ragdoll` lets the bones of a human model fall and get up again; a `vehicle` drives on wheels that are rays
- [x] profiler view in the editor: View › Profiler shows the frames of the editor or of the game it started (`MGE_PROFILE`), the time of each section of the runtime and the passes of the renderer

### m7 — breadth

- [x] gpu particles, trails, sub emitters
- [x] material node graph: a material of the kind `graph` is made of nodes (inputs of the mesh, values, parameters, textures, math, fresnel, noise) linked in the panel `Material graph`; the graph becomes the fragment shader of the material when it loads
- [x] the inspector of engine components driven by reflection: the fields of reflection probes, perception, depth of field, navigation agents and obstacles and reverb zones are shown from their types, the doc comment is the hint and attributes (`mge_format::inspect`) pick the widget; components with variants or pictures in the viewport keep their own panels
- [x] 2d: follow and pixel perfect camera (`Follow2d`: dead zone, smoothing, bounds, whole screen pixels for every pixel of the pictures), tilemap rectangle, fill and autotiling (tools pen, rectangle and fill in the tile palette, autotile sets of 16 tiles per layer, also through `tiles paint`)
- [x] reimport and import settings per asset (the file an asset came from is kept in the world, `Reimport` reads it again; pictures can be read with the nearest pixel for pixel art), undo panel (`Undo History`, every step of the document and the project, a click goes back or forward to it), project switch without a gap (the next project loads in the background behind a progress overlay and takes over the window once it is drawn)
- [x] macOS packaging, a documentation site, an interface for mods and plugins: a build target "macOS app" makes a signed application bundle (`cargo zigbuild` off a Mac), `mge_editor docs-site <folder>` writes the site from `docs/` and a reference of every operation, data mods lie over the data of a build (`LaunchPlugin { mods: true }`, a `mods` folder or `MGE_MODS`, `project export-mod` keeps only what differs from the game), code comes in as Bevy plugins with game components

### m8 — an editor that never loses work

- [x] no lost work: every file of the editor is written beside itself, synced and moved over the old one (`project::write_file`, leftovers are cleared when a project opens); a copy of the unsaved documents goes into the config folder 2 s after the last edit, at least every 10 s (`crates/mge_editor/src/recovery.rs`), and is offered back after a crash or a kill (dialog "Recover Unsaved Work", operation `project recover`); panics go into `crash.log` in the config folder, failed commands and systems only log in release builds; materials that wait to be written count as unsaved
- [x] changes from outside (git, agents, a second editor) are found for every document every 2 s and when the window gets the focus: one without unsaved changes is read again, one with them is left out of saves until "Take File" or "Keep Mine" is chosen (dialog "Changed Outside the Editor", operation `project outside`); what the editor wrote itself is told apart by the stamps of its own writes
- [x] the inspector and the gizmo edit every selected entity, mixed values are marked: the inspector shows the components all of them have and names the fields that differ, a change goes into each entity field by field as one step of undo (`crates/mge_editor/src/multi.rs`), the gizmo carries the other picked entities along, `entity update` takes `ids`
- [x] undo for deletes and world settings: deleted maps, documents, materials, prefabs and files go into `.mge/trash` of the project and undo brings them back with their unsaved changes and the references they lost (`crates/mge_editor/src/project/trash.rs`), settings of the world (languages, fonts, buses, texture compression, `doc_update world`) are steps of the project, `history undo/redo/list` take `table:`, `interface:`, `cue:`, `effect:`, `sheet:` and `text:`, a map keeps at most 2000 steps
- [x] undo over the rest: renames and imports are steps of the project (undo of an import puts its files into the trash), the steps of tables, interfaces, cues, effects, sheets and texts stand in the one timeline of the undo panel (`Snapshots` in `crates/mge_editor/src/history.rs`), a failed batch also takes back what it did in those, a renamed or removed bus takes the cues it moved along
- [x] nested prefabs with overrides on every level (`PrefabOverride::path` names the instances on the way), entities added and removed in an instance (`OverridePatch::Added`, `Removed`), prefab variants (`PrefabDef::base`, `Make Variant` in the assets, `doc create --base`): the editor holds a variant whole and writes what it changes against its base, variants follow changes of their base, prefabs that would hold themselves are refused

## Beside the milestones: commands and agents

- [x] every action of the editor as a named operation (`crates/mge_editor/src/ops`), 116 of them
- [x] `mge_editor <group> <command>` runs one on a project without a window
- [x] `mge_editor mcp` serves them as tools of the model context protocol, with resources and prompts
- [x] `mcp --tools core` lists only some of the tools, `ops_list`, `ops_describe` and `ops_call` reach the others; `doc_schema` shows how a kind of document is built, `project_check` gathers every warning of the project
- [x] a skill `mge-editor` made from the operations, and `mge_editor agents` / Settings › Agents that find the coding agents (every setup of Claude Code too) and put the skill and the server into them
- [x] an open editor takes commands and agents in when Settings > Agents allows it
- [x] the tools that need a window were run in one: screenshot, camera, selection, gizmo, panels, sound, colliders, detail levels, impostors
- [x] retargeting made a clip for a second model in a window; both had the same skeleton, two different ones are still untried

## Order

m0 and m1 come before everything else. From m2 on the game track and the
engine track of a milestone run side by side. Inside the engine track the order
network foundation, streaming, prediction is fixed, because stable ids, cells
and `MoveIntent` build on each other. m5 to m7 can be swapped.

## Verification

- every milestone: `cargo test --workspace` plus its acceptance above
- performance: `tools/bench.sh` and `tools/bench-report.py <folder> --baseline` after every engine block
- network and streaming: integration tests with a headless server and two clients, cells loading and unloading
