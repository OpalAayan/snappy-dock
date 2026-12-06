# Snappy Dock Configuration Guide

Snappy Dock is configured with plain INI files in `$XDG_CONFIG_HOME/snappy-dock/` (falling back to `~/.config/snappy-dock/`). All settings can also be edited visually in **Snappy Settings** (`snappy-dock --config-gui`).

---

## 1. File Locations & Syntax

| File | Default Path | Purpose |
| --- | --- | --- |
| **Config** | `~/.config/snappy-dock/config.ini` | Dock behavior, icons, margins, typography, theme, and overrides |
| **Pinned Apps** | `~/.config/snappy-dock/pinned` | Ordered list of pinned window classes |
| **Control Socket** | `$XDG_RUNTIME_DIR/snappy-dock.sock` (fallback `/tmp/snappy-dock-<uid>.sock`) | Unix domain control socket for live IPC commands |
| **Example Config** | `/usr/local/share/snappy-dock/config.ini.example` | Annotated default template ([`../config/config.ini.example`](../config/config.ini.example)) |

Inspect your active resolved paths at any time:

```sh
snappy-dock config
```

### INI Parsing & Validation Rules

- Section headers (`[Dock]`, `[Icons]`, etc.) and key names are **case-insensitive**.
- Blank lines and lines starting with `#` or `;` are treated as comments.
- Booleans accept `true`/`false`, `yes`/`no`, `1`/`0`, or `on`/`off`.
- If `config.ini` does not exist yet, Snappy Dock starts silently with built-in defaults (`DockConfig::default()`).
- Invalid enum values warn on `stderr` and fall back to safe defaults; numeric values outside bounds warn and clamp or fall back cleanly without crashing.
- Legacy deprecated keys `ContractDelay` and `RestoreDelay` in `[Dock]` are ignored quietly so older config files load without warning spam.

---

## 2. `[Dock]` Section

| Key | Accepted Values | Built-in Default | Notes |
| --- | --- | --- | --- |
| `WM` | `auto`, `hyprland`, `sway`, `niri`, `mango` | `auto` | Window manager backend (`hyprland` implemented in v0.1). |
| `Position` | `bottom`, `top`, `left`, `right` | `bottom` | Screen edge where the dock is anchored. |
| `Alignment` | `center`, `start`, `end` | `center` | Horizontal docks: `start` = left, `end` = right. Vertical docks: `start` = top, `end` = bottom. |
| `Layer` | `background`, `bottom`, `top`, `overlay` | `overlay` | `wlr-layer-shell` surface layer. Use `overlay` for `Mode=snappy`. |
| `FullWidth` | boolean | `false` | Stretch the dock pill across the full monitor width (or height on `left`/`right`). |
| `ExclusiveZone` | `false`, `true`, `auto`, or integer `px >= 0` | `false` | Reserve tiled window space. Ignored when `AutoHideMode` is `always` or `dodge`. |
| `ExclusiveZoneValue` | `0`, `auto`, or positive integer `px` | `0` | Pixel size reserved when `ExclusiveZone=true`. `0`/`auto` auto-calculates in `static` mode. |
| `AutoHideMode` | `never`, `always`, `dodge` | `never` | `never` stays visible; `always` hides when pointer leaves; `dodge` hides when an active-workspace window overlaps the dock. |
| `AutoHide` | boolean | `false` | Legacy fallback (`true` maps to `always`). Ignored when `AutoHideMode` is explicitly set. |
| `HotspotDelay` | `0..=5000` (ms) | `300` | Delay before hiding after the pointer leaves the dock / edge hotspot. |
| `Mode` | `static`, `snappy` | `static` *(example sets `snappy`)* | `static` fixes icon sizes; `snappy` enables VSync spring magnification. |
| `Curve` | `gaussian`, `cosine`, `cubic`, `linear` | `gaussian` | Falloff curve shape in `snappy` mode. |
| `Magnification` | `0.0..=2.0` | `0.78` | Extra zoom factor (`0.78` = `1.78×` peak scale, `2.0` = `3.00×`). Clamped. |
| `Spread` | `1..=6` | `3` | Neighbor influence spread along each side of the cursor. Clamped. |
| `IconSpacing` | `0+` (px) | `2` | Gap between resting icon cells in logical pixels. |
| `RiseSpacing` | `0.0..=2.0` | `0.5` | How strongly magnified icons push neighboring cells apart (`0.0` = none, `1.0` = full gap). Clamped. |
| `LauncherCmd` | command string | `fuzzel` | Command launched detached when clicking the launcher button. |
| `LauncherPos` | `start`, `end`, `none` | `start` | Placement of the launcher button (`none` hides it completely). |
| `LauncherIcon` | `"dots"` or glyph/text string | `dots` | `"dots"` (`"0"`, `"auto"`, `"none"`, empty) draws the 9-dot grid; any other string draws via `[Font]` (Nerd Font glyphs supported). |
| `LauncherIconSize` | `0+` (px) | `0` | Custom launcher glyph size in logical pixels (`0` scales with `IconSize`). |
| `LauncherHoverBg` | boolean | `true` | Show hover background box behind the launcher button. |
| `LauncherHoverBgSize` | `0+` (px) | `0` | Custom launcher hover highlight size (`0` = auto). |
| `IconHoverBg` | boolean | `true` | Show hover background box behind hovered app icons. |
| `WorkspaceCount` | `1..=20` | `5` | Number of workspace targets listed in the right-click **Move to workspace** submenu. |

