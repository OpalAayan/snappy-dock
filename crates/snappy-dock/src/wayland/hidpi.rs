//! Fractional HiDPI (`wp_viewporter` + `wp_fractional_scale_v1`) sizing and protocol dispatch.

use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, protocol::wl_surface};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{
        wp_viewport::{self, WpViewport},
        wp_viewporter::WpViewporter,
    },
};

use super::{DockView, PopupContentKind, WaylandDock};

/// Computes `(phys_w, phys_h, effective_scale, use_viewport)` for buffer allocation.
pub fn compute_physical_buffer_size(
    logical_w: u32,
    logical_h: u32,
    fractional_scale: Option<f64>,
    has_viewport: bool,
    int_scale: i32,
) -> (u32, u32, f64, bool) {
    let lw = logical_w.max(1);
    let lh = logical_h.max(1);
    if has_viewport
        && let Some(frac) = fractional_scale
        && frac.is_finite()
        && frac > 0.0
    {
        let s = frac.max(0.5);
        let pw = ((lw as f64) * s).round().max(1.0) as u32;
        let ph = ((lh as f64) * s).round().max(1.0) as u32;
        return (pw, ph, s, true);
    }
    let iscale = int_scale.max(1) as u32;
    (
        lw.saturating_mul(iscale),
        lh.saturating_mul(iscale),
        iscale as f64,
        false,
    )
}

impl<V: DockView + 'static> Dispatch<WpViewporter, ()> for WaylandDock<V> {
    fn event(
        _: &mut Self,
        _: &WpViewporter,
        _: <WpViewporter as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<V: DockView + 'static> Dispatch<WpViewport, ()> for WaylandDock<V> {
    fn event(
        _: &mut Self,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<V: DockView + 'static> Dispatch<WpFractionalScaleManagerV1, ()> for WaylandDock<V> {
    fn event(
        _: &mut Self,
        _: &WpFractionalScaleManagerV1,
        _: <WpFractionalScaleManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<V: DockView + 'static> Dispatch<WpFractionalScaleV1, wl_surface::WlSurface>
    for WaylandDock<V>
{
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let frac = (scale.max(60) as f64) / 120.0;
            if let Some(ref mut active) = state.tooltip_popup
                && active.popup.wl_surface() == surface
            {
                let changed = active
                    .fractional_scale
                    .is_none_or(|prev| (prev - frac).abs() > 1e-4);
                if changed {
                    active.fractional_scale = Some(frac);
                    if active.configured {
                        state.render_active_popup(PopupContentKind::Tooltip);
                    }
                }
                return;
            }
            if let Some(ref mut active) = state.menu_popup
                && active.popup.wl_surface() == surface
            {
                let changed = active
                    .fractional_scale
                    .is_none_or(|prev| (prev - frac).abs() > 1e-4);
                if changed {
                    active.fractional_scale = Some(frac);
                    if active.configured {
                        state.render_active_popup(PopupContentKind::ContextMenu);
                    }
                }
                return;
            }
            let Some(idx) = state.surface_index_for_wl(surface) else {
                return;
            };
            let changed = state.surfaces[idx]
                .fractional_scale
                .is_none_or(|prev| (prev - frac).abs() > 1e-4);
            if changed {
                state.surfaces[idx].fractional_scale = Some(frac);
                let name = state.surfaces[idx].output_name.clone();
                tracing::debug!(
                    output = name,
                    scale_120 = scale,
                    fractional_scale = frac,
                    "Updated wp_fractional_scale_v1"
                );
                state.view.on_output_scale_changed(&name, frac);
                if state.surfaces[idx].configured {
                    state.schedule_draw(idx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_physical_buffer_sizing_with_and_without_viewport() {
        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, Some(1.20), true, 2);
        assert_eq!((w, h, vp), (600, 120, true));
        assert!((s - 1.20).abs() < 1e-9);

        let (w, h, s, vp) = compute_physical_buffer_size(501, 101, Some(1.50), true, 2);
        assert_eq!((w, h, vp), (752, 152, true));
        assert!((s - 1.50).abs() < 1e-9);

        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, Some(2.00), true, 2);
        assert_eq!((w, h, vp), (1000, 200, true));
        assert!((s - 2.00).abs() < 1e-9);

        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, Some(1.25), false, 2);
        assert_eq!((w, h, vp), (1000, 200, false));
        assert_eq!(s, 2.0);

        let (w, h, s, vp) = compute_physical_buffer_size(500, 100, None, true, 2);
        assert_eq!((w, h, vp), (1000, 200, false));
        assert_eq!(s, 2.0);
    }
}
