//! Pure static dock layout and hit-testing.
//!
//! Computes surface dimensions, background pill geometry, per-item icon rects,
//! and running-instance dot marks matching the behavioral geometry of
//! `Theme.qml`, `Dock.qml`, `DockItem.qml`, and `DotIndicator.qml`.

use snappy_core::config::{Alignment, DockConfig, DockMode, LauncherPos, Position};
use snappy_core::math::{CurveParams, snappy_headroom, snappy_main_overflow};
use snappy_core::state::{DockItem, DockState, Rect};

/// Outer padding inside the dock background pill (logical px).
pub const DOCK_PADDING: i32 = 6;
/// Padding around each icon inside its hover/background box (logical px).
pub const ITEM_PADDING: i32 = 5;
/// Gap between the icon box and the running-indicator band (logical px).
pub const INDICATOR_GAP: i32 = 4;
/// Diameter/thickness of a standard running-instance dot (logical px).
pub const DOT_SIZE: i32 = 4;
/// Extended length of an active-window dot pill (logical px).
pub const DOT_ACTIVE_WIDTH: i32 = 14;
/// Spacing between dots in horizontal (`Bottom` / `Top`) docks (logical px).
pub const DOT_SPACING: i32 = 3;
/// Size of the 3rd overflow dot when 3+ instances are running (logical px).
pub const DOT_OVERFLOW_SIZE: i32 = 3;
/// Spacing between dots in vertical (`Left` / `Right`) docks (logical px).
pub const SIDE_DOT_SPACING: i32 = 2;
/// Extra inset applied to `Start`/`End` alignment in `full_width` mode (logical px).
pub const ALIGN_EXTRA_PAD: i32 = 16;
/// Thickness of the edge hover trigger hotspot when auto-hidden (logical px).
pub const EDGE_TRIGGER_SIZE: i32 = 4;

/// Gap from the icon box edge to the horizontal dot row (`DockItem.qml` `topMargin: 3`).
const HORIZ_DOT_OFFSET: i32 = 3;

/// A visible dock item, either the launcher button or a grouped application entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayItem {
    Launcher,
    App(DockItem),
}

/// Builds the ordered list of visible dock items for the current config and state.
pub fn build_display_items(cfg: &DockConfig, state: &DockState) -> Vec<DisplayItem> {
    let app_items = state.dock_items();
    let extra = usize::from(cfg.launcher_pos != LauncherPos::None);
    let mut items = Vec::with_capacity(app_items.len() + extra);

    if cfg.launcher_pos == LauncherPos::Start {
        items.push(DisplayItem::Launcher);
    }
    for app in app_items {
        items.push(DisplayItem::App(app));
    }
    if cfg.launcher_pos == LauncherPos::End {
        items.push(DisplayItem::Launcher);
    }

    items
}

/// Classification of a hit-tested dock item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    Launcher,
    App,
}

/// Result of hit-testing a logical pointer coordinate against a [`DockLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitResult {
    pub item_index: usize,
    pub kind: HitKind,
}

/// Floating-point axis-aligned rectangle in logical coordinates for sub-pixel marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FRect {
    /// Creates a new floating-point rectangle.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

/// Geometry and styling flags for a single running-instance indicator dot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DotMark {
    pub rect: FRect,
    pub is_active: bool,
    pub is_overflow: bool,
}

/// Computed layout for a single item in the dock.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemLayout {
    pub item: DisplayItem,
    pub cell_rect: Rect,
    pub icon_bg_rect: Rect,
    pub icon_rect: Rect,
    pub dots: Vec<DotMark>,
}

/// Builds [`CurveParams`] from [`DockConfig`] (`magnification = 0.0` in `Static` mode).
pub fn curve_params_for_config(cfg: &DockConfig) -> CurveParams {
    let cell_extent = (cfg.icon_size as f64) + (ITEM_PADDING * 2) as f64;
    let magnification = if cfg.mode == DockMode::Snappy {
        cfg.magnification.clamp(0.0, 2.0)
    } else {
        0.0
    };
    CurveParams {
        curve: cfg.curve,
        cell_extent,
        spacing: cfg.icon_spacing as f64,
        magnification,
        spread: cfg.spread,
        rise_spacing: cfg.rise_spacing,
    }
}

/// Complete layout for a dock surface (static or resting Snappy bounding box).
#[derive(Debug, Clone, PartialEq)]
pub struct DockLayout {
    pub surface_width: u32,
    pub surface_height: u32,
    pub pill_rect: Rect,
    pub cross_axis_thickness: u32,
    pub content_origin: (i32, i32),
    pub content_size: (i32, i32),
    pub headroom: i32,
    pub main_overflow: i32,
    /// Primary-edge gap folded inside the buffer when AutoHide is enabled (logical px).
    pub edge_padding: i32,
    pub items: Vec<ItemLayout>,
}

