# Builds

File › Build makes folders that can be given away: the program, the exported
project in `data` and what `extra` names. Each target is one command run in
the game crate; a failed target does not stop the others. With "Archive" on
every folder is also written as a zip.

| target  | command | what comes out |
| ------- | ------- | -------------- |
| linux   | `cargo build --release` | the program and `data` |
| windows | `cargo xwin build --release --target x86_64-pc-windows-msvc` | the `.exe` and `data`, `icon.ico` of the game crate as its icon |
| macos   | `cargo build --release --target aarch64-apple-darwin`, off a Mac `cargo zigbuild` | `<name>.app` |
| web     | `cargo build --profile wasm-release --target wasm32-unknown-unknown` | a page with `index.html`, bound with wasm-bindgen, made smaller with wasm-opt |
| server  | `cargo build --release` | the program and `start-server.sh` or `.bat`, which starts it without a window |

Builds never use the `dev` feature, the checks refuse a command that does.
The checks above the Build button also name the tools that are missing and how
to install them.

## macOS

A target of the kind "macOS app" puts the program into an application bundle:

```text
Game.app/Contents/Info.plist
Game.app/Contents/MacOS/<program>
Game.app/Contents/Resources/data/…
Game.app/Contents/Resources/icon.icns
```

- The name of the bundle is the name of the build, its id the "Bundle id"
  field (empty makes `org.mge.<name>`), its version the version of the build.
- The icon is `icon.icns` of the game crate, else one made from `icon.png`
  of the project.
- The bundle is signed ad hoc, with `codesign` on a Mac or `rcodesign`
  elsewhere: a Mac with an Apple chip starts no program without a signature.
  This is not notarization; players open a game that is not notarized with a
  right click the first time, or the game goes through Steam.
- Off a Mac the target is off by default. It builds with `cargo zigbuild`
  (`cargo install cargo-zigbuild`, and zig) and a macOS SDK named by
  `SDKROOT`.
- A Steam build ships `libsteam_api.dylib` next to the program in the bundle.

## Steam

With a Steam app id the build window adds the Steam fields: the builds for
players are made with the `steam` feature, Linux in the Steam Runtime
(`tools/build-linux-steam.sh`, podman or docker), and the library of Steam is
copied next to the program. `steam_appid.txt` is never shipped.
