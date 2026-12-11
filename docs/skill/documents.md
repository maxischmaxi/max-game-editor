# Documents

Everything a project has besides its assets is a document: world, map, prefab,
material, table, text, cue, effect, sheet, interface, animator, behavior, clip,
collider, lod and rig.

- `doc list --kind <kind>` names them, `doc get --kind <kind> --name <name>`
  shows one as json (`--pointer /path` shows a part).
- `doc schema --kind <kind>` is the json schema of a kind: field names, enums
  and what can be nested. For materials it also lists the nodes of a graph.
- `doc create --kind <kind> --name <name> [--value '{...}']` makes one,
  `doc update --kind <kind> --name <name> --patch '{...}'` changes it with a json
  merge patch, `doc rename` and `doc delete` do what they say.
- `doc open --kind <kind> --name <name>` shows a document in the editor window:
  maps and prefabs, animators, behaviors, clips (`--time 0.5`), effects,
  interfaces and sheets. A `view screenshot` afterwards shows it.
- Maps and prefabs are changed through their entities (`entity *`,
  `component *`, `prefab *`, `map set`), not through `doc update`.
- `doc create --kind prefab --name red_car --base car` makes a variant: it
  follows its base, what it changes itself stays when the base changes.
  Prefabs hold instances of other prefabs, an instance overrides entities at
  any depth and can leave entities out or add its own; a prefab never holds
  itself, not even through another.
- A material is one of `Standard`, `Custom` or `Graph`. A patch switches it by
  clearing the old variant: `{"Standard": null, "Graph": {...}}`. A graph
  without an output or with a loop is refused.
- Lists in a merge patch are replaced as a whole: read the document, change
  the list, write all of it back.
- Where a document links its parts by index or id, change it step by step
  instead: `table edit`, `ui edit`, `material graph`, `behavior edit`,
  `animator edit`, `effect edit` and `text edit` take `--steps '[{"do": ...}]'`.
  Steps name rows, nodes, states and keys by name, "$n" is what step n made.
  All steps are one step of undo and none stays when one fails;
  `--help` on each lists its steps.
- `doc create --kind effect --starter smoke` starts an effect from a starter
  (click_burst, coin_pop, smoke).
- Texts: `text edit` adds, translates and renames keys (`follow` points
  interfaces and tables at the new key) and adds languages, `texts check` finds
  missing and unused keys, `texts export-csv` and
  `texts import-csv` go through a spreadsheet.
- `project check` runs every check the editor has: missing files, material
  graphs, animators, behaviors, tables, interfaces, skies and texts.

## Assets

- `asset list` shows the files with their kind, `asset info --path <path>`
  details one; for a model the bones, morph targets and animations.
- `asset import --paths a.glb,textures/` brings files in like the import
  window (models become glTF, texture sets become materials); `--dry-run`
  says what would happen.
- `asset rename`, `asset duplicate` and `asset delete` keep the references of
  the documents right.