impl DockLayout {
    /// Computes the resting dock layout and static worst-case bounding box from configuration,
    /// display items, and optional compositor-configured surface size `(width, height)`.
    pub fn compute(
        cfg: &DockConfig,
        items: Vec<DisplayItem>,
        configured_size: Option<(u32, u32)>,
    ) -> Self {
        let vertical = cfg.position.is_vertical();
        let icon_size = cfg.icon_size as i32;
        let item_extent = icon_size + ITEM_PADDING * 2;
        let (cell_w, cell_h) = if vertical {
            (item_extent + DOT_SIZE + INDICATOR_GAP, item_extent)
        } else {
            (item_extent, item_extent + DOT_SIZE + INDICATOR_GAP)
        };
        let cross_axis_thickness = (if vertical { cell_w } else { cell_h } + DOCK_PADDING * 2) as u32;

        if items.is_empty() {
            let (surface_width, surface_height) = if cfg.full_width {
                match configured_size {
                    Some((cw, ch)) => (cw.max(1), ch.max(1)),
                    None => (1, 1),
                }
            } else {
                (1, 1)
            };
            return Self {
                surface_width,
                surface_height,
                pill_rect: Rect::new(0, 0, 0, 0),
                cross_axis_thickness,
                content_origin: (0, 0),
                content_size: (0, 0),
                headroom: 0,
                main_overflow: 0,
                edge_padding: 0,
                items: Vec::new(),
            };
        }

        let n = items.len() as i32;
        let sp = cfg.icon_spacing as i32;
        let content_w = if vertical {
            cell_w
        } else {
            n * cell_w + (n - 1) * sp
        };
        let content_h = if vertical {
            n * cell_h + (n - 1) * sp
        } else {
            cell_h
        };
        let base_w = content_w + DOCK_PADDING * 2;
        let base_h = content_h + DOCK_PADDING * 2;

        let snappy_active = cfg.mode == DockMode::Snappy && cfg.magnification > 0.0;
        let headroom = if snappy_active {
            snappy_headroom(cfg.icon_size as f64, ITEM_PADDING as f64, cfg.magnification) as i32
        } else {
            0
        };
        let main_overflow = if snappy_active && !cfg.full_width {
            let params = curve_params_for_config(cfg);
            snappy_main_overflow(items.len(), &params) as i32
        } else {
            0
        };
        let edge_padding = if cfg.autohide_mode.is_enabled() {
            let raw = match cfg.position {
                Position::Bottom => cfg.margins.bottom,
                Position::Top => cfg.margins.top,
                Position::Left => cfg.margins.left,
                Position::Right => cfg.margins.right,
            };
            i32::try_from(raw).unwrap_or(i32::MAX)
        } else {
            0
        };

        let (surface_width, surface_height, pill_rect) = if vertical {
            let sw = (base_w + headroom + edge_padding).max(1) as u32;
            let sh = if cfg.full_width {
                configured_size
                    .map(|(_, ch)| ch)
                    .unwrap_or(base_h as u32)
                    .max(base_h as u32)
            } else {
                (base_h + main_overflow).max(1) as u32
            };
            let pill_x = if cfg.position == Position::Right {
                headroom
            } else {
                edge_padding
            };
            let pill_y = if cfg.full_width {
                0
            } else {
                (sh as i32 - base_h) / 2
            };
            let pill_h = if cfg.full_width { sh as i32 } else { base_h };
            (sw, sh, Rect::new(pill_x, pill_y, base_w, pill_h))
        } else {
            let sw = if cfg.full_width {
                configured_size
                    .map(|(cw, _)| cw)
                    .unwrap_or(base_w as u32)
                    .max(base_w as u32)
            } else {
                (base_w + main_overflow).max(1) as u32
            };
            let sh = (base_h + headroom + edge_padding).max(1) as u32;
            let pill_x = if cfg.full_width {
                0
            } else {
                (sw as i32 - base_w) / 2
            };
            let pill_y = if cfg.position == Position::Bottom {
                headroom
            } else {
                edge_padding
            };
            let pill_w = if cfg.full_width { sw as i32 } else { base_w };
            (sw, sh, Rect::new(pill_x, pill_y, pill_w, base_h))
        };

        let (content_x, content_y) = compute_content_origin(
            cfg,
            pill_rect,
            surface_width as i32,
            surface_height as i32,
            content_w,
            content_h,
        );

        let mut laid_out = Vec::with_capacity(items.len());
        for (idx, item) in items.into_iter().enumerate() {
            let i = idx as i32;
            let cell_rect = if vertical {
                Rect::new(content_x, content_y + i * (cell_h + sp), cell_w, cell_h)
            } else {
                Rect::new(content_x + i * (cell_w + sp), content_y, cell_w, cell_h)
            };

            let icon_bg_rect = compute_icon_bg_rect(cfg.position, cell_rect, item_extent);
            let icon_rect = Rect::new(
                icon_bg_rect.x + ITEM_PADDING,
                icon_bg_rect.y + ITEM_PADDING,
                icon_size,
                icon_size,
            );
            let dots = match &item {
                DisplayItem::Launcher => Vec::new(),
                DisplayItem::App(app) => {
                    compute_dots(cfg.position, cell_rect, icon_bg_rect, app)
                }
            };

            laid_out.push(ItemLayout {
                item,
                cell_rect,
                icon_bg_rect,
                icon_rect,
                dots,
            });
        }

        Self {
            surface_width,
            surface_height,
            pill_rect,
            cross_axis_thickness,
            content_origin: (content_x, content_y),
            content_size: (content_w, content_h),
            headroom,
            main_overflow,
            edge_padding,
            items: laid_out,
        }
    }

    /// Surface-local `EDGE_TRIGGER_SIZE`-thick hotspot strip along the anchored screen edge.
    pub fn edge_hotspot_rect(&self, position: Position) -> Rect {
        let sw = self.surface_width as i32;
        let sh = self.surface_height as i32;
        match position {
            Position::Bottom => {
                let h = EDGE_TRIGGER_SIZE.min(sh);
                Rect::new(0, (sh - h).max(0), sw, h)
            }
            Position::Top => Rect::new(0, 0, sw, EDGE_TRIGGER_SIZE.min(sh)),
            Position::Left => Rect::new(0, 0, EDGE_TRIGGER_SIZE.min(sw), sh),
            Position::Right => {
                let w = EDGE_TRIGGER_SIZE.min(sw);
                Rect::new((sw - w).max(0), 0, w, sh)
            }
        }
    }

