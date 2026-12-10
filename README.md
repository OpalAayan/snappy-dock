<div align="center">

<img src="assets/logo.svg" alt="Snappy Dock Logo" width="120" />

# Snappy Dock

**A lightweight, native Wayland dock written in pure Rust with pure-CPU `wl_shm` + `tiny-skia` rendering, 0% idle CPU, VSync spring magnification, and a hardware-accelerated GTK4 Settings Studio.**

[![Language: Rust](https://img.shields.io/badge/Rust-2024_Edition-orange.svg)](https://www.rust-lang.org/)
[![Wayland: wlr-layer-shell](https://img.shields.io/badge/Wayland-wlr--layer--shell-blue.svg)](https://wayland.freedesktop.org/)
[![Idle CPU: 0%](https://img.shields.io/badge/Idle_CPU-0%25_Wakeups-brightgreen.svg)](#highlights)
[![Settings UI: GTK4 GPU](https://img.shields.io/badge/Settings_GUI-GTK4_GPU-9b82f3.svg)](#snappy-settings-studio)
[![License: MIT](https://img.shields.io/badge/License-MIT-lightgrey.svg)](LICENSE)

</div>

---

## Showcase

### Live Dock (`snappy-dock`)

<div align="center">

<img src="assets/live.png" alt="Snappy Dock running in Snappy mode" width="820" />

<sub><i>VSync critically-damped spring magnification, neighbor push, running/active dot indicators, and native Wayland context menus.</i></sub>

</div>

### Settings Studio (`snappy-settings` / `snappy-dock --config-gui`)

<div align="center">

<img src="assets/MotionLab.png" alt="Snappy Settings Motion Lab oscilloscope and live dock strip" width="820" />

<br />

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/theme.png" alt="Appearance and theme presets" width="400" /><br />
      <sub><b>10 Built-in Theme Presets & Live Dock/Menu Preview</b></sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/cardpreview.png" alt="Drag-and-drop card shuffle and pinned app overrides" width="400" /><br />
      <sub><b>Visual Dock Order Preview Card Shuffle & Overrides</b></sub>
    </td>
  </tr>
</table>

</div>

---

## Highlights

- **Pure-CPU Dock Binary (`snappy-dock`):** Built directly on `smithay-client-toolkit`, `tiny-skia`, `resvg`, `cosmic-text`, and `calloop` over Wayland `wl_shm`, with zero GTK, OpenGL, Vulkan, or GPU context overhead inside the dock process.
- **Zero Idle CPU & Zero Hot-Frame Allocations:** `wl_surface.frame()` callbacks are requested only while springs or Auto-Hide transitions are in motion; at rest, the dock sits at **0 wakeups/sec**. All layout and spring buffers are preallocated.
- **Snappy VSync Magnification:** Interactive macOS-style magnification driven by critically-damped springs with four falloff curves (`Gaussian`, `Cosine`, `Cubic`, `Linear`), neighbor spacing spread, and selectable `Static` mode.
- **Native Multi-Monitor & Fractional HiDPI:** Per-output `zwlr_layer_surface_v1` surfaces with dynamic `wp_fractional_scale_v1` + `wp_viewporter` crisp icon rasterization (rasterized once per scale at max magnified size, never re-rasterized during hover).
- **In-Buffer Auto-Hide & Dodge Windows:** Smooth off-edge slide animation (`never`, `always`, `dodge`) inside a static transparent bounding box with dynamic `wl_surface.set_input_region` click-through masks to avoid compositor relayout thrash.
- **Rich Context Menus & Launcher:** Seat-grabbed 3-page native `xdg_popup` menus (running instance switcher, Focus / Pin / Unpin / Float / Fullscreen / Close, scrollable Move-to-Workspace), click-through hover tooltips, and customizable launcher button (`dots` 9-dot grid or any Nerd Font glyph).
- **OLED-Black GTK4 GPU Settings Studio (`snappy-settings`):** Separate companion app launched via `snappy-dock --config-gui` featuring an OLED-black (`#000000`) & Light Mode Material 3 theme, live interactive wave oscilloscope + spring simulator, 10 color presets, custom RGBA editor, drag-and-drop pinned card shuffle, and 150 ms debounced Live Apply.
- **Systemd-Ready Lifecycle:** Single dock binary (no shell wrappers or `pkill`), Unix domain control socket (`$XDG_RUNTIME_DIR/snappy-dock.sock`), `inotify` live reload on atomic saves, `SIGHUP` reload, `SIGTERM`/`SIGINT` cleanup, `SIGPIPE` immunity, and zero-dependency `sd_notify` (`READY=1`, `RELOADING=1`, `STOPPING=1`).

---

## Requirements

- **Wayland Compositor:** `wlr-layer-shell` support (**Hyprland** is supported in v0.1).
- **Build Toolchain:** Rust toolchain supporting **Edition 2024** (`rustc >= 1.85`), `cargo`, `make`, and `pkg-config`.
- **GTK 4 (`>= 4.14`):** Required only for building/running the companion `snappy-settings` GUI (`snappy-dock` itself has zero GTK dependencies).

### System Packages

| Distro | Packages |
| --- | --- |
| **Arch Linux** | `rust` (or `rustup`) `make` `pkgconf` `gtk4` `libxkbcommon` |
| **Debian / Ubuntu (24.10+)** | `make` `pkg-config` `libgtk-4-dev` `libxkbcommon-dev` |
| **Fedora** | `make` `pkgconf-pkg-config` `gtk4-devel` `libxkbcommon-devel` |

> **Tip:** To compile only the pure-CPU dock binary without GTK4 installed, run:
> ```sh
> cargo build --release -p snappy-dock
> ```

---

## Build & Install

The root [`Makefile`](Makefile) builds both `snappy-dock` and `snappy-settings` in release mode and handles `sudo` privilege-dropping cleanly so `target/` stays owned by your user.

```sh
# Build release binaries (target/release/snappy-dock & target/release/snappy-settings)
make

# System-wide install to /usr/local (binaries, config.ini.example, desktop entry)
sudo make install
```

### User-Local Install (No `sudo`)

```sh
make install-user   # Installs into ~/.local/bin and ~/.local/share
```

### Additional Make Targets

| Command | Action |
| --- | --- |
| `make verify` | Run `cargo test --workspace` + strict `clippy` (`-D warnings`) |
| `make uninstall` | Remove system-wide installed files (preserves `~/.config/snappy-dock/`) |
| `make uninstall-user` | Remove `~/.local` installed files (preserves `~/.config/snappy-dock/`) |
| `make clean` | Delete `target/` build artifacts |
| `make help` | List all targets and configurable variables (`PREFIX`, `DESTDIR`) |

---

## Quick Start & Autostart

Copy the example configuration to create your personal config (optional; Snappy Dock runs out of the box with built-in defaults):

```sh
mkdir -p ~/.config/snappy-dock
cp /usr/local/share/snappy-dock/config.ini.example ~/.config/snappy-dock/config.ini
```

### Hyprland Autostart

Add to `~/.config/hypr/hyprland.conf`:

```ini
exec-once = snappy-dock
```

Or bind a key to toggle visibility or open settings:

```ini
bind = SUPER, D, exec, snappy-dock toggle
bind = SUPER SHIFT, D, exec, snappy-dock --config-gui
```

### Systemd User Service (`Type=notify`)

Snappy Dock natively speaks `sd_notify` (`READY=1`, `RELOADING=1`, `STOPPING=1`) and reloads cleanly on `SIGHUP`:

```ini
# ~/.config/systemd/user/snappy-dock.service
[Unit]
Description=Snappy Dock Wayland Dock
PartOf=graphical-session.target
After=graphical-session.target

[Service]
Type=notify
ExecStart=/usr/local/bin/snappy-dock
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=2

[Install]
WantedBy=graphical-session.target
```

---

## CLI Usage & Controls

### Commands & Flags

```sh
snappy-dock                  # Start the Wayland wlr-layer-shell dock
snappy-dock --config-gui     # Open Snappy Settings studio (-g, --gui, settings)
snappy-dock reload           # Reload config.ini and pinned apps on running instance
snappy-dock restart          # Restart running instance (-r, --restart)
snappy-dock status           # Query running status & summary (-s, --status)
snappy-dock toggle           # Toggle dock visibility (-t, --toggle)
snappy-dock kill             # Gracefully stop the running instance (-k, --kill)
snappy-dock config           # Print resolved config, pinned, and socket paths (-c)
snappy-dock -V               # Enable debug stderr logging (-VV or --verbose --verbose for trace)
snappy-dock --once           # Print initial WM snapshot + resolved icons and exit
snappy-dock --dump-state     # Stream live WM events & resolved icons to stdout
snappy-dock --version        # Print version (-v)
snappy-dock --help           # Print usage summary (-h)
```

### Pointer Interactions

| Input | Action |
| --- | --- |
| **Left-click** launcher button | Launch `LauncherCmd` detached (defaults to `fuzzel`) |
| **Left-click** pinned app (not running) | Launch application from `.desktop` entry |
| **Left-click** running app (1 window) | Focus / raise its window (or cycle if unfocused) |
| **Left-click** running app (multiple windows) | Cycle focus across the app's running windows |
| **Right-click** app icon | Open 3-page context menu (instances, Focus/Float/Fullscreen/Pin/Close, Move to workspace) |
| **Hover** edge (Auto-Hide enabled) | Reveal dock from 4 px edge hotspot strip |

---

## Documentation

- [**Configuration Guide (`docs/CONFIGURATION.md`)**](docs/CONFIGURATION.md): Every section and key in `config.ini`, `pinned` format, theme presets, live reload, and IPC socket protocol.
- [**Architecture Overview (`docs/ARCHITECTURE.md`)**](docs/ARCHITECTURE.md): Workspace crate design, pure-CPU `wl_shm` + `tiny-skia` pipeline, spring math, Auto-Hide/Dodge geometry, and GTK4 companion UI architecture.
- [**Example Config (`config/config.ini.example`)**](config/config.ini.example): Annotated configuration template.

---

## Credits & Inspiration

| Project                                             | Contribution                                                      |
| -----------------------------------------------------| -------------------------------------------------------------------|
|
 **[nwg-dock-hyprland](https://github.com/nwg-piotr/nwg-dock-hyprland) & [nwg-dock](https://github.com/nwg-piotr/nwg-dock)** | Massive inspiration |


## AI Disclosure

> **Snappy Dock** was originally written by me in **QML + C** and has since been rewritten in **Rust** using [`tiny-skia`](https://crates.io/crates/tiny-skia) and **GTK4** (for the settings app), with the assistance of **Google Gemini Neon** on **Antigravity**.
> 
> The codebase has been-and will continue to be-reviewed and tested under my direct supervision on my local machine before any commit to `main`, ensuring safety, stability, and a reliable daily-driver experience.

 _I wish, i can vibe while coding too~ rather than arguing with agents to translate the damn thing as intended_

---

<div align="center">

### Made with love by [OpalAayan](mailto:YougurtMyFace@proton.me) & [Badboii](https://github.com/WickedKakashi)

[![Star](https://img.shields.io/github/stars/OpalAayan/snappy-switcher?style=social)](https://github.com/OpalAayan/snappy-switcher)

## Star History

<a href="https://www.star-history.com/?repos=opalaayan%2Fsnappy-dock&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=opalaayan/snappy-dock&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=opalaayan/snappy-dock&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=opalaayan/snappy-dock&type=date&legend=top-left" />
 </picture>
</a>

<p align="center"><img src="https://raw.githubusercontent.com/catppuccin/catppuccin/main/assets/footers/gray0_ctp_on_line.svg?sanitize=true" /></p>

<sub>Licensed under GPL-3.0</sub>

</div>

## License

Licensed under the [MIT License](LICENSE). Copyright (c) 2026 Aayan~.
