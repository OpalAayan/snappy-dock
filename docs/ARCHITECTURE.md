# Snappy Dock Architecture

Snappy Dock is structured as a modular Rust workspace (Edition 2024) separating window-manager integration, icon lookup/rasterization, pure-CPU Wayland rendering, and the optional companion GTK4 Settings Studio.

---

## 1. System Overview & Workspace Crates

```mermaid
flowchart LR
    Config["~/.config/snappy-dock/config.ini & pinned"] --> Core["snappy-core (Config, Math, State, Color, IPC)"]
    WM["Hyprland Socket1 & Socket2"] --> WmCrate["snappy-wm (WmBackend + Detached Launcher)"]
    Desktop["XDG .desktop & Icon Themes"] --> Icons["snappy-icons (5-Strategy Resolver + Pixmap LRU)"]

    Core --> Dock["snappy-dock (calloop + SCTK + tiny-skia + wl_shm)"]
    WmCrate --> Dock
    Icons --> Dock

    Dock --> Wayland["Wayland Compositor (wlr-layer-shell & xdg_popup)"]
    Dock --> Systemd["sd_notify & snappy-dock.sock IPC"]

    Settings["snappy-settings (GTK4 GPU Studio)"] --> Core
    Settings --> Icons
    Settings -->|"Writes config & pings reload"| Config
    Settings -->|"Unix Control Socket"| Systemd
```

### Crate Breakdown

| Crate | Purpose | Key Modules |
| --- | --- | --- |
| **`snappy-core`** | Pure-Rust data model, INI parser/serializer, magnification & spring math, color helpers, and Unix control client. Zero UI/Wayland dependencies. | `config/{types,parser,serializer}.rs`, `math.rs`, `state.rs`, `color.rs`, `wm_types.rs`, `ipc.rs` |
| **`snappy-wm`** | Compositor abstraction (`WmBackend` trait), Hyprland IPC & event stream, and async-signal-safe detached app launching. | `lib.rs`, `hyprland/{mod,ipc,events,parse}.rs`, `launcher.rs` |
| **`snappy-icons`** | XDG `.desktop` lookup (5-strategy resolver), `index.theme` hierarchy walker, and `resvg`/`image` PNG-only rasterizer with bounded LRU caching. | `desktop.rs`, `theme.rs`, `cache.rs` |
| **`snappy-dock`** | Pure-CPU Wayland dock daemon: `calloop` event loop, SCTK `wlr-layer-shell` outputs, `wl_shm` + `tiny-skia` renderer, `cosmic-text` text engine, menus, and IPC server. | `main.rs`, `app/*`, `wayland/*`, `layout/*`, `render/*`, `menu/*`, `snappy.rs`, `autohide.rs`, `text.rs`, `watcher.rs`, `ipc.rs`, `systemd.rs` |
| **`snappy-settings`** | Companion GTK4 (`v4_14` GSK GPU) configuration studio, decoupled cleanly from `snappy-dock`. | `window.rs`, `controller.rs`, `model.rs`, `theme.rs`, `presets.rs`, `icons.rs`, `pages/*`, `widgets/*`, `canvas/*` |

---

## 2. Pure-CPU Wayland Rendering Pipeline (`snappy-dock`)

`snappy-dock` renders exclusively on the CPU with **zero GPU/GTK/Cairo/EGL linkage**:

1. **Buffer Management (`wayland/surface.rs`, `wayland/hidpi.rs`):**
   - Each monitor gets its own `LayerSurface` wrapped in a `smithay-client-toolkit` `SlotPool` for double-buffered `wl_shm` (`Format::Argb8888`) sharing.
   - Compositor buffer locks are respected (`wl_buffer.release` / SCTK slot reuse) and explicit `wl_surface.damage_buffer` regions are submitted before commit.
   - Fractional HiDPI uses `wp_fractional_scale_v1` + `wp_viewporter`: physical buffer dimensions scale from compositor fractional scale (`1.2×`, `1.5×`, etc.), while `wp_viewport.set_destination` maps back to exact logical surface dimensions.
2. **Pre-Rasterized Icon Caching (`snappy-icons/src/cache.rs`, `theme.rs`):**
   - Icons are resolved across 5 fallback strategies (`[IconOverrides]`, exact desktop ID, lowercase stem, `StartupWMClass`, and substring/keyword match) plus XDG icon-theme inheritance (`hicolor` and user theme).
   - `IconThemeResolver` parses `index.theme` inheritance chains once per config load, prunes missing subdirectories upfront to avoid repeated `stat()` syscalls, and resets cleanly on theme reload.
   - SVGs (`resvg`) and PNGs (`image` with only PNG enabled) are rasterized **once** at the worst-case magnified physical pixel size (`icon_size * (1 + magnification) * scale`) and stored in bounded LRU caches (`MAX_PATH_CACHE = 256`, `MAX_CLASS_CACHE = 512`, `MAX_NAME_CACHE = 512`).
   - During hover sweeps, no SVG parsing or PNG decoding occurs; `tiny-skia` downscales/draws directly from cached `Pixmap`s with bilinear filtering.