> [!NOTE]
> - **`AutoHideMode` + `ExclusiveZone`:** Exclusive zones are automatically suppressed when `AutoHideMode` is `always` or `dodge` so hidden docks never leave an empty dead zone.
> - **`Mode=snappy` + `Layer=overlay`:** Keep `Layer=overlay` when using `snappy` magnification so magnified icons rising out of the pill are never clipped by windows above.

---

## 3. `[Icons]` Section

| Key | Accepted Values | Built-in Default | Notes |
| --- | --- | --- | --- |
| `IconSize` | `8..=256` (px) | `48` | Base logical icon size (`[Dock]` also accepts `IconSize` for compatibility). |
| `Theme` *(alias `IconTheme`)* | theme name or `default` | `""` (system/hicolor) | XDG icon theme directory name (e.g., `Tela-dracula`, `Papirus`). `default` clears to auto/hicolor. |
| `Fallback` *(alias `FallbackIcon`)* | icon name | `application-x-executable` | Fallback icon name when an app icon cannot be found. |

---

## 4. `[Margins]` Section

Outer gap in logical pixels between the dock and each screen edge.

| Key | Accepted Values | Built-in Default |
| --- | --- | --- |
| `Top` | non-negative integer (`px`) | `0` |
| `Bottom` | non-negative integer (`px`) | `5` |
| `Left` | non-negative integer (`px`) | `0` |
| `Right` | non-negative integer (`px`) | `0` |

---

## 5. `[Font]` Section

Used for hover tooltips, 3-page context menu labels, and custom text/Nerd Font `LauncherIcon` glyphs.

| Key | Accepted Values | Built-in Default |
| --- | --- | --- |
| `Family` | System font family name | `Sans` |
| `Weight` | `Light`, `Normal` (`Regular`), `Medium`, `SemiBold` (`DemiBold`), `Bold` | `Bold` |

---

## 6. `[Theme]` Section

All color keys accept `#RRGGBB`, `#RRGGBBAA`, `rgba(r, g, b, a)`, `rgb(r, g, b)`, or `transparent`.

| Key | Aliases | Built-in Default | Notes |
| --- | --- | --- | --- |
| `Background` | `BgColor`, `DockBg` | `rgba(18, 18, 28, 0.78)` | Dock pill background fill |
| `BorderColor` | `DockOutline`, `OutlineColor` | `rgba(255, 255, 255, 0.08)` | Dock pill border stroke |
| `BorderWidth` | `OutlineBorderWidth` | `1` | Dock border thickness in px (`0` disables border) |
| `Radius` | `DockRadius` | `16` | Dock pill corner radius in px |
| `DotActive` | *None* | `#CBA6F7` | Active/focused window indicator pill |
| `DotRunning` | *None* | `rgba(255, 255, 255, 0.55)` | Running (unfocused) window indicator dot |
| `AccentColor` | `Accent` | `#CBA6F7` | Primary dock accent color |
| `TextColor` | *None* | `#CDD6F4` | Tooltip text & custom launcher glyph color |
| `IconHoverBg` | *None* | `rgba(255, 255, 255, 0.10)` | App icon hover highlight fill |
| `LauncherHoverBg` | *None* | `#FFFFFF24` | Launcher button hover highlight fill |
| `MenuBg` | `MenuBackground` | `rgba(20, 20, 33, 0.92)` *(or inherits `Background`)* | Context menu surface background |
| `MenuBorder` | `MenuBorderColor` | `rgba(255, 255, 255, 0.10)` *(or inherits `BorderColor`)* | Context menu outline border |
| `MenuHoverBg` | `MenuHover` | `rgba(255, 255, 255, 0.08)` *(or inherits `IconHoverBg`)* | Hovered menu row highlight |
| `MenuTextColor` | `MenuText` | `#CDD6F4` *(or inherits `TextColor`)* | Menu title & item label color |
| `MenuAccent` | `MenuActiveBar` | `#CBA6F7` *(or inherits `AccentColor`)* | Menu active bar & chevron tint |
| `MenuSeparator` | `MenuSeparatorColor` | `rgba(255, 255, 255, 0.06)` *(or inherits `BorderColor`)* | Menu divider line color |

