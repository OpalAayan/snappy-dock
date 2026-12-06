//! Compositor-global dock bounding box calculation for Dodge overlap detection.

use snappy_core::config::{Alignment, DockConfig, Position};
use snappy_core::state::Rect;

use super::DockLayout;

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
            Position::Top | Position::Bottom => mon_rect.x,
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
            Position::Left | Position::Right => mon_rect.y,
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

#[cfg(test)]
mod tests {
    use snappy_core::config::{AutoHideMode, DockMode, Margins};
    use snappy_core::state::MonitorInfo;

    use super::*;
    use crate::layout::DisplayItem;
    use crate::layout::geometry::test_helpers::make_app;

    #[test]
    fn compute_global_dock_rect_matches_edges_alignments_and_fractional_monitor() {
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

        // Typical Hyprland tiled window on this 1600x1000 display overlaps the dock.
        let tiled = Rect::new(6, 40, 1588, 954);
        assert!(tiled.intersects(&global_bottom));
        // A top-half tiled window does not overlap.
        assert!(!Rect::new(6, 40, 1588, 450).intersects(&global_bottom));

        cfg.alignment = Alignment::Start;
        let start_rect = compute_global_dock_rect(&cfg, &layout, mon);
        assert_eq!(start_rect.x, 10 + layout.pill_rect.x);

        cfg.alignment = Alignment::End;
        let end_rect = compute_global_dock_rect(&cfg, &layout, mon);
        assert_eq!(
            end_rect.x
                + end_rect.width
                + (layout.surface_width as i32 - layout.pill_rect.x - layout.pill_rect.width),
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
