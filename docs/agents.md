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

When an editor has the project open and "Let agents in" is on (Settings ›
Agents, off by default), commands and agents work in that editor: changes show
up at once, every operation is one step of undo, and the tools that need a
window work too. Otherwise the project is opened without a window. The server
of the editor listens on this computer only and wants a token.