    /// Hit-tests a logical pointer coordinate `(logical_x, logical_y)` against item cells.
    pub fn hit_test(&self, logical_x: f64, logical_y: f64) -> Option<HitResult> {
        if !logical_x.is_finite() || !logical_y.is_finite() {
            return None;
        }

        for (item_index, item_layout) in self.items.iter().enumerate() {
            let r = item_layout.cell_rect;
            if r.width <= 0 || r.height <= 0 {
                continue;
            }
            let x0 = r.x as f64;
            let y0 = r.y as f64;
            let x1 = (r.x + r.width) as f64;
            let y1 = (r.y + r.height) as f64;
            if logical_x >= x0 && logical_x < x1 && logical_y >= y0 && logical_y < y1 {
                let kind = match item_layout.item {
                    DisplayItem::Launcher => HitKind::Launcher,
                    DisplayItem::App(_) => HitKind::App,
                };
                return Some(HitResult { item_index, kind });
            }
        }

        None
    }
}

/// Computes the resting dock pill bounding box in compositor global logical coordinates
/// for the given monitor `mon_rect` (without AutoHide slide displacement or hover headroom).
pub fn compute_global_dock_rect(cfg: &DockConfig, layout: &DockLayout, mon_rect: Rect) -> Rect {
    let margin_left = i32::try_from(cfg.margins.left).unwrap_or(i32::MAX);
    let margin_right = i32::try_from(cfg.margins.right).unwrap_or(i32::MAX);
    let margin_top = i32::try_from(cfg.margins.top).unwrap_or(i32::MAX);
    let margin_bottom = i32::try_from(cfg.margins.bottom).unwrap_or(i32::MAX);

    if cfg.position.is_vertical() {
        let pill_w = layout.pill_rect.width;
        let pill_x = match cfg.position {
            Position::Left => mon_rect.x + margin_left,
            Position::Right => mon_rect.x + mon_rect.width - margin_right - pill_w,
            _ => unreachable!(),
        };
        let (pill_y, pill_h) = if cfg.full_width {
            (
                mon_rect.y + margin_top,
                (mon_rect.height - margin_top - margin_bottom).max(1),
            )
        } else {
            let h = layout.pill_rect.height;
            let y = match cfg.alignment {
                Alignment::Start => mon_rect.y + margin_top + layout.pill_rect.y,
                Alignment::End => {
                    mon_rect.y + mon_rect.height
                        - margin_bottom
                        - (layout.surface_height as i32 - layout.pill_rect.y)
                }
                Alignment::Center => mon_rect.y + (mon_rect.height - h) / 2,
            };
            (y, h)
        };
        Rect::new(pill_x, pill_y, pill_w, pill_h)
    } else {
        let pill_h = layout.pill_rect.height;
        let pill_y = match cfg.position {
            Position::Top => mon_rect.y + margin_top,
            Position::Bottom => mon_rect.y + mon_rect.height - margin_bottom - pill_h,
            _ => unreachable!(),
        };
        let (pill_x, pill_w) = if cfg.full_width {
            (
                mon_rect.x + margin_left,
                (mon_rect.width - margin_left - margin_right).max(1),
            )
        } else {
            let w = layout.pill_rect.width;
            let x = match cfg.alignment {
                Alignment::Start => mon_rect.x + margin_left + layout.pill_rect.x,
                Alignment::End => {
                    mon_rect.x + mon_rect.width
                        - margin_right
                        - (layout.surface_width as i32 - layout.pill_rect.x)
                }
                Alignment::Center => mon_rect.x + (mon_rect.width - w) / 2,
            };
            (x, w)
        };
        Rect::new(pill_x, pill_y, pill_w, pill_h)
    }
}

fn compute_content_origin(
    cfg: &DockConfig,
    pill_rect: Rect,
    surface_w: i32,
    surface_h: i32,
    content_w: i32,
    content_h: i32,
) -> (i32, i32) {
    if cfg.position.is_vertical() {
        let content_x = pill_rect.x + DOCK_PADDING;
        let raw_y = if cfg.full_width {
            match cfg.alignment {
                Alignment::Start => (cfg.margins.top as i32) + DOCK_PADDING + ALIGN_EXTRA_PAD,
                Alignment::End => {
                    surface_h - content_h - (cfg.margins.bottom as i32) - DOCK_PADDING - ALIGN_EXTRA_PAD
                }
                Alignment::Center => (surface_h - content_h) / 2,
            }
        } else {
            pill_rect.y + DOCK_PADDING
        };
        let max_y = (surface_h - content_h).max(0);
        (content_x, raw_y.clamp(0, max_y))
    } else {
        let content_y = pill_rect.y + DOCK_PADDING;
        let raw_x = if cfg.full_width {
            match cfg.alignment {
                Alignment::Start => (cfg.margins.left as i32) + DOCK_PADDING + ALIGN_EXTRA_PAD,
                Alignment::End => {
                    surface_w - content_w - (cfg.margins.right as i32) - DOCK_PADDING - ALIGN_EXTRA_PAD
                }
                Alignment::Center => (surface_w - content_w) / 2,
            }
        } else {
            pill_rect.x + DOCK_PADDING
        };
        let max_x = (surface_w - content_w).max(0);
        (raw_x.clamp(0, max_x), content_y)
    }
}

