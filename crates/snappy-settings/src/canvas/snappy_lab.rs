//! Dual-panel GPU Motion Lab: mathematical magnification wave oscilloscope + live VSync spring dock strip.

use std::borrow::Cow;
use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene, gsk, pango};
use snappy_core::config::{Alignment, DockConfig, DockMode, MagnificationCurve};
use snappy_core::math::{
    CriticallyDampedSpring, CurveParams, MagnificationLayout, curve_weight, max_rise_growth,
};

use crate::canvas::{
    TextAlign, draw_dot_grid, draw_icon_or_monogram, draw_pango_text, fallback_preview_items,
    fill_circle, fill_rounded_rect, rounded_rect, stroke_line, stroke_rounded_rect,
};
use crate::icons::PreviewIconItem;
use crate::theme::{Palette, rgba_with_alpha, to_gdk_rgba};

const WIDGET_HEIGHT: i32 = 310;
const ITEM_PADDING: f64 = 5.0;
const FALLBACK_COUNT: usize = 8;
const CURVE_SAMPLES: usize = 160;
const SPRING_SMOOTH_SECS: f64 = 0.11;
const POS_EPS: f64 = 1e-3;
const VEL_EPS: f64 = 1e-3;

/// Live telemetry metrics displayed in the Motion Lab HUD.
#[derive(Debug, Clone, PartialEq)]
pub struct WaveTelemetry {
    pub formula: &'static str,
    pub peak_scale: f64,
    pub sigma: Option<f64>,
    pub radius: f64,
    pub growth_px: f64,
}

