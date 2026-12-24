<div align="center">

<img src="crates/shell/src-tauri/icons/128x128.png" alt="sofa" width="96" height="96" />

# sofa

**Turn your Windows gaming PC into a console, and keep Windows.**

[![CI](https://github.com/S0up12/sofa-launcher/actions/workflows/ci.yml/badge.svg)](https://github.com/S0up12/sofa-launcher/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/S0up12/sofa-launcher)](https://github.com/S0up12/sofa-launcher/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078d4)

[sofalauncher.com](https://sofalauncher.com) · [Download](https://github.com/S0up12/sofa-launcher/releases/latest) · [Ko-fi](https://ko-fi.com/soup12)

<img src=".github/images/coverflow.png" alt="The game library in Coverflow: game cases in a row, the selected one lit from behind" width="100%" />

</div>

sofa is a full-screen game launcher for the TV and the couch. Wake the PC with the controller, sign
in with the controller, pick a game from a shelf of cases and play. The TV switches on and off with
the PC. When you are done, Windows is still there, untouched.

> sofa is in beta (0.x). Expect rough edges, and please report them.

## Screenshots

| Shelf | Wall |
|---|---|
| ![Shelf layout: the selected case large, the rest lined up beside it](.github/images/shelf.png) | ![Wall layout: three rows of game cases](.github/images/wall.png) |

<img src=".github/images/settings.png" alt="The settings menu, Cases page" width="50%" />

The games shown are made up; these are the covers sofa generates for a game without art.

## Features

- **One library.** Steam, Epic, GOG, EA, Ubisoft, Battle.net, Rockstar and Xbox games in one place,
  as game cases in Coverflow, Shelf, Wall, Spotlight or Rows. Sort by recent, title, most played or favourites.
- **Sign in with the pad.** At the lock screen sofa shows a number pad, so you enter your Windows PIN
  with the controller.
- **TV on, TV off.** Pair a Samsung TV once; it switches on when the PC wakes and off when it sleeps.
- **Controller as mouse.** Outside the launcher and games, one stick moves the pointer and the other
  scrolls, with an on-screen keyboard for typing.
- **A Guide button for mid-game.** Press Guide and sofa comes forward: switch games, change things,
  then get back to playing.
- **Covers that fill in themselves.** Covers, logos and backgrounds come from SteamGridDB (free key)
  or the Steam store. A game without art gets a generated cover.
- **Made for the couch.** Everything works with a controller, with Xbox, PlayStation, Nintendo and
  Steam Deck button icons; keyboard and mouse work too.

## Install

1. Download `sofa-setup-<version>.exe` from [Releases](https://github.com/S0up12/sofa-launcher/releases/latest).
2. Run it. **Windows SmartScreen will warn** that the publisher is unknown: sofa is not code-signed
   yet. Choose *More info*, then *Run anyway*.
3. The installer asks for administrator rights once. It installs sofa, the lock-screen number pad
   service and, if they are missing, the ViGEmBus and HidHide drivers (see [SECURITY.md](SECURITY.md)
   for what each does).
4. sofa opens with a short setup: controller, sign-in, TV, games and covers.

Requirements: Windows 11 (64-bit; Windows 10 is untested) and a controller (Xbox, PlayStation,
Nintendo or another pad Windows recognises).

sofa updates itself: Settings > System > Updates.

## Build from source

You need Rust (stable, MSVC toolchain), Node.js, the Visual Studio C++ build tools with the Windows
SDK, and CMake on your PATH (SDL3 is built from source).

```powershell
# The launcher's interface (Tauri 2 + Svelte), built without an installer
cd crates/shell
npm install
npx tauri build --no-bundle

# The agent, which starts the launcher
cd ../..
cargo build --release -p sofa-agent
```

Run `target\release\sofa-agent.exe --open` (or your `CARGO_TARGET_DIR`). For development,
`npm run dev` in `crates/shell` serves the interface in a browser with a demo library.

To try a change in seconds instead of minutes, build with the `quick` profile (about 7 s for both
parts after a small Rust edit, against 2.5 minutes). It is never shipped. The two exes end up next to
each other in `target\quick`:

```powershell
npm run build --prefix crates/shell
cargo build --profile quick -p sofa-shell --features tauri/custom-protocol
cargo build --profile quick -p sofa-agent
```

Checks: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo fmt --check` and `npm run check` in `crates/shell`.

### How it fits together

| Part | What it does |
|---|---|
| `crates/agent` | Always running, no window: controller input, game library, launching, TV, updates |
| `crates/shell` | The launcher you see (Tauri 2, WebView2, Svelte); it only draws, the agent owns input and data |
| `crates/logon` | The `sofa-logon` service: the number pad on the lock screen |
| `crates/input`, `osk`, `tv`, `core` | Controller mouse, on-screen keyboard, TV control, shared types |
| `crates/setup` | The installer app |
| `site` | sofalauncher.com |

## Support

sofa is free and open source. If it makes your couch better, you can chip in on
[Ko-fi](https://ko-fi.com/soup12). Issues and feature requests are welcome: see
[CONTRIBUTING.md](CONTRIBUTING.md). Security problems: see [SECURITY.md](SECURITY.md).

## Licence

[GPL-3.0](LICENSE). Third-party licences: `crates/shell/public/THIRD_PARTY_NOTICES.txt` and
`THIRD_PARTY_NOTICES_RUST.txt`.

sofa is an independent project, not affiliated with Microsoft, Sony, Nintendo, Valve, Samsung or
SteamGridDB. Their names are used only to say what sofa works with.