3. **Typography (`text.rs`):**
   - Tooltips, 3-page context menu labels, and custom glyph `LauncherIcon`s are shaped in pure Rust via `cosmic-text` (`FontSystem` + `SwashCache`).
   - `TextEngine` is warmed up asynchronously on a background `snappy-font-init` thread at startup (delivered over a `calloop` channel) so initial Wayland surface mapping and first-hover animations are never stalled by system font enumeration.
   - `SwashCache` resets automatically every `4096` operations (`SWASH_CACHE_RESET_INTERVAL`) so long-running daemon RSS remains bounded.
4. **Premultiplied BGRA Swizzle (`render/dock.rs`, `render/primitives.rs`):**
   - `tiny-skia` renders into premultiplied RGBA buffers; right before committing to `wl_shm`, `swizzle_rgba_to_bgra` swaps R and B channels in-place across the surface buffer so compositors reading little-endian `ARGB8888` receive true premultiplied BGRA.

---

## 3. VSync Animation Loop, Curves & Spring Math

### Zero Idle CPU & Frame Timing

- The dock **never** runs a fixed background tick timer at rest.
- `wl_surface.frame()` callbacks are requested strictly when `SnappyAnimator::is_animating()` or `AutoHideController::is_animating()` reports unsettled motion (exceeding scale/displacement/progress epsilons).
- Once springs converge (`< eps`), frame callbacks stop → **0 wakeups/sec** at idle.
- Frame deltas (`compute_frame_dt` in `wayland/surface.rs`) handle 32-bit compositor millisecond timestamp wraparound, zero/negative deltas, and multi-second suspend/resume jumps by clamping cleanly.

### Falloff Curves & Neighbor Displacement (`snappy-core/src/math.rs`)

Given pointer distance `d` from an item center along the dock axis and influence radius $R = 2.8 \cdot \sigma$ (where $\sigma = \max(40.0,\ \text{cell} \cdot \text{spread} \cdot 0.42)$), normalized distance $u = |d| / R$ for $u \in [0, 1)$ evaluates:

- **Gaussian** ($K = 2.8^2 / 2 = 3.92$): $w(u) = \dfrac{e^{-K u^2} - e^{-K}}{1 - e^{-K}}$ (shifted & normalized so $w(0)=1$ and $w(1)=0$ with no tail pop)
- **Cosine:** $w(u) = \frac{1}{2}\bigl(1 + \cos(\pi u)\bigr)$
- **Cubic (Smoothstep):** $w(u) = 1 - u^2(3 - 2u)$
- **Linear:** $w(u) = 1 - u$

All springs use `CriticallyDampedSpring` (no overshoot oscillation, unconditional stability across variable frame rates and `NaN`/`Inf`/large-`dt` inputs).

### Zero Per-Frame Heap Allocations (`snappy.rs`, `snappy-core/src/math.rs`)

- `MagnificationLayout` (`scales`, `displacements`, `centers`) and `SnappyAnimator` (`scale_springs`, `disp_springs`, `animated_items`, `z_order`) preallocate vectors cleanly.
- Hovering sweeps compute curve targets, integrate springs, compute z-ordered draw indices (larger icons painted last over smaller neighbors), and update hit rectangles without heap allocations.
- Opening a context menu calls `SnappyAnimator::freeze_for_menu`, immediately targeting resting `1.0×` scale and `0.0` displacement so icon targets stay stable while interacting with the menu popup.

---

## 4. Static Layer-Shell Geometry, Input Masks & Auto-Hide

```text
+-------------------------------------------------------------------+  <- Static zwlr_layer_surface_v1
|                        Transparent Headroom                       |     (never resized on hover!)
|        +-----------------------------------------------+          |
|  wing  | [Launcher] [App1] [App2] [App3] [App4] [App5] |   wing   |  <- pill_rect + main_overflow
+--------+-----------------------------------------------+----------+
         |<------------ edge hotspot (4px high) -------->|             <- Clamped to pill_rect
```

1. **Never Resize Layer Surface on Hover:** The `zwlr_layer_surface_v1` buffer is sized once for the worst-case bounding box (`base_cross + headroom` and `base_main + main_overflow`, recomputed only on config reload, item count change, or monitor/scale change).
2. **Dynamic Input Region (`wl_surface.set_input_region`):** Empty wings and headroom are completely click-through. `SnappyAnimator` expands the interactive rectangle slightly (`INPUT_EXPAND_PAD = 2.0 px`) as magnified icons rise, then contracts immediately when the pointer leaves.
3. **In-Buffer Auto-Hide (`autohide.rs`):**
   - Rather than animating compositor margins (which triggers layout thrash and varies across compositors), `AutoHideController` drives a critically-damped spring (`hide_progress: 0.0..=1.0`, smooth time `85 ms`) that slides the rendered dock off-edge **inside** the transparent buffer.
   - When fully hidden (`hide_progress == 1.0`), `wl_shm` clear optimization skips icon drawing and shrinks `set_input_region` to the `4 px` edge hotspot strip (`EDGE_TRIGGER_SIZE = 4`) clamped to `pill_rect` along the main axis.
