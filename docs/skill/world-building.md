# Building a world

A project has one world file and maps in it, `doc list --kind map` names them.
`map create --name <name>` adds one, `doc open --kind map --name <name>` opens it
(in a window it shows), most commands work on the open map unless `--doc` names
another.

## Ground

- `terrain create` gives a map in 3d a flat terrain of four tiles around the
  origin (`--tile-size`, `--cells`).
- `terrain generate --landscape hills|mountains|island|flat --tiles 4,4` grows
  a whole landscape at once (`--seed`, `--height`, `--feature-size`,
  `--erosion`); it runs as a job, the reply says how to wait for it.
- `terrain sample --points '[[x,z],...]'` answers height, slope, holes and
  layer weights there; use it before placing by hand.
- `terrain edit` holds a brush on points like a stroke would:
  `--tool raise|lower|smooth|flatten|noise|erode|paint|erase|hole|fill|ramp`,
  `--points` as `[[x,z],...]` (a ramp takes two `[x,y,z]`), `--radius`,
  `--strength`, `--seconds`. Start broad: `noise` with a large `--scale` over a
  grid of points, then `erode` and `smooth`, then details.
- `terrain layer --action add --material <path>` adds a material layer,
  `terrain edit --tool paint --layer <index>` paints it.
- `terrain cover --action add --layer <index>` grows grass or stones on a
  painted layer (`--model` for objects instead of blades).
- `terrain scatter --action add --source <prefab or model>` makes a kind of tree or rock
  that is part of the ground, `terrain edit --tool scatter --kind <index>
  --density 4` paints it, `--tool unscatter` takes it away. Thousands are
  cheap this way.
- `terrain import` and `terrain export` read and write the heights as a
  picture.
- `tiles paint` paints the tiles of a map in 2d.

## Placing things

- `entity create --preset <entry>` takes an entry of the add menu: cube,
  sphere, point light, spot light, camera, empty and more; an unknown one is
  answered with the list. `--transform '{"translation":[x,y,z]}'`.
- `prefab place --prefab <name> --translation x,y,z` puts a prefab into the map,
  `prefab make --id <id>` turns an entity into one.
- `asset place --path <asset> --at x,z` puts any asset into the map like a
  drop from the assets panel: a prefab, a model, a sound, an effect, a texture
  as a decal. With two numbers it stands on the ground.
- `entity scatter` places many at once, one step of undo: `--prefab <name>` or
  `--copy <id>`, then `--area min_x,min_z,max_x,max_z --count 40 --spacing 3`,
  or `--path <id> --spacing 4 --offset 2` along a path entity, or `--points`.
  `--yaw`, `--scale`, `--max-slope`, `--align` and `--seed` vary them.
- `entity path --id <id>` lists points along a path entity, for what follows
  a road or a river.
- `entity copy --ids <id> --from map:<a> --to map:<b>` copies entities with
  what is below them into another map or prefab.
- `entity group` puts entities under a new parent, `entity move` changes the
  parent, `entity duplicate` copies.
- Give groups telling names, keep parts that belong together under one parent,
  and make each part one `history batch`.

## Light, sky, sea and navigation

- `map set --sky-preset golden_hour` (or `clear_day`, `overcast`, `starry_night`, `aurora`, …)
  sets a whole sky, `--clouds-preset` the clouds.
- `map set --settings '{...}'` changes clear color, ambient light, gravity,
  streaming and the look (exposure, grading, fog); `--sky '{...}'` and
  `--sea '{...}'` patch the sky and the sea, `null` removes them. `doc get` on
  the map shows what is there.
- Lights are entities: `entity create --preset "point light"`.
- `map bake-nav` bakes the navigation mesh from the world as it is,
  `map nav-path --from x,y,z --to x,y,z` checks that a way leads through.

## Checking

- `entity tree` and `entity find --component Light` read the scene;
  `entity find --near x,y,z --radius 10` or `--box` finds by place,
  `entity bounds --ids <id>` answers how large something is.
- `project check` lists missing files and broken documents.
- With an editor window: `view screenshot --out shot.png` takes a picture of
  the viewport; `--view top|front|side|iso` and `--ids <id>,…` frame it
  without moving the camera for good. `view focus --ids <id>` and
  `view set-camera` move the camera itself. Look at the picture and fix what
  is off.
- `view overlay` shows colliders, detail levels, stream cells and more,
  `--hide`/`--lock` keep entities out of the way, `--hour 18.5` sets the time
  the sky shows. None of it is saved.
- `view raycast --from x,y,z` (straight down) or `--pixel x,y` answers what is
  hit there: point, normal and entity, models included.
- `entity drop --ids <id>,…` sets entities down on what is below them, on
  models with a window and on the terrain without; `--align` tilts them.
