//! Pure static dock layout, global coordinate projection, and hit-testing.
//!
//! Computes surface dimensions, background pill geometry, per-item icon rects,
//! and running-instance dot marks matching the behavioral geometry of
//! `Theme.qml`, `Dock.qml`, `DockItem.qml`, and `DotIndicator.qml`.

mod geometry;
mod global;

pub use geometry::{
    ALIGN_EXTRA_PAD, DOT_ACTIVE_WIDTH, DOT_OVERFLOW_SIZE, DOT_SIZE, DOT_SPACING, DOCK_PADDING,
    DisplayItem, DockLayout, DotMark, EDGE_TRIGGER_SIZE, FRect, HitKind, HitResult, INDICATOR_GAP,
    ITEM_PADDING, ItemLayout, SIDE_DOT_SPACING, build_display_items, curve_params_for_config,
};
pub use global::compute_global_dock_rect;
