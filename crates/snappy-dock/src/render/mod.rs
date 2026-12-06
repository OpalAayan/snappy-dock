//! Pure CPU `tiny-skia` dock renderer and shared drawing primitives.

mod dock;
mod primitives;

pub use dock::{render_dock, render_dock_animated, uses_default_launcher_dots};
pub use primitives::swizzle_rgba_to_bgra;

pub(crate) use primitives::{
    draw_fade_separator, draw_inset_border, rounded_rect_path, solid_paint,
};