### Menu Color Inheritance Cascade

When a dock theme key (`Background`, `BorderColor`, `IconHoverBg`, `TextColor`, `AccentColor`) is explicitly set in `[Theme]` and the corresponding `Menu*` key is omitted, Snappy Dock automatically cascades the dock color onto the menu so custom themes stay visually cohesive with minimal configuration.

### Built-in Presets in `snappy-settings`

`snappy-settings` ships 10 one-click presets that populate the full `[Theme]` section:
`Mocha`, `Latte`, `Dracula`, `Nord`, `Tokyo Night`, `Rosé Pine`, `Gruvbox`, `Cyberpunk`, `macOS Glass`, and `Stormlight`.

---

## 7. `[IconOverrides]` Section

Map window class names (**case-insensitive**) to any XDG icon theme name or absolute image path (`.svg` or `.png`):

```ini
[IconOverrides]
firefox = firefox-nightly
org.wezfurlong.wezterm = terminal
sauerbraten = /usr/share/pixmaps/sauerbraten.png
```

---

## 8. Pinned Applications (`~/.config/snappy-dock/pinned`)

Pinned applications are stored as one window class name per line:

```txt
org.gnome.Nautilus
firefox
kitty
dev.zed.Zed
```

- Blank lines and `#` comment lines are ignored.
- Duplicate classes (case-insensitive) are ignored, preserving first-seen order.
- Pinned entries appear first on the dock in exact file order; unpinned running apps follow in first-seen order.
- You can manage pins directly from any dock icon's right-click menu (**Pin** / **Unpin**) or reorder/add/remove them visually with drag-and-drop in `snappy-dock --config-gui`.

To discover the exact Wayland class name of a running window:

```sh
hyprctl clients
# or
snappy-dock --once
```

---

## 9. Live Reload, CLI & Unix Control Socket

### Automatic Hot-Reload (`inotify`)

Editing `~/.config/snappy-dock/config.ini` or `~/.config/snappy-dock/pinned` triggers an automatic live reload via `inotify` (including editor atomic `write-temp` + `rename` saves). Changes to mode, curves, sizes, colors, auto-hide, margins, edge position, and pins apply without restarting the process.

### CLI Commands & Environment Variables

```sh
snappy-dock reload     # Live-reload config.ini and pinned via snappy-dock.sock
snappy-dock toggle     # Reveal or hide the dock immediately
snappy-dock status     # Print running summary (exits 0 if running, 1 if stopped)
snappy-dock kill       # Gracefully stop the running instance
snappy-dock restart    # Stop running instance and start a fresh one
snappy-dock --config-gui
```

- `-V` / `--verbose` enables debug logging on `stderr`; `-VV` enables trace logging.
- `SNAPPY_DOCK_VERBOSE=1|2` or `RUST_LOG=...` controls stderr verbosity without CLI flags.

### Unix Socket & `SIGHUP` Protocol

Scripts or compositors can talk to `$XDG_RUNTIME_DIR/snappy-dock.sock` directly over a newline-terminated stream (`status`, `reload`, `toggle`, `kill`):

```sh
printf 'status\n' | socat - UNIX-CONNECT:"$XDG_RUNTIME_DIR/snappy-dock.sock"
```

Sending `SIGHUP` (`kill -HUP <pid>`) also triggers a live configuration & pinned reload cleanly (`systemd` `ExecReload`).