/// Builds `CurveParams` matching `snappy-dock` geometry for a given `DockConfig`.
pub fn preview_curve_params(cfg: &DockConfig) -> CurveParams {
    let cell_extent = (cfg.icon_size as f64) + ITEM_PADDING * 2.0;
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

/// Computes HUD formula and telemetry values for `cfg` at a given `item_count` and `pointer_axis`.
pub fn compute_telemetry_at(
    cfg: &DockConfig,
    item_count: usize,
    pointer_axis: Option<f64>,
) -> WaveTelemetry {
    if cfg.mode == DockMode::Static || cfg.magnification <= 0.0 {
        return WaveTelemetry {
            formula: "Static: s(d) = 1.00×",
            peak_scale: 1.0,
            sigma: None,
            radius: 0.0,
            growth_px: 0.0,
        };
    }

    let params = preview_curve_params(cfg);
    let formula = match cfg.curve {
        MagnificationCurve::Gaussian => "Gaussian: w(u) = (e^(-k·u²) - e^-k) / (1 - e^-k)",
        MagnificationCurve::Cosine => "Cosine: w(u) = ½(1 + cos(πu))",
        MagnificationCurve::Cubic => "Cubic: w(u) = 1 - 3u² + 2u³",
        MagnificationCurve::Linear => "Linear: w(u) = 1 - u",
    };

    let peak_scale = 1.0 + cfg.magnification.clamp(0.0, 2.0);
    let sigma = if cfg.curve == MagnificationCurve::Gaussian {
        Some(params.sigma())
    } else {
        None
    };
    let radius = params.influence_radius();

    let n = item_count.max(1);
    let axis = pointer_axis.unwrap_or_else(|| center_axis(n, &params));
    let mut layout = MagnificationLayout::with_capacity(n);
    layout.compute(n, Some(axis), &params, Alignment::Center, false);

    WaveTelemetry {
        formula,
        peak_scale,
        sigma,
        radius,
        growth_px: layout.total_growth,
    }
}

#[cfg(test)]
pub fn compute_telemetry(cfg: &DockConfig) -> WaveTelemetry {
    compute_telemetry_at(cfg, FALLBACK_COUNT, None)
}

fn center_axis(item_count: usize, params: &CurveParams) -> f64 {
    let n = item_count.max(1) as f64;
    (n * (params.cell_extent + params.spacing) - params.spacing) * 0.5
}

struct LabMetrics {
    graph_h: f32,
    dock_rect: graphene::Rect,
    plot_left: f32,
    plot_right: f32,
    plot_top: f32,
    plot_bottom: f32,
    rest_width: f32,
    px_scale: f32,
    dock_center_x: f32,
    cell: f32,
    spacing: f32,
}

impl LabMetrics {
    fn compute(w: f32, h: f32, item_count: usize, params: &CurveParams) -> Self {
        let graph_h = (h * 0.58).clamp(132.0, 194.0);
        let gap = 10.0;
        let dock_rect = graphene::Rect::new(0.0, graph_h + gap, w, (h - graph_h - gap).max(76.0));

        let plot_left = 44.0;
        let plot_right = (w - 14.0).max(plot_left + 80.0);
        let plot_top = 36.0;
        let plot_bottom = (graph_h - 22.0).max(plot_top + 40.0);

        let n = item_count.max(1);
        let cell = params.cell_extent as f32;
        let spacing = params.spacing as f32;
        let rest_width = n as f32 * cell + (n.saturating_sub(1)) as f32 * spacing;
        let worst_growth = max_rise_growth(n, params) as f32;
        let worst_total = (rest_width + worst_growth + 28.0).max(40.0);

        let avail_w = (plot_right - plot_left).max(80.0);
        let px_scale = (avail_w / worst_total).clamp(0.36, 1.0);
        let dock_center_x = plot_left + avail_w * 0.5;

        Self {
            graph_h,
            dock_rect,
            plot_left,
            plot_right,
            plot_top,
            plot_bottom,
            rest_width,
            px_scale,
            dock_center_x,
            cell,
            spacing,
        }
    }

    fn axis_to_canvas_x(&self, axis_x: f32) -> f32 {
        self.dock_center_x + (axis_x - self.rest_width * 0.5) * self.px_scale
    }

    fn canvas_x_to_axis(&self, canvas_x: f32) -> f64 {
        let clamped = canvas_x.clamp(self.plot_left, self.plot_right);
        f64::from(self.rest_width * 0.5 + (clamped - self.dock_center_x) / self.px_scale)
    }

    fn scale_to_y(&self, scale: f64) -> f32 {
        let norm = ((scale - 1.0) / 2.0).clamp(0.0, 1.0) as f32;
        self.plot_bottom - norm * (self.plot_bottom - self.plot_top)
    }
}

struct SnappyLabInner {
    palette: Palette,
    cfg: DockConfig,
    items: Vec<PreviewIconItem>,
    pointer_x: Option<f32>,
    last_frame_us: Option<i64>,
    scale_springs: Vec<CriticallyDampedSpring>,
    disp_springs: Vec<CriticallyDampedSpring>,
    growth_spring: CriticallyDampedSpring,
    layout: MagnificationLayout,
    tick_id: Option<gtk4::TickCallbackId>,
}

impl Default for SnappyLabInner {
    fn default() -> Self {
        Self {
            palette: Palette::DARK,
            cfg: DockConfig::default(),
            items: Vec::new(),
            pointer_x: None,
            last_frame_us: None,
            scale_springs: Vec::new(),
            disp_springs: Vec::new(),
            growth_spring: CriticallyDampedSpring::from_smooth_time(0.0, SPRING_SMOOTH_SECS),
            layout: MagnificationLayout::with_capacity(12),
            tick_id: None,
        }
    }
}

impl SnappyLabInner {
    fn effective_count(&self) -> usize {
        if self.items.is_empty() {
            FALLBACK_COUNT
        } else {
            self.items.len()
        }
    }

    fn effective_items(&self) -> Cow<'_, [PreviewIconItem]> {
        if self.items.is_empty() {
            Cow::Owned(fallback_preview_items(FALLBACK_COUNT))
        } else {
            Cow::Borrowed(self.items.as_slice())
        }
    }

    fn sync_item_count(&mut self, count: usize) {
        if self.scale_springs.len() != count {
            self.scale_springs.resize(
                count,
                CriticallyDampedSpring::from_smooth_time(1.0, SPRING_SMOOTH_SECS),
            );
            self.disp_springs.resize(
                count,
                CriticallyDampedSpring::from_smooth_time(0.0, SPRING_SMOOTH_SECS),
            );
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SnappyLabWidget {
        pub(super) inner: RefCell<SnappyLabInner>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SnappyLabWidget {
        const NAME: &'static str = "SnappyLabWidget";
        type Type = super::SnappyLabWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SnappyLabWidget {}

    impl WidgetImpl for SnappyLabWidget {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (300, 640, -1, -1),
                gtk4::Orientation::Vertical => (WIDGET_HEIGHT, WIDGET_HEIGHT, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w <= 24.0 || h <= 40.0 {
                return;
            }
            self.obj().draw_snapshot(snapshot, w, h);
        }
    }
}

glib::wrapper! {
    /// Hardware-accelerated Motion Lab wave oscilloscope + live spring-driven dock simulator.
    pub struct SnappyLabWidget(ObjectSubclass<imp::SnappyLabWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl SnappyLabWidget {
    pub fn new(palette: Palette, cfg: &DockConfig, items: Vec<PreviewIconItem>) -> Self {
        let obj: Self = glib::Object::new();
        {
            let mut st = obj.imp().inner.borrow_mut();
            st.palette = palette;
            st.cfg = cfg.clone();
            st.items = items;
            let n = st.effective_count();
            st.sync_item_count(n);
        }
        obj.init_controllers();
        obj
    }

    pub fn sync(&self, palette: Palette, cfg: &DockConfig, items: Vec<PreviewIconItem>) {
        let needs_anim = {
            let mut st = self.imp().inner.borrow_mut();
            st.palette = palette;
            st.cfg = cfg.clone();
            st.items = items;
            let n = st.effective_count();
            st.sync_item_count(n);
            st.pointer_x.is_some()
        };
        if needs_anim {
            self.ensure_tick_callback();
        }
        self.queue_draw();
    }

    fn init_controllers(&self) {
        let motion = gtk4::EventControllerMotion::new();

        let w_m = self.clone();
        motion.connect_motion(move |_, x, _| {
            let w = w_m.width() as f32;
            let h = w_m.height() as f32;
            if w <= 24.0 || h <= 40.0 {
                return;
            }
            let changed = {
                let mut st = w_m.imp().inner.borrow_mut();
                let count = st.effective_count();
                let params = preview_curve_params(&st.cfg);
                let metrics = LabMetrics::compute(w, h, count, &params);
                let next_x = Some((x as f32).clamp(metrics.plot_left, metrics.plot_right));
                if st.pointer_x != next_x {
                    st.pointer_x = next_x;
                    true
                } else {
                    false
                }
            };
            if changed {
                w_m.set_cursor_from_name(Some("crosshair"));
                w_m.ensure_tick_callback();
                w_m.queue_draw();
            }
        });

        let w_l = self.clone();
        motion.connect_leave(move |_| {
            let had_pointer = w_l.imp().inner.borrow_mut().pointer_x.take().is_some();
            if had_pointer {
                w_l.set_cursor_from_name(None);
                w_l.ensure_tick_callback();
                w_l.queue_draw();
            }
        });
        self.add_controller(motion);
    }

    fn ensure_tick_callback(&self) {
        if self.imp().inner.borrow().tick_id.is_some() {
            return;
        }
        let id = self.add_tick_callback(|widget, clock| {
            let Some(lab) = widget.downcast_ref::<SnappyLabWidget>() else {
                return glib::ControlFlow::Break;
            };
            let w = lab.width() as f32;
            let h = lab.height() as f32;
            if w <= 24.0 || h <= 40.0 {
                lab.imp().inner.borrow_mut().tick_id = None;
                return glib::ControlFlow::Break;
            }

            let now_us = clock.frame_time();
            let mut st = lab.imp().inner.borrow_mut();
            let item_count = st.effective_count();
            st.sync_item_count(item_count);
            let params = preview_curve_params(&st.cfg);
            let metrics = LabMetrics::compute(w, h, item_count, &params);

            let dt = st
                .last_frame_us
                .map(|prev| ((now_us - prev).max(0) as f64) / 1_000_000.0)
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.05);
            st.last_frame_us = Some(now_us);

            let pointer_axis = st.pointer_x.map(|cx| metrics.canvas_x_to_axis(cx));
            let mut layout =
                std::mem::replace(&mut st.layout, MagnificationLayout::with_capacity(0));
            layout.compute(item_count, pointer_axis, &params, Alignment::Center, false);

            let mut moving = false;
            for i in 0..item_count {
                let target_scale = layout.scales.get(i).copied().unwrap_or(1.0);
                let target_disp = layout.displacements.get(i).copied().unwrap_or(0.0);
                if st.scale_springs[i].step(target_scale, dt, POS_EPS, VEL_EPS) {
                    moving = true;
                }
                if st.disp_springs[i].step(target_disp, dt, 0.05, 0.05) {
                    moving = true;
                }
            }
            if st.growth_spring.step(layout.total_growth, dt, 0.05, 0.05) {
                moving = true;
            }
            st.layout = layout;

            if !moving {
                st.last_frame_us = None;
                st.tick_id = None;
            }
            drop(st);
            lab.queue_draw();

            if moving {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        self.imp().inner.borrow_mut().tick_id = Some(id);
    }

    fn draw_snapshot(&self, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
        let widget = self.upcast_ref::<gtk4::Widget>();
        let st = self.imp().inner.borrow();
        let p = st.palette;
        let items = st.effective_items();
        let item_count = items.len();
        let params = preview_curve_params(&st.cfg);
        let metrics = LabMetrics::compute(w, h, item_count, &params);
        let snappy_active = st.cfg.mode == DockMode::Snappy && st.cfg.magnification > 0.0;

        let pointer_axis = st.pointer_x.map(|cx| metrics.canvas_x_to_axis(cx));
        let active_axis = pointer_axis.unwrap_or_else(|| center_axis(item_count, &params));
        let telemetry = compute_telemetry_at(&st.cfg, item_count, Some(active_axis));

        // ── 1. Upper Wave Graph Panel ────────────────────────────────────
        let is_dark = p.bg.red() < 0.5;
        let graph_bg = if is_dark {
            gtk4::gdk::RGBA::new(0.078, 0.075, 0.098, 1.0) // #141319 charcoal-lavender
        } else {
            p.bg
        };
        let graph_grid = if is_dark {
            gtk4::gdk::RGBA::new(0.224, 0.212, 0.259, 1.0) // #393642
        } else {
            p.outline_variant
        };
        let graph_rect = graphene::Rect::new(0.0, 0.0, w, metrics.graph_h);
        snapshot.push_rounded_clip(&rounded_rect(&graph_rect, 12.0));
        snapshot.append_color(&graph_bg, &graph_rect);
        draw_dot_grid(
            snapshot,
            &graphene::Rect::new(
                metrics.plot_left,
                metrics.plot_top,
                metrics.plot_right - metrics.plot_left,
                metrics.plot_bottom - metrics.plot_top,
            ),
            16.0,
            0.75,
            &rgba_with_alpha(graph_grid, 0.36),
        );

        // Formula & Telemetry HUD
        let formula_col = if snappy_active {
            p.primary
        } else {
            p.text_muted
        };
        draw_pango_text(
            widget,
            snapshot,
            telemetry.formula,
            12.0,
            10.0,
            10.5,
            pango::Weight::Medium,
            true,
            TextAlign::Start,
            TextAlign::Start,
            &formula_col,
        );

        let right_hud = if let Some(sigma) = telemetry.sigma {
            format!(
                "Peak {:.2}× · σ {:.0}px · R {:.0}px · ΔW {:+.0}px",
                telemetry.peak_scale, sigma, telemetry.radius, telemetry.growth_px
            )
        } else if snappy_active {
            format!(
                "Peak {:.2}× · R {:.0}px · ΔW {:+.0}px",
                telemetry.peak_scale, telemetry.radius, telemetry.growth_px
            )
        } else {
            "Snappy Hover Disabled · Uniform 1.00×".to_string()
        };
        draw_pango_text(
            widget,
            snapshot,
            &right_hud,
            w - 12.0,
            10.0,
            10.0,
            pango::Weight::Normal,
            true,
            TextAlign::End,
            TextAlign::Start,
            &p.text_secondary,
        );

        // Scale grid lines (1.0× .. 3.0×)
        let grid_col = rgba_with_alpha(graph_grid, 0.45);
        for &scale in &[1.0_f64, 1.5, 2.0, 2.5, 3.0] {
            let y = metrics.scale_to_y(scale);
            stroke_line(
                snapshot,
                metrics.plot_left,
                y,
                metrics.plot_right,
                y,
                1.0,
                &grid_col,
                None,
            );
            draw_pango_text(
                widget,
                snapshot,
                &format!("{scale:.1}×"),
                metrics.plot_left - 6.0,
                y,
                9.5,
                pango::Weight::Normal,
                true,
                TextAlign::End,
                TextAlign::Center,
                &p.text_muted,
            );
        }

        // Vertical distance guides (-R, -σ, 0, +σ, +R)
        let guide_alpha = if st.pointer_x.is_some() { 0.42 } else { 0.16 };
        if snappy_active && params.influence_radius() > 1.0 {
            let radius = params.influence_radius();
            let sigma = params.sigma();
            let mut markers = vec![(-radius, "-R"), (0.0, "0"), (radius, "+R")];
            if st.cfg.curve == MagnificationCurve::Gaussian && sigma > 1.0 {
                markers.push((-sigma, "-σ"));
                markers.push((sigma, "+σ"));
            }
            for (offset, label) in markers {
                let cx = metrics.axis_to_canvas_x((active_axis + offset) as f32);
                if cx < metrics.plot_left || cx > metrics.plot_right {
                    continue;
                }
                let is_center = offset == 0.0;
                let line_col = if is_center {
                    rgba_with_alpha(p.primary, guide_alpha * 1.4)
                } else {
                    rgba_with_alpha(p.outline, guide_alpha)
                };
                let dash = if is_center {
                    None
                } else {
                    Some(&[3.0_f32, 4.0][..])
                };
                stroke_line(
                    snapshot,
                    cx,
                    metrics.plot_top,
                    cx,
                    metrics.plot_bottom,
                    if is_center { 1.25 } else { 1.0 },
                    &line_col,
                    dash,
                );
                draw_pango_text(
                    widget,
                    snapshot,
                    label,
                    cx,
                    metrics.plot_bottom + 4.0,
                    9.0,
                    pango::Weight::Normal,
                    true,
                    TextAlign::Center,
                    TextAlign::Start,
                    &rgba_with_alpha(
                        p.text_muted,
                        if st.pointer_x.is_some() { 0.9 } else { 0.55 },
                    ),
                );
            }
        }

        // Continuous wave curve + gradient fill beneath
        let radius = params.influence_radius();
        let baseline_y = metrics.scale_to_y(1.0);
        let stroke_builder = gsk::PathBuilder::new();
        let fill_builder = gsk::PathBuilder::new();
        for s in 0..=CURVE_SAMPLES {
            let t = s as f32 / CURVE_SAMPLES as f32;
            let cx = metrics.plot_left + t * (metrics.plot_right - metrics.plot_left);
            let axis_x = metrics.canvas_x_to_axis(cx);
            let scale = if !snappy_active || radius <= 0.0 {
                1.0
            } else {
                let d = (axis_x - active_axis).abs();
                let w_val = if d >= radius {
                    0.0
                } else {
                    curve_weight(st.cfg.curve, d / radius)
                };
                1.0 + params.magnification * w_val
            };
            let cy = metrics.scale_to_y(scale);
            if s == 0 {
                stroke_builder.move_to(cx, cy);
                fill_builder.move_to(cx, baseline_y);
                fill_builder.line_to(cx, cy);
            } else {
                stroke_builder.line_to(cx, cy);
                fill_builder.line_to(cx, cy);
            }
        }
        fill_builder.line_to(metrics.plot_right, baseline_y);
        fill_builder.close();

        if snappy_active {
            let fill_rect = graphene::Rect::new(
                metrics.plot_left,
                metrics.plot_top,
                metrics.plot_right - metrics.plot_left,
                metrics.plot_bottom - metrics.plot_top,
            );
            snapshot.push_fill(&fill_builder.to_path(), gsk::FillRule::Winding);
            snapshot.append_linear_gradient(
                &fill_rect,
                &graphene::Point::new(0.0, metrics.plot_top),
                &graphene::Point::new(0.0, metrics.plot_bottom),
                &[
                    gsk::ColorStop::new(0.0, rgba_with_alpha(p.primary, 0.28)),
                    gsk::ColorStop::new(1.0, rgba_with_alpha(p.primary, 0.0)),
                ],
            );
            snapshot.pop();
        }

        let wave_stroke = gsk::Stroke::new(2.2);
        wave_stroke.set_line_cap(gsk::LineCap::Round);
        wave_stroke.set_line_join(gsk::LineJoin::Round);
        let wave_col = if snappy_active {
            p.primary
        } else {
            rgba_with_alpha(p.text_muted, 0.5)
        };
        snapshot.append_stroke(&stroke_builder.to_path(), &wave_stroke, &wave_col);

        // Live per-icon lollipop stems + find closest icon
        let mut closest_idx: Option<usize> = None;
        let mut closest_dist = f64::INFINITY;
        for i in 0..item_count {
            let orig_center = i as f32 * (metrics.cell + metrics.spacing) + metrics.cell * 0.5;
            let disp = st
                .disp_springs
                .get(i)
                .map(|s| s.value() as f32)
                .unwrap_or(0.0);
            let live_scale = st.scale_springs.get(i).map(|s| s.value()).unwrap_or(1.0);
            let cx = metrics.axis_to_canvas_x(orig_center + disp);
            let node_y = metrics.scale_to_y(live_scale);

            let d_axis = (f64::from(orig_center) - active_axis).abs();
            if d_axis < closest_dist {
                closest_dist = d_axis;
                closest_idx = Some(i);
            }

            if cx >= metrics.plot_left && cx <= metrics.plot_right {
                stroke_line(
                    snapshot,
                    cx,
                    baseline_y,
                    cx,
                    node_y,
                    1.2,
                    &rgba_with_alpha(p.primary, if live_scale > 1.03 { 0.50 } else { 0.22 }),
                    None,
                );
                fill_circle(snapshot, cx, node_y, 3.6, &p.primary);
                fill_circle(snapshot, cx, node_y, 1.8, &graph_bg);
            }
        }

        if let Some(px) = st.pointer_x {
            let idle_hint = "";
            let _ = idle_hint;
            let _ = px;
        } else {
            draw_pango_text(
                widget,
                snapshot,
                "Move pointer over graph or dock strip to scrub",
                metrics.plot_right - 4.0,
                metrics.plot_top + 4.0,
                9.5,
                pango::Weight::Normal,
                false,
                TextAlign::End,
                TextAlign::Start,
                &rgba_with_alpha(p.text_muted, 0.72),
            );
        }

        snapshot.pop();
        stroke_rounded_rect(snapshot, &graph_rect, 12.0, 1.0, &graph_grid);

        // ── 2. Lower Live Spring Dock Strip Panel ────────────────────────
        let dock_panel = metrics.dock_rect;
        snapshot.push_rounded_clip(&rounded_rect(&dock_panel, 12.0));
        snapshot.append_color(&graph_bg, &dock_panel);
        draw_dot_grid(
            snapshot,
            &dock_panel,
            14.0,
            0.85,
            &rgba_with_alpha(graph_grid, 0.42),
        );

        let icon_base = (st.cfg.icon_size as f32) * metrics.px_scale;
        let pad_px = (ITEM_PADDING as f32) * metrics.px_scale;
        let live_growth = st.growth_spring.value() as f32;
        let pill_w = (metrics.rest_width + live_growth) * metrics.px_scale + 16.0;
        let pill_h = (metrics.cell * metrics.px_scale) + 15.0;
        let pill_x = metrics.dock_center_x - pill_w * 0.5;
        let pill_y = dock_panel.y() + dock_panel.height() - pill_h - 10.0;
        let pill_radius = (st.cfg.theme.radius as f32 * metrics.px_scale).min(pill_h * 0.5);
        let pill_rect = graphene::Rect::new(pill_x, pill_y, pill_w, pill_h);

        fill_rounded_rect(
            snapshot,
            &pill_rect,
            pill_radius,
            &to_gdk_rgba(st.cfg.theme.bg),
        );
        let border_w = (st.cfg.theme.border_width as f32).min(4.0);
        if border_w > 0.0 {
            stroke_rounded_rect(
                snapshot,
                &pill_rect,
                pill_radius,
                border_w,
                &to_gdk_rgba(st.cfg.theme.border_color),
            );
        }

        let base_icon_bottom = pill_y + pill_h - 10.0 - pad_px;
        let dot_y = pill_y + pill_h - 5.5;
        let active_dot_col = to_gdk_rgba(st.cfg.theme.dot_active);
        let running_dot_col = to_gdk_rgba(st.cfg.theme.dot_running);
        let hover_bg_col = to_gdk_rgba(st.cfg.theme.icon_hover_bg);

        for (i, item) in items.iter().enumerate() {
            let orig_center = i as f32 * (metrics.cell + metrics.spacing) + metrics.cell * 0.5;
            let disp = st
                .disp_springs
                .get(i)
                .map(|s| s.value() as f32)
                .unwrap_or(0.0);
            let live_scale = st
                .scale_springs
                .get(i)
                .map(|s| s.value() as f32)
                .unwrap_or(1.0);

            let cx = metrics.axis_to_canvas_x(orig_center + disp);
            let scaled_icon = icon_base * live_scale;
            let lift = (live_scale - 1.0) * icon_base * 0.45;
            let icon_x = cx - scaled_icon * 0.5;
            let icon_y = base_icon_bottom - scaled_icon - lift;

            let is_closest = closest_idx == Some(i) && st.pointer_x.is_some();
            if is_closest && st.cfg.icon_hover_bg {
                let hover_pad = pad_px * live_scale.min(1.35);
                let hover_rect = graphene::Rect::new(
                    icon_x - hover_pad,
                    icon_y - hover_pad,
                    scaled_icon + hover_pad * 2.0,
                    scaled_icon + hover_pad * 2.0,
                );
                fill_rounded_rect(
                    snapshot,
                    &hover_rect,
                    (scaled_icon * 0.24).clamp(4.0, 12.0),
                    &hover_bg_col,
                );
            }

            let icon_rect = graphene::Rect::new(icon_x, icon_y, scaled_icon, scaled_icon);
            draw_icon_or_monogram(widget, snapshot, &icon_rect, item, p, 1.0);

            if is_closest || (st.pointer_x.is_none() && i == 1) {
                let pill_ind = graphene::Rect::new(cx - 6.0, dot_y - 1.5, 12.0, 3.0);
                fill_rounded_rect(snapshot, &pill_ind, 1.5, &active_dot_col);
            } else if i == 0 || i == 3 || i == 5 {
                fill_circle(snapshot, cx, dot_y, 1.8, &running_dot_col);
            }
        }

        snapshot.pop();
        stroke_rounded_rect(snapshot, &dock_panel, 12.0, 1.0, &graph_grid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_static_and_zero_mag() {
        let mut cfg = DockConfig {
            mode: DockMode::Static,
            ..Default::default()
        };
        let t = compute_telemetry(&cfg);
        assert_eq!(t.peak_scale, 1.0);
        assert_eq!(t.growth_px, 0.0);

        cfg.mode = DockMode::Snappy;
        cfg.magnification = 0.0;
        let t2 = compute_telemetry(&cfg);
        assert_eq!(t2.peak_scale, 1.0);
    }

    #[test]
    fn telemetry_all_snappy_curves() {
        for curve in [
            MagnificationCurve::Gaussian,
            MagnificationCurve::Cosine,
            MagnificationCurve::Cubic,
            MagnificationCurve::Linear,
        ] {
            let cfg = DockConfig {
                mode: DockMode::Snappy,
                curve,
                magnification: 0.90,
                spread: 3,
                ..Default::default()
            };
            let t = compute_telemetry(&cfg);
            assert!((t.peak_scale - 1.90).abs() < 1e-6);
            assert!(t.radius > 0.0);
            assert!(t.growth_px > 0.0);
            if curve == MagnificationCurve::Gaussian {
                assert!(t.sigma.is_some());
            } else {
                assert!(t.sigma.is_none());
            }
        }
    }
}