4. **Dodge Windows:** Evaluated against `DockState::any_window_overlaps(output, active_workspace, global_dock_rect)` on Hyprland window/workspace/fullscreen events (and debounced safety checks while revealed).

---

## 5. Popup Protocol Rules (`wayland/popup.rs`)

Both tooltips and context menus attach via `zwlr_layer_surface_v1.get_popup` with `xdg_positioner` (`8 px` gap from the dock edge, `SlideX | SlideY | FlipX | FlipY` constraint adjustment):

| Popup Type | Grab | Input Region | Behavior |
| --- | --- | --- | --- |
| **Hover Tooltip** (`menu/render.rs`) | **None** (`grab = None`) | **Empty `wl_region`** | 100% click-through; disappears cleanly on pointer leave or click without stealing compositor focus. |
| **3-Page Context Menu** (`menu/state.rs`, `menu/layout.rs`) | **Seat Grab** (`xdg_popup.grab(seat, serial)`) | **Full popup surface** | Clicking outside closes natively via `xdg_popup.popup_done`; supports Main → Instance actions (`Focus`, `Move to workspace`, `Float`, `Fullscreen`, `Close`) → Scrollable Workspaces. |

---

## 6. Event Loop, IPC, Config Watcher & Systemd Hardening

`main.rs` runs everything on a **single-threaded `calloop` epoll loop**:

- **`WaylandSource`:** Compositor events, output hotplug/unplug, seat pointer/keyboard, surface/popup configure, and `wl_surface.frame`.
- **Hyprland `Socket2` (`snappy-wm/src/hyprland/`):** Non-blocking event stream tracking window open/close/move/focus/fullscreen and workspace/monitor transitions, paired with `Socket1` queries and async-signal-safe `fork()` + `setsid()` + `exec` detached process spawning (`snappy-wm/src/launcher.rs`).
- **`ConfigWatcher` (`watcher.rs`):** `inotify` watching the `~/.config/snappy-dock/` parent directory (`IN_CLOSE_WRITE | IN_MOVED_TO | IN_CREATE | IN_DELETE`), debouncing atomic editor saves (`config.ini` vs `pinned`) cleanly.
- **`ControlServer` (`ipc.rs`):** Non-blocking Unix domain socket (`$XDG_RUNTIME_DIR/snappy-dock.sock`, `0o600` permissions) handling `status`, `reload`, `toggle`, and `kill`, probing for live instances, refusing to overwrite non-socket paths, and verifying `(dev, ino)` before unlinking on exit.
- **Signals & Readiness (`main.rs`, `systemd.rs`):**
  - `SIGPIPE` set to `SIG_IGN` so broken IPC clients never crash the daemon.
  - `SIGINT`, `SIGTERM`, and `SIGHUP` handled via an async-signal-safe self-pipe (`O_NONBLOCK` / `FD_CLOEXEC`) registered in `calloop` (`SIGHUP` triggers live reload; `SIGINT`/`SIGTERM` trigger clean teardown).
  - Direct datagram `sd_notify` over `$NOTIFY_SOCKET` (filesystem path or `@abstract` Linux socket) emitting `READY=1`, `RELOADING=1`, and `STOPPING=1`.

---

## 7. Companion Settings Studio (`snappy-settings`)

`crates/snappy-settings` runs in its own OS process so `snappy-dock` never loads GTK or GPU shaders:

- **Shared Domain Logic:** Directly uses `snappy-core` (`DockConfig`, INI load/atomic save, curve/spring math, Unix IPC client) and `snappy-icons` (`DesktopResolver`, `IconThemeResolver`, `IconCache`).
- **GTK4 (`v4_14`) GSK GPU Renderer:** Custom `gtk4::Widget` subclasses render controls and visualizations cleanly via `gtk4::Snapshot` (`M3SliderWidget`, `M3SwitchWidget`, `FixedIconWidget`, `PlacementWidget`, `SnappyLabWidget`, `ThemePreviewWidget`, `PinnedShelfWidget`), streaming `snappy-icons` pixmaps straight into premultiplied `gdk::MemoryTexture`s.
- **0% Idle CPU:** Tick callbacks run only during active spring or drag animations; edits trigger a 150 ms debounced atomic write + `ControlCommand::Reload` ping when **Live Apply** is enabled.
