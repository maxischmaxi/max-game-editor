# max game editor

A game engine and editor on top of [Bevy](https://bevyengine.org) 0.20. Worlds,
maps, prefabs, materials, interfaces and tables are made in the editor and
stored as RON files; a game is a plain Rust crate that loads them through the
runtime.

- [Getting started](start.html): install, open the editor, run the examples.
- [A game on the engine](game.html): the game crate, `LaunchPlugin` and `MgePlugin`, playing from the editor.
- [Builds](builds.html): Linux, Windows, macOS, the web and servers, what the checks mean.
- [Commands and agents](agents.html): every operation of the editor on the command line and over MCP.
- [Operations](operations.html): the reference of all operations, generated from the editor.
- [Mods and plugins](mods.html): data mods for players, plugins for code.

This site is written by `mge_editor docs-site <folder>`, the pages come from
`docs/` in the repository and the reference from the editor itself, so it
never lags behind the commands.