fn compute_icon_bg_rect(position: Position, cell_rect: Rect, item_extent: i32) -> Rect {
    match position {
        Position::Bottom => Rect::new(
            cell_rect.x + (cell_rect.width - item_extent) / 2,
            cell_rect.y,
            item_extent,
            item_extent,
        ),
        Position::Top => Rect::new(
            cell_rect.x + (cell_rect.width - item_extent) / 2,
            cell_rect.y + DOT_SIZE + INDICATOR_GAP,
            item_extent,
            item_extent,
        ),
        Position::Left => Rect::new(
            cell_rect.x + DOT_SIZE + INDICATOR_GAP,
            cell_rect.y + (cell_rect.height - item_extent) / 2,
            item_extent,
            item_extent,
        ),
        Position::Right => Rect::new(
            cell_rect.x,
            cell_rect.y + (cell_rect.height - item_extent) / 2,
            item_extent,
            item_extent,
        ),
    }
}

fn compute_dots(
    position: Position,
    cell_rect: Rect,
    icon_bg_rect: Rect,
    app: &DockItem,
) -> Vec<DotMark> {
    let count = app.instance_count();
    let visible_dots = match count {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 3,
    };
    if visible_dots == 0 {
        return Vec::new();
    }

    let mut dots = Vec::with_capacity(visible_dots);
    if position.is_vertical() {
        let band_x = match position {
            Position::Left => (icon_bg_rect.x - INDICATOR_GAP - DOT_SIZE) as f32,
            Position::Right => (icon_bg_rect.x + icon_bg_rect.width + INDICATOR_GAP) as f32,
            Position::Top | Position::Bottom => cell_rect.x as f32,
        };

        let mut dims = [(0.0_f32, 0.0_f32, false); 3];
        let mut total_h = 0.0_f32;
        for (i, slot) in dims.iter_mut().take(visible_dots).enumerate() {
            let is_overflow = count >= 3 && i == 2;
            let w = if is_overflow {
                DOT_OVERFLOW_SIZE as f32
            } else {
                DOT_SIZE as f32
            };
            let h = if is_overflow {
                DOT_OVERFLOW_SIZE as f32
            } else if app.is_active {
                DOT_ACTIVE_WIDTH as f32
            } else {
                DOT_SIZE as f32
            };
            *slot = (w, h, is_overflow);
            total_h += h;
        }
        total_h += (visible_dots.saturating_sub(1) as f32) * (SIDE_DOT_SPACING as f32);

        let mut cur_y = cell_rect.y as f32 + (cell_rect.height as f32 - total_h) * 0.5;
        for &(w, h, is_overflow) in dims.iter().take(visible_dots) {
            let x = band_x + (DOT_SIZE as f32 - w) * 0.5;
            dots.push(DotMark {
                rect: FRect::new(x, cur_y, w, h),
                is_active: app.is_active && !is_overflow,
                is_overflow,
            });
            cur_y += h + SIDE_DOT_SPACING as f32;
        }
    } else {
        let band_y = match position {
            Position::Bottom => (icon_bg_rect.y + icon_bg_rect.height + HORIZ_DOT_OFFSET) as f32,
            Position::Top => (icon_bg_rect.y - HORIZ_DOT_OFFSET - DOT_SIZE) as f32,
            Position::Left | Position::Right => cell_rect.y as f32,
        };

        let mut dims = [(0.0_f32, 0.0_f32, false); 3];
        let mut total_w = 0.0_f32;
        for (i, slot) in dims.iter_mut().take(visible_dots).enumerate() {
            let is_overflow = count >= 3 && i == 2;
            let w = if is_overflow {
                DOT_OVERFLOW_SIZE as f32
            } else if app.is_active {
                DOT_ACTIVE_WIDTH as f32
            } else {
                DOT_SIZE as f32
            };
            let h = if is_overflow {
                DOT_OVERFLOW_SIZE as f32
            } else {
                DOT_SIZE as f32
            };
            *slot = (w, h, is_overflow);
            total_w += w;
        }
        total_w += (visible_dots.saturating_sub(1) as f32) * (DOT_SPACING as f32);

        let mut cur_x = cell_rect.x as f32 + (cell_rect.width as f32 - total_w) * 0.5;
        for &(w, h, is_overflow) in dims.iter().take(visible_dots) {
            let y = band_y + (DOT_SIZE as f32 - h) * 0.5;
            dots.push(DotMark {
                rect: FRect::new(cur_x, y, w, h),
                is_active: app.is_active && !is_overflow,
                is_overflow,
            });
            cur_x += w + DOT_SPACING as f32;
        }
    }

    dots
}

#[cfg(test)]
mod tests {
    use super::*;
    use snappy_core::state::WindowInfo;

    fn make_window(id: &str, class_name: &str, active: bool) -> WindowInfo {
        WindowInfo {
            id: id.to_string(),
            class_name: class_name.to_string(),
            title: class_name.to_string(),
            icon: class_name.to_string(),
            x: 0,
            y: 0,
            w: 800,
            h: 600,
            monitor: "DP-1".to_string(),
            workspace_id: 1,
            mapped: true,
            hidden: false,
            floating: false,
            fullscreen: false,
            active,
        }
    }

