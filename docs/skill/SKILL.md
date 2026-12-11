Work on projects of the max game editor (mge): worlds, maps, prefabs, terrain,
materials, tables, interfaces and the game code that runs them. Every action of
the editor is an operation, run here as a command:

```sh
{{exe}} <group> <command> --<argument> <value> [--json]
```

`{{exe}} help` lists the groups, `{{exe}} <group> --help` their commands,
`{{exe}} <group> <command> --help` the arguments of one. The full list is in
[references/operations.md](references/operations.md).

## How to work

1. Look first: `{{exe}} state editor --json` (which project, which map is open,
   what is unsaved), `{{exe}} entity tree --json`, `{{exe}} doc list --kind map`.
2. Change in small steps, read the answer of each one. Ids of entities come
   back from `entity create` and `prefab place`.
3. Check: `{{exe}} project check` lists what is broken. With an editor window
   open, `{{exe}} view screenshot --out shot.png` shows how it looks.

The project is the one the current folder is in, else `--project <folder>`.
When an editor has the project open and Settings › Agents › "Let agents in" is
on, commands run in that editor: changes show at once and every command is one
step of undo there. Otherwise the project is opened without a window and each
command saves what it changed (`--no-save` keeps it in memory, where it is lost).
Commands marked *window* in the reference only work with an open editor.

## Arguments

- Flags are typed: numbers, `true`/`false`, lists as `1,2,3`, objects as json
  or `@file.json`. `--args '{...}'` passes all arguments as one json object.
- A document is named `map:<name>` or `prefab:<name>` in `--doc`; without it the
  open one is meant. Entities are named by their numeric id.
- `entity update` and `doc update` take a json merge patch of what `entity get`
  and `doc get` show: name only what changes, `null` removes.
- Before writing a document, `{{exe}} doc schema --kind <kind>` shows its shape.
- `--json` prints the structured answer.

## Many steps at once

`history batch` runs several operations as one step of undo and takes all of
them back when one fails. `"$0"` stands for the id the first one answered with:

```sh
{{exe}} history batch --args '{"ops": [
  {"op": "entity_create", "args": {"name": "camp", "preset": "empty"}},
  {"op": "entity_create", "args": {"name": "fire", "preset": "point light", "parent": "$0"}}
]}'
```

## Exit codes

0 fine, 1 the operation failed (the message says why), 2 wrong usage, 3 no
project here, 4 needs an editor window, 5 timed out.

## More

- [references/world-building.md](references/world-building.md): terrain,
  placing things, light, sky, navigation, checking a scene.
- [references/documents.md](references/documents.md): the kinds of documents
  and how to change them.
- [references/game-code.md](references/game-code.md): the game crate, its
  components, building and running the game.
- An agent with the model context protocol can run `{{exe}} mcp`: the same
  operations as tools.
