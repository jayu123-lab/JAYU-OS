<div align="center">

<img src="assets/brand/jayu-os-256.png" alt="JAYU OS logo" width="128">

### JAYU OS — ORION Intelligence

*Your desktop. Your universe. Your intelligence.*

  A frame around the screen, a vertical bar and drawers that grow out of its
  edges, coloured with Material You from your wallpaper.

  [English](README.md) · [Español](README.es.md) · [Français](README.fr.md)

</div>

![JAYU OS on Windows: the dragon desktop with its widgets](assets/screenshots/jayu-os-escritorio-dragon.jpg)

**Status.** Early build. Testing on a real Windows PC is still pending. In development and not available yet: moving icons and folders across monitors, the wallpaper gallery, JAYU Update, ORION AI HUB and its memory, ORION Voice, Google Calendar, JAYU News and SENTINEL.

JAYU OS brings the look and feel of [Caelestia](https://github.com/caelestia-dots/shell),
the Quickshell shell for Hyprland, to Windows 10 and 11. It is written in Rust on
Direct3D, Direct2D and DirectComposition; it shares
Caelestia's design, not its code.

## Features

- **One continuous surface.** A thin frame surrounds every monitor, with the
  bar on the left. Drawers are part of the same shape: they melt out of the
  frame with Material 3 expressive motion instead of popping up as windows.
  Maximized windows stay inside the frame.
- **Bar.** Logo (opens the launcher), virtual desktops as workspaces with an
  animated indicator and the apps on each one, the active window, hidden tray
  icons, a vertical clock, network/Bluetooth/battery/Caps Lock status and a
  power button. Battery opens a popout with charge, charging and Energy Saver
  state. Scroll on the bar to switch desktops, change the volume (top half)
  or brightness (bottom half).
- **Dashboard** (hover the top edge): you and your uptime, a large clock, the
  month, CPU/memory/disk meters and what is playing, with controls and a
  progress arc around the cover. The **Weather** tab opens a
  full-size animated page: conditions now, feels-like, humidity, wind, chance
  of rain, sunrise and sunset, the next hours and a seven-day forecast. The
  bar can also show the temperature (Settings → Bar → Items → Weather); a
  click on it opens that page.
- **Launcher** (tap the Windows key, or click the logo): fuzzy search over the
  Start menu's apps with their icons; type `>` for commands — calculator,
  wallpaper switcher, colour scheme variant, light/dark, lock, sign out,
  sleep, restart, shut down. Arithmetic shows its result as you type.
- **Pinned apps.** Right-click an app on the bar to pin it; pinned and
  running apps share one strip.
- **Background apps bubble.** The tray's hidden icons in a small bubble,
  icons only, with a right-click menu to open an app, show it in its folder
  or close it.
- **Session menu** (power button): sign out, shut down, sleep, restart, with
  keyboard navigation.
- **Volume and brightness sliders** on the right edge when the level changes
  or when you hover there. Brightness works on external monitors over DDC/CI.
- **Material You.** The whole shell is coloured from the wallpaper (or
  Windows' accent colour, or a colour you pick), in nine scheme variants,
  dark or light, and recolours when the wallpaper changes.
- **Settings app** styled after Caelestia's Nexus, in eight languages, with a
  live preview of the colours. Changes apply immediately; `shell.json` can
  also be edited by hand.
- **Scriptable:** `jayu-os shell drawers toggle launcher`, `jayu-os shell scheme
  variant vibrant`, `jayu-os shell wallpaper set <file>`… (see
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#ipc)).
- A watchdog restores the Windows taskbar and work area if the shell exits
  unexpectedly.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how it works and which
Caelestia modules are done and planned.

## Its own desktop

JAYU OS can replace Windows' desktop with its own, drawn on the GPU just in
front of the wallpaper. Turn it on in Settings → Panels → *Desktop*.

- **Your icons, synced.** The Desktop folder's files and shortcuts with their
  real icons, starting from the layout Windows already had. Select several
  with a drag or Ctrl and move them together; the cells under the pointer
  glow as you drag.
- **Modern menus.** A right-click menu drawn by JAYU OS that still carries
  Windows' own commands (Open with, Send to, Git, Properties…), for one item or
  many.
- **Categories.** Optional boxes that sort the icons by kind (apps, folders,
  documents, images…) and move and resize like widgets; or keep a free
  layout and sort by name or kind.
- **Widgets.** Clock (digital, analog, stacked), music (crystal, wave,
  vinyl, poster, pill, with shuffle, repeat and the cover's colours),
  lyrics, calendar, notes, system meters and your Claude Code usage (read
  locally from `~/.claude`, nothing is sent).
- **Beautiful lyrics.** Synced lyrics that glide like Apple Music: each word
  fills with light as it is sung, the lines around blur, three dots breathe
  through pauses. Also in the island and six more styles (karaoke, pop, wave,
  neon, typewriter, lines).
- **An editor.** Click *Edit desktop* and each widget gets an inspector:
  style, colour (the theme's or your own), background (glass, liquid glass,
  solid or none), 3D tilt shown live, font (including the ones you install),
  parts to show, original size, remove.
- **Readable everywhere.** Widgets over the bare wallpaper pick light or dark
  text from what is behind them.
- **Desktop themes.** Seven presets in Settings (Minimal, Neon, Editorial,
  Zen, Retro, Cyber, Studio) that lay out and style the widgets in one click.
  Folders can take the theme's colours.

## Screenshots

<table>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/jayu-os-lanzador.jpg" alt="Launcher: pinned apps and categories"><br><sub>Launcher: pinned apps and categories</sub></td>
<td width="50%" valign="top"><img src="assets/screenshots/jayu-os-reloj-y-musica.jpg" alt="Clock, calendar and music"><br><sub>Clock, calendar and music</sub></td>
</tr>
<tr>
<td width="50%" valign="top"><img src="assets/screenshots/jayu-os-bosque-magico.jpg" alt="Desktop with the magic forest wallpaper"><br><sub>Desktop with the magic forest wallpaper</sub></td>
<td width="50%"></td>
</tr>
</table>

## Install

**[Download JAYU-OS-Setup.exe](https://github.com/jayu123-lab/JAYU-OS/releases/latest/download/JAYU-OS-Setup.exe)**
(Windows 10 version 1903 or later, or Windows 11; 64-bit). It installs for
your user only, without administrator rights. SmartScreen may not recognise
it yet: choose **More info → Run anyway**.

## Build and run

Prerequisites: Rust with the MSVC toolchain and the Visual Studio C++ Build
Tools, Node.js and pnpm.

```powershell
cargo run -p norbanner                 # the shell
cargo run -p jayu-os -- --restore    # bring the taskbar and work area back by hand
```

To try it without hiding your taskbar, point it at a test configuration:

```powershell
'{ "general": { "replaceTaskbar": false, "reserveSpace": false } }' > $env:TEMP\shell.json
$env:JAYU_OS_CONFIG = "$env:TEMP\shell.json"; cargo run -p norbanner
```

Settings:

```powershell
cd apps\settings
pnpm install
pnpm tauri dev
```

Tests and checks (as CI runs them):

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps\settings; pnpm test; pnpm build
```

## Project layout

| Path | Purpose |
|---|---|
| `apps/shell` | The shell (`jayu-os.exe`) |
| `apps/settings` | Tauri settings app (`jayu-os-settings.exe`) |
| `crates/norbanner-core` | Platform-independent motion, geometry, distance field, search |
| `crates/norbanner-theme` | Material You colour schemes |
| `crates/norbanner-config` | `shell.json` schema and persistence |
| `crates/norbanner-shell` | Windows services |
| `assets/fonts` | Rubik, a Material Symbols Rounded subset (`scripts/subset-icons.py`) and Faith Collapsing |

## Privacy

JAYU OS collects no data and has no telemetry. It makes these optional network requests:

- Settings asks GitHub Releases for a newer version when it opens (turn it
  off in Settings → General → *Check for updates*).
- Synced lyrics come from [LRCLIB](https://lrclib.net), and only after you allow
  online lookups (`dashboard.lyrics_online_consent`, off by default). Once
  allowed, the song's title, artist, album and length are sent, and only while
  the lyrics island is on. Looked-up lyrics are kept in memory for the session.
- The weather panel asks Open-Meteo for the city you set in Settings. It does
  not locate you by IP address. It runs only when you open the Weather tab, or
  while the bar's weather item (off by default) is on.

## Credits

JAYU OS is a fork of Norbanner, which was built from two open-source projects:

- **[Muelle](https://github.com/crafter-station/Muelle)** by Crafter Station
  and contributors (MIT): the Windows code base Norbanner started from.
- **[Caelestia](https://github.com/caelestia-dots/shell)** by soramane and
  contributors: the design Norbanner follows.

Fonts: [Rubik](https://fonts.google.com/specimen/Rubik)
(OFL), [Material Symbols](https://fonts.google.com/icons) (Apache 2.0) and
Faith Collapsing by nihilschiz (free, not for sale; its terms are in
`assets/fonts/FaithCollapsing-READ-ME.txt`).
Colour science: [material-colors](https://crates.io/crates/material-colors)
(MIT/Apache 2.0).

## License

[MIT](LICENSE)