    fn make_app(class_name: &str, instance_count: usize, is_active: bool) -> DockItem {
        let instances = (0..instance_count)
            .map(|i| make_window(&format!("0x{i}"), class_name, is_active && i == 0))
            .collect();
        DockItem {
            class_name: class_name.to_string(),
            icon: class_name.to_string(),
            title: class_name.to_string(),
            primary_window_id: (instance_count > 0).then(|| "0x0".to_string()),
            is_pinned: true,
            is_active,
            instances,
        }
    }

    #[test]
    fn build_display_items_respects_launcher_pos() {
        let mut state = DockState::new();
        state.pin("kitty", None);
        state.pin("firefox", None);

        let mut cfg = DockConfig {
            launcher_pos: LauncherPos::Start,
            ..DockConfig::default()
        };
        let start_items = build_display_items(&cfg, &state);
        assert_eq!(start_items.len(), 3);
        assert_eq!(start_items[0], DisplayItem::Launcher);
        assert!(matches!(&start_items[1], DisplayItem::App(a) if a.class_name == "kitty"));
        assert!(matches!(&start_items[2], DisplayItem::App(a) if a.class_name == "firefox"));

        cfg.launcher_pos = LauncherPos::End;
        let end_items = build_display_items(&cfg, &state);
        assert_eq!(end_items.len(), 3);
        assert!(matches!(&end_items[0], DisplayItem::App(a) if a.class_name == "kitty"));
        assert!(matches!(&end_items[1], DisplayItem::App(a) if a.class_name == "firefox"));
        assert_eq!(end_items[2], DisplayItem::Launcher);

        cfg.launcher_pos = LauncherPos::None;
        let none_items = build_display_items(&cfg, &state);
        assert_eq!(none_items.len(), 2);
        assert!(none_items.iter().all(|i| matches!(i, DisplayItem::App(_))));
    }

    #[test]
    fn empty_items_layout_non_full_width_and_full_width() {
        let mut cfg = DockConfig {
            icon_size: 48,
            ..DockConfig::default()
        };

        let layout = DockLayout::compute(&cfg, Vec::new(), None);
        assert_eq!(layout.surface_width, 1);
        assert_eq!(layout.surface_height, 1);
        assert_eq!(layout.pill_rect, Rect::new(0, 0, 0, 0));
        // item_extent = 48 + 10 = 58; cell_h = 58 + 4 + 4 = 66; + 12 = 78
        assert_eq!(layout.cross_axis_thickness, 78);
        assert!(layout.items.is_empty());

        cfg.full_width = true;
        let fw_layout = DockLayout::compute(&cfg, Vec::new(), Some((1920, 78)));
        assert_eq!(fw_layout.surface_width, 1920);
        assert_eq!(fw_layout.surface_height, 78);
        assert_eq!(fw_layout.pill_rect, Rect::new(0, 0, 0, 0));
        assert_eq!(fw_layout.cross_axis_thickness, 78);
    }

    #[test]
    fn horizontal_bottom_and_top_cell_geometry() {
        let mut cfg = DockConfig {
            icon_size: 48,
            ..DockConfig::default()
        };
        cfg.icon_spacing = 2;
        cfg.position = Position::Bottom;

        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", 1, true)),
        ];
        let bottom = DockLayout::compute(&cfg, items.clone(), None);
        // cell_w = 58, cell_h = 66; n=2 -> content_w = 58*2 + 2 = 118, base_w = 130, base_h = 78
        assert_eq!(bottom.surface_width, 130);
        assert_eq!(bottom.surface_height, 78);
        assert_eq!(bottom.pill_rect, Rect::new(0, 0, 130, 78));
        assert_eq!(bottom.cross_axis_thickness, 78);
        assert_eq!(bottom.items[0].cell_rect, Rect::new(6, 6, 58, 66));
        assert_eq!(bottom.items[0].icon_bg_rect, Rect::new(6, 6, 58, 58));
        assert_eq!(bottom.items[0].icon_rect, Rect::new(11, 11, 48, 48));
        assert!(bottom.items[0].dots.is_empty());

        assert_eq!(bottom.items[1].cell_rect, Rect::new(66, 6, 58, 66));
        assert_eq!(bottom.items[1].icon_bg_rect, Rect::new(66, 6, 58, 58));
        assert_eq!(bottom.items[1].icon_rect, Rect::new(71, 11, 48, 48));
        assert_eq!(bottom.items[1].dots.len(), 1);
        let d = &bottom.items[1].dots[0];
        assert!(d.is_active);
        assert!(!d.is_overflow);
        // Active dot width 14 centered in 58 at x=66 -> 66 + (58 - 14)/2 = 88
        // y = 6 + 58 + 3 = 67
        assert_eq!(d.rect, FRect::new(88.0, 67.0, 14.0, 4.0));

