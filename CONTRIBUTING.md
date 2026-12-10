# Contributing to MaxGameEditor

Thanks for wanting to help. Bug reports, ideas and pull requests are all welcome.

## Reporting a bug

Open an [issue](https://github.com/maxischmaxi/max-game-editor/issues/new/choose) with

- what you did, what you expected and what happened instead,
- the version (`mge_editor --version` or the name of the download) and your system,
- the log of the editor if it crashed, and a small project that shows the bug if you can.

## Setting up

```sh
git clone https://github.com/maxischmaxi/max-game-editor.git
cd max-game-editor
cargo run -p mge_editor
```

Rust stable (edition 2024). On Linux you also need the usual Bevy libraries:
alsa, udev, wayland and xkbcommon (`libasound2-dev libudev-dev libwayland-dev
libxkbcommon-dev` on Debian and Ubuntu).

## Before a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Format with `cargo fmt --all`, CI rejects code that is not formatted.
- Keep one topic per pull request and say in its description what changes for
  someone using the editor.
- New behaviour gets a test where that is possible without a window.
- Comments say why, not what, and are written in plain English.

## Releases

Releases are made by the maintainer only. Pushes to `main` build nothing; a
version tag does:

1. Set `version` in `[workspace.package]` of `Cargo.toml` and commit it.
2. `git tag v<version> && git push origin v<version>`

The workflow `.github/workflows/release.yml` checks that the tag matches the
version, builds the editor for Linux, Windows and macOS, uploads it to a GitHub
release and publishes `max-game-editor-bin` to the AUR. A tag with a `-`
(`v0.2.0-rc.1`) becomes a pre-release and skips the AUR.

## License

By contributing you agree that your contribution is licensed like the files
it touches: changes to `crates/mge_editor` under the GNU General Public License
v3.0 or later, everything else under the Mozilla Public License 2.0.
