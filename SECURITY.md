# Security

sofa makes a Windows PC behave like a console, so parts of it touch the sign-in screen and run with
high privileges. This page says what those parts do, what they store and how to report a problem.

## Reporting a vulnerability

Please do not open a public issue. Use **Report a vulnerability** on the repository's
[Security tab](https://github.com/S0up12/sofa-launcher/security) (GitHub's private reporting).
Include the sofa version (Settings > System > Updates) and the steps to reproduce. You will get an
answer within a week.

Only the latest release gets security fixes.

## What runs with high privileges

**The `sofa-logon` service** runs as LocalSystem. It does as little as possible:

- It shows a number pad on the lock screen so you can type your Windows PIN with a controller,
  and types the digits into the PIN box. The PIN is never stored or logged, not even its length.
- Optionally, it switches the TV on at the sign-in screen. The network part runs in a separate
  child process with a restricted token at Low integrity, never in the service itself.
- It refuses to install unless its executable is in a folder only administrators can write to
  (Program Files), so nobody can swap the binary to get SYSTEM.
- Its log lives under `%ProgramFiles%\sofa\logs`, writable by SYSTEM only, and contains state
  changes and errors only.

Everything else (the launcher, the controller mouse, game launching, art downloads) runs as your
normal user, without administrator rights.

**The installer** asks for administrator rights once. It installs sofa to Program Files, registers
the service and, when they are missing, installs two drivers:
[ViGEmBus](https://github.com/nefarius/ViGEmBus) (a virtual Xbox controller) and
[HidHide](https://github.com/nefarius/HidHide) (hides the real controller from games while the
virtual one is in use). Their installers are pinned by SHA-256 in the build script.

## What sofa stores

| What | Where | How |
|---|---|---|
| Windows PIN | nowhere | typed through and forgotten |
| Windows password (only if you turn on automatic sign-in with `sofa-logon autologon enable`) | LSA secret `DefaultPassword` | the same storage Windows and Sysinternals Autologon use; never in the registry or a file as text |
| SteamGridDB API key | `%APPDATA%\sofa\secrets` | encrypted with DPAPI for your Windows user |
| TV pairing token | `%APPDATA%\sofa\settings.json`, and `%ProgramFiles%\sofa\tv.json` (admin-only) for the service | plain text: it only lets a device on your network control the TV; never shown in the launcher's interface |
| Settings, game list, art | `%APPDATA%\sofa` | plain files; no passwords or keys |

Diagnostics export (Settings > System) zips logs, settings and the game list to your Desktop. It
leaves out keys and tokens; nothing is sent anywhere unless you send the file yourself.

## Network

sofa connects to:

- **SteamGridDB** and the **Steam store** for covers, logos, backgrounds and game details.
- **GitHub Releases** once a day to check for updates. An update is only installed when its
  `latest.json` carries a valid ECDSA P-256 signature from the sofa release key, and the
  downloaded installer matches the SHA-256 in it. Downloads only follow redirects to GitHub.
- **Your TV** on the local network, if you paired one.

There is no telemetry and no account.

## Unsigned builds

Releases are not code-signed yet, so Windows SmartScreen warns when you run the installer. Download
sofa only from this repository's [Releases](https://github.com/S0up12/sofa-launcher/releases)
page or [sofalauncher.com](https://sofalauncher.com), which links there.