        cfg.position = Position::Top;
        let top = DockLayout::compute(&cfg, items, None);
        assert_eq!(top.items[1].cell_rect, Rect::new(66, 6, 58, 66));
        // icon_bg pushed down by DOT_SIZE + INDICATOR_GAP = 8 -> y = 14
        assert_eq!(top.items[1].icon_bg_rect, Rect::new(66, 14, 58, 58));
        assert_eq!(top.items[1].icon_rect, Rect::new(71, 19, 48, 48));
        // Dot row above icon_bg: y = 14 - 3 - 4 = 7
        assert_eq!(top.items[1].dots[0].rect, FRect::new(88.0, 7.0, 14.0, 4.0));
    }

    #[test]
    fn vertical_left_and_right_cell_geometry() {
        let mut cfg = DockConfig {
            icon_size: 48,
            ..DockConfig::default()
        };
        cfg.icon_spacing = 4;

        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("firefox", 2, false)),
        ];

        cfg.position = Position::Left;
        let left = DockLayout::compute(&cfg, items.clone(), None);
        // cell_w = 58 + 8 = 66, cell_h = 58
        // content_h = 58*2 + 4 = 120, base_w = 78, base_h = 132
        assert_eq!(left.surface_width, 78);
        assert_eq!(left.surface_height, 132);
        assert_eq!(left.cross_axis_thickness, 78);
        assert_eq!(left.items[1].cell_rect, Rect::new(6, 68, 66, 58));
        assert_eq!(left.items[1].icon_bg_rect, Rect::new(14, 68, 58, 58));
        assert_eq!(left.items[1].icon_rect, Rect::new(19, 73, 48, 48));
        assert_eq!(left.items[1].dots.len(), 2);
        // Vertical stack: 2 inactive dots (4x4 each) + spacing 2 = total_h 10, centered in 58 at y=68 -> 68 + 24 = 92
        // band_x = 14 - 4 - 4 = 6
        assert_eq!(left.items[1].dots[0].rect, FRect::new(6.0, 92.0, 4.0, 4.0));
        assert_eq!(left.items[1].dots[1].rect, FRect::new(6.0, 98.0, 4.0, 4.0));

        cfg.position = Position::Right;
        let right = DockLayout::compute(&cfg, items, None);
        assert_eq!(right.items[1].icon_bg_rect, Rect::new(6, 68, 58, 58));
        // band_x = 6 + 58 + 4 = 68
        assert_eq!(right.items[1].dots[0].rect, FRect::new(68.0, 92.0, 4.0, 4.0));
        assert_eq!(right.items[1].dots[1].rect, FRect::new(68.0, 98.0, 4.0, 4.0));
    }

    #[test]
    fn dots_count_and_overflow_for_zero_one_two_three_plus() {
        let cfg = DockConfig::default();
        let items = vec![
            DisplayItem::App(make_app("pinned_idle", 0, false)),
            DisplayItem::App(make_app("one", 1, false)),
            DisplayItem::App(make_app("two", 2, true)),
            DisplayItem::App(make_app("many", 5, true)),
        ];
        let layout = DockLayout::compute(&cfg, items, None);

        assert_eq!(layout.items[0].dots.len(), 0);

        assert_eq!(layout.items[1].dots.len(), 1);
        assert!(!layout.items[1].dots[0].is_active);
        assert!(!layout.items[1].dots[0].is_overflow);
        assert_eq!(layout.items[1].dots[0].rect.w, 4.0);
        assert_eq!(layout.items[1].dots[0].rect.h, 4.0);

        assert_eq!(layout.items[2].dots.len(), 2);
        assert!(layout.items[2].dots[0].is_active);
        assert!(layout.items[2].dots[1].is_active);
        assert_eq!(layout.items[2].dots[0].rect.w, 14.0);
        assert_eq!(layout.items[2].dots[1].rect.w, 14.0);

        assert_eq!(layout.items[3].dots.len(), 3);
        assert!(layout.items[3].dots[0].is_active);
        assert!(!layout.items[3].dots[0].is_overflow);
        assert_eq!(layout.items[3].dots[0].rect.w, 14.0);
        assert!(layout.items[3].dots[1].is_active);
        assert!(!layout.items[3].dots[1].is_overflow);
        assert_eq!(layout.items[3].dots[1].rect.w, 14.0);
        assert!(!layout.items[3].dots[2].is_active);
        assert!(layout.items[3].dots[2].is_overflow);
        assert_eq!(layout.items[3].dots[2].rect.w, 3.0);
        assert_eq!(layout.items[3].dots[2].rect.h, 3.0);
    }

    #[test]
    fn full_width_alignments_horizontal_and_vertical() {
        let items = vec![DisplayItem::Launcher, DisplayItem::App(make_app("kitty", 1, false))];

        // Horizontal Start / Center / End
        let mut cfg = DockConfig {
            full_width: true,
            ..DockConfig::default()
        };
        cfg.margins.left = 10;
        cfg.margins.right = 12;

        cfg.alignment = Alignment::Start;
        let h_start = DockLayout::compute(&cfg, items.clone(), Some((1000, 78)));
        assert_eq!(h_start.surface_width, 1000);
        assert_eq!(h_start.pill_rect, Rect::new(0, 0, 1000, 78));
        // 10 + 6 + 16 = 32
        assert_eq!(h_start.items[0].cell_rect.x, 32);

        cfg.alignment = Alignment::Center;
        let h_center = DockLayout::compute(&cfg, items.clone(), Some((1000, 78)));
        // content_w = 58*2 + 2 = 118 -> (1000 - 118) / 2 = 441
        assert_eq!(h_center.items[0].cell_rect.x, 441);

        cfg.alignment = Alignment::End;
        let h_end = DockLayout::compute(&cfg, items.clone(), Some((1000, 78)));
        // 1000 - 118 - 12 - 6 - 16 = 848
        assert_eq!(h_end.items[0].cell_rect.x, 848);

        // Vertical Start / End
        cfg.position = Position::Left;
        cfg.margins.top = 8;
        cfg.margins.bottom = 14;

        cfg.alignment = Alignment::Start;
        let v_start = DockLayout::compute(&cfg, items.clone(), Some((78, 800)));
        assert_eq!(v_start.surface_height, 800);
        assert_eq!(v_start.pill_rect, Rect::new(0, 0, 78, 800));
        // 8 + 6 + 16 = 30
        assert_eq!(v_start.items[0].cell_rect.y, 30);

        cfg.alignment = Alignment::End;
        let v_end = DockLayout::compute(&cfg, items, Some((78, 800)));
        // content_h = 58*2 + 2 = 118 -> 800 - 118 - 14 - 6 - 16 = 646
        assert_eq!(v_end.items[0].cell_rect.y, 646);
    }

    #[test]
    fn full_width_narrow_configured_size_clamps_without_negative_origin() {
        let mut cfg = DockConfig {
            full_width: true,
            ..DockConfig::default()
        };
        cfg.alignment = Alignment::End;
        cfg.margins.right = 100;
        let items = vec![DisplayItem::Launcher];
        let layout = DockLayout::compute(&cfg, items, Some((40, 78)));
        // surface_width expands to at least base_w (70), content_w = 58, max_x = 12
        assert_eq!(layout.surface_width, 70);
        assert!(layout.items[0].cell_rect.x >= 0);
        assert!(layout.items[0].cell_rect.x + layout.items[0].cell_rect.width <= 70);
    }

    #[test]
    fn hit_test_checks_cell_bounds_and_distinguishes_kinds() {
        let cfg = DockConfig::default();
        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", 1, true)),
        ];
        let layout = DockLayout::compute(&cfg, items, None);
        // Item 0: [6..64, 6..72], gap: [64..66], Item 1: [66..124, 6..72]
        assert_eq!(
            layout.hit_test(6.0, 6.0),
            Some(HitResult {
                item_index: 0,
                kind: HitKind::Launcher
            })
        );
        assert_eq!(
            layout.hit_test(63.9, 71.9),
            Some(HitResult {
                item_index: 0,
                kind: HitKind::Launcher
            })
        );
        assert_eq!(layout.hit_test(64.0, 20.0), None);
        assert_eq!(layout.hit_test(65.5, 20.0), None);
        assert_eq!(
            layout.hit_test(66.0, 68.0),
            Some(HitResult {
                item_index: 1,
                kind: HitKind::App
            })
        );
        assert_eq!(layout.hit_test(5.9, 20.0), None);
        assert_eq!(layout.hit_test(f64::NAN, 20.0), None);
    }

    #[test]
    fn snappy_headroom_and_overflow_anchor_correctly_across_all_edges() {
        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", 1, true)),
            DisplayItem::App(make_app("firefox", 1, false)),
        ];

        let mut cfg = DockConfig {
            mode: DockMode::Snappy,
            icon_size: 48,
            icon_spacing: 2,
            magnification: 0.78,
            spread: 3,
            rise_spacing: 0.8,
            position: Position::Bottom,
            full_width: false,
            ..DockConfig::default()
        };

        let bottom = DockLayout::compute(&cfg, items.clone(), None);
        assert!(bottom.headroom > 0);
        assert!(bottom.main_overflow > 0);
        // Resting cross_axis_thickness excludes headroom!
        assert_eq!(bottom.cross_axis_thickness, 78);
        assert_eq!(bottom.surface_height, 78 + bottom.headroom as u32);
        assert_eq!(bottom.pill_rect.y, bottom.headroom);
        assert_eq!(bottom.pill_rect.height, 78);
        assert_eq!(
            bottom.pill_rect.x,
            (bottom.surface_width as i32 - bottom.pill_rect.width) / 2
        );
        assert_eq!(bottom.content_origin.1, bottom.pill_rect.y + DOCK_PADDING);

        cfg.position = Position::Top;
        let top = DockLayout::compute(&cfg, items.clone(), None);
        assert_eq!(top.pill_rect.y, 0);
        assert_eq!(top.surface_height, 78 + top.headroom as u32);
        assert_eq!(top.cross_axis_thickness, 78);

        cfg.position = Position::Left;
        let left = DockLayout::compute(&cfg, items.clone(), None);
        assert_eq!(left.pill_rect.x, 0);
        assert_eq!(left.surface_width, 78 + left.headroom as u32);
        assert_eq!(left.cross_axis_thickness, 78);
        assert_eq!(
            left.pill_rect.y,
            (left.surface_height as i32 - left.pill_rect.height) / 2
        );

        cfg.position = Position::Right;
        let right = DockLayout::compute(&cfg, items.clone(), None);
        assert_eq!(right.pill_rect.x, right.headroom);
        assert_eq!(right.surface_width, 78 + right.headroom as u32);

        // FullWidth omits main_overflow and stretches pill across configured width
        cfg.position = Position::Bottom;
        cfg.full_width = true;
        let fw = DockLayout::compute(&cfg, items, Some((1920, 78 + bottom.headroom as u32)));
        assert_eq!(fw.main_overflow, 0);
        assert_eq!(fw.surface_width, 1920);
        assert_eq!(fw.surface_height, 78 + fw.headroom as u32);
        assert_eq!(fw.pill_rect, Rect::new(0, fw.headroom, 1920, 78));
    }

    #[test]
    fn autohide_folds_edge_padding_and_hotspot_across_all_edges() {
        use snappy_core::config::{AutoHideMode, Margins};

        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", 1, true)),
        ];
        let mut cfg = DockConfig {
            mode: DockMode::Snappy,
            autohide_mode: AutoHideMode::Dodge,
            icon_size: 48,
            icon_spacing: 2,
            magnification: 0.5,
            margins: Margins {
                top: 6,
                bottom: 12,
                left: 8,
                right: 14,
            },
            ..DockConfig::default()
        };

        cfg.position = Position::Bottom;
        let bottom = DockLayout::compute(&cfg, items.clone(), None);
        assert_eq!(bottom.edge_padding, 12);
        assert_eq!(
            bottom.surface_height,
            (bottom.cross_axis_thickness as i32 + bottom.headroom + 12) as u32
        );
        assert_eq!(bottom.pill_rect.y, bottom.headroom);
        assert_eq!(
            bottom.edge_hotspot_rect(Position::Bottom),
            Rect::new(
                0,
                bottom.surface_height as i32 - EDGE_TRIGGER_SIZE,
                bottom.surface_width as i32,
                EDGE_TRIGGER_SIZE,
            )
        );

        cfg.position = Position::Top;
        let top = DockLayout::compute(&cfg, items.clone(), None);
        assert_eq!(top.edge_padding, 6);
        assert_eq!(top.pill_rect.y, 6);
        assert_eq!(
            top.edge_hotspot_rect(Position::Top),
            Rect::new(0, 0, top.surface_width as i32, EDGE_TRIGGER_SIZE)
        );

        cfg.position = Position::Left;
        let left = DockLayout::compute(&cfg, items.clone(), None);
        assert_eq!(left.edge_padding, 8);
        assert_eq!(left.pill_rect.x, 8);
        assert_eq!(
            left.edge_hotspot_rect(Position::Left),
            Rect::new(0, 0, EDGE_TRIGGER_SIZE, left.surface_height as i32)
        );

        cfg.position = Position::Right;
        let right = DockLayout::compute(&cfg, items, None);
        assert_eq!(right.edge_padding, 14);
        assert_eq!(right.pill_rect.x, right.headroom);
        assert_eq!(
            right.edge_hotspot_rect(Position::Right),
            Rect::new(
                right.surface_width as i32 - EDGE_TRIGGER_SIZE,
                0,
                EDGE_TRIGGER_SIZE,
                right.surface_height as i32,
            )
        );
    }

    #[test]
    fn compute_global_dock_rect_matches_edges_alignments_and_fractional_monitor() {
        use snappy_core::config::{AutoHideMode, Margins};
        use snappy_core::state::MonitorInfo;

        let items = vec![
            DisplayItem::Launcher,
            DisplayItem::App(make_app("kitty", 1, true)),
            DisplayItem::App(make_app("firefox", 1, false)),
        ];
        let mut cfg = DockConfig {
            mode: DockMode::Snappy,
            autohide_mode: AutoHideMode::Dodge,
            icon_size: 40,
            magnification: 0.4,
            margins: Margins {
                top: 4,
                bottom: 8,
                left: 10,
                right: 12,
            },
            ..DockConfig::default()
        };

        // 1920x1200 @ 1.2x => logical 1600x1000
        let mon = MonitorInfo {
            id: 0,
            name: "eDP-1".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1200,
            scale: 1.2,
            transform: 0,
            active_workspace_id: 1,
            focused: true,
        }
        .logical_rect();
        assert_eq!(mon, Rect::new(0, 0, 1600, 1000));

        cfg.position = Position::Bottom;
        cfg.alignment = Alignment::Center;
        let layout = DockLayout::compute(&cfg, items.clone(), None);
        let global_bottom = compute_global_dock_rect(&cfg, &layout, mon);
        assert_eq!(global_bottom.height, layout.pill_rect.height);
        assert_eq!(global_bottom.y, 1000 - 8 - layout.pill_rect.height);
        assert_eq!(global_bottom.x, (1600 - layout.pill_rect.width) / 2);

        // Typical Hyprland tiled window on this 1600x1000 display overlaps the dock!
        let tiled = Rect::new(6, 40, 1588, 954);
        assert!(tiled.intersects(&global_bottom));
        // A top-half tiled window does not overlap.
        assert!(!Rect::new(6, 40, 1588, 450).intersects(&global_bottom));

        // Start & End alignments + Top/Left/Right edges
        cfg.alignment = Alignment::Start;
        let start_rect = compute_global_dock_rect(&cfg, &layout, mon);
        assert_eq!(start_rect.x, 10 + layout.pill_rect.x);

        cfg.alignment = Alignment::End;
        let end_rect = compute_global_dock_rect(&cfg, &layout, mon);
        assert_eq!(
            end_rect.x + end_rect.width + (layout.surface_width as i32 - layout.pill_rect.x - layout.pill_rect.width),
            1600 - 12
        );

        cfg.full_width = true;
        cfg.position = Position::Top;
        let fw_top = DockLayout::compute(&cfg, items.clone(), Some((1578, 80)));
        assert_eq!(
            compute_global_dock_rect(&cfg, &fw_top, mon),
            Rect::new(10, 4, 1578, fw_top.pill_rect.height)
        );

        cfg.full_width = false;
        cfg.alignment = Alignment::Center;
        cfg.position = Position::Left;
        let left = DockLayout::compute(&cfg, items.clone(), None);
        let global_left = compute_global_dock_rect(&cfg, &left, mon);
        assert_eq!(global_left.x, 10);
        assert_eq!(global_left.y, (1000 - left.pill_rect.height) / 2);

        cfg.position = Position::Right;
        let right = DockLayout::compute(&cfg, items, None);
        let global_right = compute_global_dock_rect(&cfg, &right, mon);
        assert_eq!(global_right.x, 1600 - 12 - right.pill_rect.width);
    }
}
