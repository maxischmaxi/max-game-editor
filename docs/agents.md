# Commands and agents

Everything the editor does to a project is also an operation with a name: one
command on the command line, and one tool of the model context protocol. The
[reference](operations.html) lists them all.

```sh
mge_editor help                                  # the groups and their commands
mge_editor entity create --name crate --preset cube --project <project>
mge_editor entity tree --json
mge_editor history batch --args @steps.json      # several operations, one step of undo
```

Without `--project` the project is the one the current folder is in. A command
saves what it changed unless `--no-save` is given.

| exit code | meaning |
| --------- | ------- |
| 0 | fine |
| 1 | the operation failed |
| 2 | wrong usage |
| 3 | no project |
| 4 | needs a window |
| 5 | timed out |

For an agent, `mge_editor mcp` serves the same operations over stdin and
stdout:

```json
{ "mcpServers": { "mge": { "command": "mge_editor", "args": ["mcp", "--project", "<project>"] } } }
```

Some agents only take so many tools (Windsurf 100, Copilot in VS Code 128
including its own). `--tools` lists fewer of them:

```json
{ "mcpServers": { "mge": { "command": "mge_editor", "args": ["mcp", "--tools", "core,terrain"] } } }
```

`core` is the state, the schema, documents, entities, components, prefabs and
history; groups are named as in `mge_editor help`. The tools left out can
still be called by name: `ops_list` shows them all, `ops_describe` explains
one and `ops_call` runs it.

Before an agent writes a document it can read its shape with
`mge_editor doc schema --kind <kind>`, and `mge_editor project check` lists
everything the editor warns about: files that are gone, material graphs that
do not compile, behaviors and animators that cannot run, tables, interfaces,
skies and texts.

When an editor has the project open and "Let agents in" is on (Settings ›
Agents, off by default), commands and agents work in that editor: changes show
up at once, every operation is one step of undo, and the tools that need a
window work too. Otherwise the project is opened without a window. The server
of the editor listens on this computer only and wants a token.

## Skill and server for coding agents

The editor brings a skill along: a folder `mge-editor` with a short guide on
how to build worlds with these commands, and a reference of every operation.
Agents that know skills (Claude Code, Codex, Gemini CLI, opencode, Copilot
CLI, Cursor, Windsurf) read it when a project of the editor comes up.

Settings › Agents › Coding agents lists the agents found on this computer, each
with a switch for the skill and one for the server. Several setups of Claude
Code are found too: `CLAUDE_CONFIG_DIR`, `~/.claude`, and folders below home
that hold a `.claude.json` with its settings. Others are added by their folder.
The same from the command line:

```sh
mge_editor agents                     # the agents found and what they have
mge_editor agents install             # skill and server for all of them
mge_editor agents install --skill 2   # only the skill, only for the second
mge_editor agents remove codex
mge_editor skill write <folder>       # the skill into <folder>/mge-editor
```

The skill and the server entry name the program that wrote them: its name
when it is on the path, else where it is. A skill or entry of the same name
that the editor did not write is left alone, and settings files are backed up
to `.bak` before they change. Files with comments (`opencode.jsonc`) are not
touched, their entry is added by hand.
