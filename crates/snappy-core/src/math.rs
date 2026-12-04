//! Pluggable magnification curves, zero-allocation layout calculation, and VSync spring dampers.

use std::f64::consts::{LN_2, PI};

use crate::config::{Alignment, MagnificationCurve};

/// Evaluates a magnification falloff curve for a normalized distance `u >= 0`.
///
/// Returns `1.0` at `u = 0.0`, smoothly decays to `0.0` at `u = 1.0`, and is `0.0`
/// for all `u >= 1.0` (including the windowed Gaussian with zero tail discontinuity).
pub fn curve_weight(curve: MagnificationCurve, normalized_distance: f64) -> f64 {
    let u = normalized_distance.abs();
    if !u.is_finite() || u >= 1.0 {
        return 0.0;
    }
    if u == 0.0 {
        return 1.0;
    }

    match curve {
        MagnificationCurve::Gaussian => {
            // Windowed Gaussian matching sigma * 2.8 cutoff, shifted & normalized
            // so w(0) = 1.0 and w(1.0) = 0.0 without a tail pop.
            const K: f64 = 2.8 * 2.8 * 0.5;
            let edge = (-K).exp();
            ((-K * u * u).exp() - edge) / (1.0 - edge)
        }
        MagnificationCurve::Cosine => 0.5 * (1.0 + (PI * u).cos()),
        MagnificationCurve::Cubic => 1.0 - u * u * (3.0 - 2.0 * u),
        MagnificationCurve::Linear => 1.0 - u,
    }
}

/// Parameters controlling snappy magnification and neighbor push layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveParams {
    pub curve: MagnificationCurve,
    pub cell_extent: f64,
    pub spacing: f64,
    pub magnification: f64,
    pub spread: u32,
    pub rise_spacing: f64,
}

impl CurveParams {
    /// Gaussian influence standard deviation in logical pixels.
    pub fn sigma(&self) -> f64 {
        let spread = self.spread.max(1) as f64;
        (self.cell_extent.max(0.0) * spread * 0.42).max(40.0)
    }

    /// Cutoff radius in logical pixels beyond which magnification weight is `0.0`.
    pub fn influence_radius(&self) -> f64 {
        self.sigma() * 2.8
    }

    /// Evaluates the curve weight `0.0..=1.0` at a raw pixel distance `dist`.
    pub fn weight_at_distance(&self, dist: f64) -> f64 {
        let ir = self.influence_radius();
        if ir <= 0.0 {
            return 0.0;
        }
        curve_weight(self.curve, dist / ir)
    }

    /// Evaluates the item scale factor `1.0..=(1.0 + magnification)` at pixel distance `dist`.
    pub fn scale_at_distance(&self, dist: f64) -> f64 {
        let mag = self.magnification.clamp(0.0, 2.0);
        1.0 + mag * self.weight_at_distance(dist)
    }
}

/// Preallocated output buffers for zero-allocation per-frame dock item layout.
#[derive(Debug, Clone, Default)]
pub struct MagnificationLayout {
    pub scales: Vec<f64>,
    pub displacements: Vec<f64>,
    pub centers: Vec<f64>,
    pub total_growth: f64,
}

impl MagnificationLayout {
    /// Creates a `MagnificationLayout` with preallocated item buffers.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            scales: Vec::with_capacity(capacity),
            displacements: Vec::with_capacity(capacity),
            centers: Vec::with_capacity(capacity),
            total_growth: 0.0,
        }
    }

    /// Recomputes per-item scales, displacements, and centers in-place without
    /// heap allocations once buffer capacity covers `item_count`.
    pub fn compute(
        &mut self,
        item_count: usize,
        pointer_axis: Option<f64>,
        params: &CurveParams,
        alignment: Alignment,
        full_width: bool,
    ) {
        self.scales.clear();
        self.displacements.clear();
        self.centers.clear();
        self.total_growth = 0.0;

        if item_count == 0 {
            return;
        }

        let cell = params.cell_extent.max(0.0);
        let sp = params.spacing.max(0.0);
        let mag = params.magnification.clamp(0.0, 2.0);
        let rs = params.rise_spacing.clamp(0.0, 2.0);

        let Some(mouse_axis) = pointer_axis.filter(|p| p.is_finite() && mag > 0.0) else {
            for i in 0..item_count {
                let center = i as f64 * (cell + sp) + cell * 0.5;
                self.scales.push(1.0);
                self.displacements.push(0.0);
                self.centers.push(center);
            }
            return;
        };

        for i in 0..item_count {
            let orig_center = i as f64 * (cell + sp) + cell * 0.5;
            let scale = params.scale_at_distance((orig_center - mouse_axis).abs());
            self.scales.push(scale);
        }

        if rs <= 0.0 {
            for i in 0..item_count {
                let orig_center = i as f64 * (cell + sp) + cell * 0.5;
                self.displacements.push(0.0);
                self.centers.push(orig_center);
            }
            return;
        }

        let mut pos = 0.0;
        for &scale in &self.scales {
            let extent = scale * cell;
            self.centers.push(pos + extent * 0.5);
            pos += extent + sp;
        }

        let total_orig = item_count as f64 * cell + (item_count - 1) as f64 * sp;
        let raw_growth = (pos - sp) - total_orig;
        self.total_growth = raw_growth * rs;

        let shift = if full_width && alignment == Alignment::Start {
            0.0
        } else if full_width && alignment == Alignment::End {
            raw_growth
        } else {
            raw_growth * 0.5
        };

        for i in 0..item_count {
            let orig_center = i as f64 * (cell + sp) + cell * 0.5;
            let disp = (self.centers[i] - orig_center - shift) * rs;
            self.displacements.push(disp);
            self.centers[i] = orig_center + disp;
        }
    }
}

/// Computes worst-case main-axis growth (cursor centered on the dock) for static surface sizing.
pub fn max_rise_growth(item_count: usize, params: &CurveParams) -> f64 {
    let mag = params.magnification.clamp(0.0, 2.0);
    let rs = params.rise_spacing.clamp(0.0, 2.0);
    if item_count == 0 || mag <= 0.0 || rs <= 0.0 {
        return 0.0;
    }

    let cell = params.cell_extent.max(0.0);
    let sp = params.spacing.max(0.0);
    let mid = (item_count as f64 * (cell + sp) - sp) * 0.5;

    let mut total = 0.0;
    for i in 0..item_count {
        let orig_center = i as f64 * (cell + sp) + cell * 0.5;
        let scale = params.scale_at_distance((orig_center - mid).abs());
        total += (scale - 1.0) * cell;
    }
    total * rs
}

/// Computes cross-axis headroom (growth + lift + safety margin) for static layer-surface allocation.
pub fn snappy_headroom(icon_size: f64, item_padding: f64, magnification: f64) -> f64 {
    let mag = magnification.clamp(0.0, 2.0);
    if mag <= 0.0 {
        return 0.0;
    }
    let extent = icon_size.max(0.0) + item_padding.max(0.0) * 2.0;
    (mag * extent * 0.5 + mag * icon_size.max(0.0) * 0.85 + 8.0).ceil()
}

/// Computes symmetric main-axis overflow padding for static layer-surface allocation.
pub fn snappy_main_overflow(item_count: usize, params: &CurveParams) -> f64 {
    let mag = params.magnification.clamp(0.0, 2.0);
    if mag <= 0.0 {
        return 0.0;
    }
    let rise = max_rise_growth(item_count, params);
    (mag * params.cell_extent.max(0.0) * 0.5 + 8.0 + rise * 0.5).ceil() * 2.0
}

/// Analytical, frame-rate-independent critically damped spring stepper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CriticallyDampedSpring {
    value: f64,
    velocity: f64,
    omega: f64,
}

impl CriticallyDampedSpring {
    /// Creates a spring at `initial` with angular frequency `omega` (rad/s).
    pub fn new(initial: f64, omega: f64) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            omega: omega.max(0.001),
        }
    }

    /// Creates a spring parameterized by approximate settling `smooth_time_secs`.
    pub fn from_smooth_time(initial: f64, smooth_time_secs: f64) -> Self {
        let omega = 2.0 / smooth_time_secs.max(1e-4);
        Self::new(initial, omega)
    }

    /// Current spring position.
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Current spring velocity.
    pub const fn velocity(&self) -> f64 {
        self.velocity
    }

    /// Teleports the spring to `value` and zeroes velocity.
    pub fn set_value(&mut self, value: f64) {
        self.value = value;
        self.velocity = 0.0;
    }

    /// Returns `true` if the spring is within `pos_eps` and `vel_eps` of `target`.
    pub fn is_settled(&self, target: f64, pos_eps: f64, vel_eps: f64) -> bool {
        (self.value - target).abs() <= pos_eps && self.velocity.abs() <= vel_eps
    }

    /// Advances the spring toward `target` over `dt` seconds.
    ///
    /// Returns `true` while still animating, or `false` once settled (snapping
    /// `value` to `target` and zeroing `velocity`).
    pub fn step(&mut self, target: f64, dt: f64, pos_eps: f64, vel_eps: f64) -> bool {
        if dt > 0.0 && dt.is_finite() {
            let y0 = self.value - target;
            let v0 = self.velocity;
            let w = self.omega;
            let e = (-w * dt).exp();
            let c = v0 + w * y0;

            self.value = target + e * (y0 + c * dt);
            self.velocity = e * (v0 - w * c * dt);
        }

        if self.is_settled(target, pos_eps, vel_eps) {
            self.value = target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

/// Analytical, frame-rate-independent exponential damper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpDamper {
    value: f64,
    decay_rate: f64,
}

impl ExpDamper {
    /// Creates an exponential damper from a half-life in seconds.
    pub fn from_half_life(initial: f64, half_life_secs: f64) -> Self {
        Self {
            value: initial,
            decay_rate: LN_2 / half_life_secs.max(1e-5),
        }
    }

    /// Creates an exponential damper from a continuous decay rate (1/s).
    pub fn from_decay_rate(initial: f64, decay_rate: f64) -> Self {
        Self {
            value: initial,
            decay_rate: decay_rate.max(0.0),
        }
    }

    /// Current value.
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Teleports the damper to `value`.
    pub fn set_value(&mut self, value: f64) {
        self.value = value;
    }

    /// Returns `true` if `value` is within `eps` of `target`.
    pub fn is_settled(&self, target: f64, eps: f64) -> bool {
        (self.value - target).abs() <= eps
    }

    /// Advances the damper toward `target` over `dt` seconds.
    ///
    /// Returns `true` while still animating, or `false` once settled (snapping to `target`).
    pub fn step(&mut self, target: f64, dt: f64, eps: f64) -> bool {
        if dt > 0.0 && dt.is_finite() {
            let alpha = 1.0 - (-self.decay_rate * dt).exp();
            self.value += (target - self.value) * alpha;
        }

        if self.is_settled(target, eps) {
            self.value = target;
            false
        } else {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_params(curve: MagnificationCurve) -> CurveParams {
        CurveParams {
            curve,
            cell_extent: 58.0,
            spacing: 2.0,
            magnification: 0.78,
            spread: 3,
            rise_spacing: 1.0,
        }
    }

    #[test]
    fn all_curves_boundaries_monotonicity_and_no_tail_pop() {
        let curves = [
            MagnificationCurve::Gaussian,
            MagnificationCurve::Cosine,
            MagnificationCurve::Cubic,
            MagnificationCurve::Linear,
        ];

        for curve in curves {
            assert!((curve_weight(curve, 0.0) - 1.0).abs() < 1e-12);
            assert_eq!(curve_weight(curve, 1.0), 0.0);
            assert_eq!(curve_weight(curve, 1.5), 0.0);
            assert_eq!(curve_weight(curve, -1.0), 0.0);

            // Continuity near u = 1.0 (zero tail pop)
            let near_edge = curve_weight(curve, 1.0 - 1e-6);
            assert!(
                (0.0..1e-4).contains(&near_edge),
                "{curve:?} had tail pop: {near_edge}"
            );

            // Symmetry & monotonic decay on [0, 1]
            let mut prev = 1.0;
            for i in 1..=20 {
                let u = i as f64 / 20.0;
                let w_pos = curve_weight(curve, u);
                let w_neg = curve_weight(curve, -u);
                assert!((w_pos - w_neg).abs() < 1e-12);
                assert!(w_pos <= prev + 1e-12, "{curve:?} not monotonic at u={u}");
                prev = w_pos;
            }
        }
    }

    #[test]
    fn layout_empty_unset_and_zero_mag() {
        let mut layout = MagnificationLayout::with_capacity(8);
        let params = default_params(MagnificationCurve::Gaussian);

        layout.compute(0, Some(50.0), &params, Alignment::Center, false);
        assert!(layout.scales.is_empty());
        assert_eq!(layout.total_growth, 0.0);

        layout.compute(4, None, &params, Alignment::Center, false);
        assert_eq!(layout.scales, vec![1.0; 4]);
        assert_eq!(layout.displacements, vec![0.0; 4]);
        assert_eq!(layout.total_growth, 0.0);

        let mut zero_mag = params;
        zero_mag.magnification = 0.0;
        layout.compute(4, Some(90.0), &zero_mag, Alignment::Center, false);
        assert_eq!(layout.scales, vec![1.0; 4]);
        assert_eq!(layout.displacements, vec![0.0; 4]);
    }

    #[test]
    fn layout_symmetry_alignment_and_zero_reallocation() {
        let mut layout = MagnificationLayout::with_capacity(16);
        let params = default_params(MagnificationCurve::Gaussian);

        let cap_scales = layout.scales.capacity();
        let cap_disp = layout.displacements.capacity();
        let cap_centers = layout.centers.capacity();
        let ptr_scales = layout.scales.as_ptr();
        let ptr_disp = layout.displacements.as_ptr();
        let ptr_centers = layout.centers.as_ptr();

        // 5 items, pointer directly on center item (index 2)
        let n = 5;
        let center_ptr = 2.0 * (params.cell_extent + params.spacing) + params.cell_extent * 0.5;
        for step in 0..100 {
            let offset = (step as f64 - 50.0) * 0.5;
            layout.compute(
                n,
                Some(center_ptr + offset),
                &params,
                Alignment::Center,
                false,
            );
        }

        // Verify zero reallocations occurred
        assert_eq!(layout.scales.capacity(), cap_scales);
        assert_eq!(layout.displacements.capacity(), cap_disp);
        assert_eq!(layout.centers.capacity(), cap_centers);
        assert_eq!(layout.scales.as_ptr(), ptr_scales);
        assert_eq!(layout.displacements.as_ptr(), ptr_disp);
        assert_eq!(layout.centers.as_ptr(), ptr_centers);

        // Exact center symmetry
        layout.compute(n, Some(center_ptr), &params, Alignment::Center, false);
        assert!((layout.displacements[2]).abs() < 1e-9);
        assert!((layout.displacements[0] + layout.displacements[4]).abs() < 1e-9);
        assert!((layout.displacements[1] + layout.displacements[3]).abs() < 1e-9);
        assert!(layout.displacements[0] < 0.0);
        assert!(layout.displacements[4] > 0.0);
        assert!(layout.total_growth > 0.0);

        // FullWidth + Alignment::Start keeps left edge anchored (item 0 pushes rightward only)
        layout.compute(n, Some(center_ptr), &params, Alignment::Start, true);
        assert!(layout.displacements[0] >= 0.0);
        assert!(layout.displacements[4] > layout.displacements[0]);

        // FullWidth + Alignment::End keeps right edge anchored (item n-1 pushes leftward only)
        layout.compute(n, Some(center_ptr), &params, Alignment::End, true);
        assert!(layout.displacements[4] <= 0.0);
        assert!(layout.displacements[0] < layout.displacements[4]);

        // RiseSpacing = 0 suppresses displacements
        let mut no_rise = params;
        no_rise.rise_spacing = 0.0;
        layout.compute(n, Some(center_ptr), &no_rise, Alignment::Center, false);
        assert_eq!(layout.displacements, vec![0.0; n]);
        assert_eq!(layout.total_growth, 0.0);
    }

    #[test]
    fn bounding_box_helpers() {
        let params = default_params(MagnificationCurve::Gaussian);
        let headroom = snappy_headroom(48.0, 5.0, 0.78);
        assert!(headroom > 50.0);
        let overflow = snappy_main_overflow(8, &params);
        assert!(overflow > 0.0);
        assert_eq!(snappy_headroom(48.0, 5.0, 0.0), 0.0);
        assert_eq!(snappy_main_overflow(8, &CurveParams { magnification: 0.0, ..params }), 0.0);
    }

    #[test]
    fn critically_damped_spring_no_overshoot_and_timestep_independent() {
        let mut spring_60 = CriticallyDampedSpring::from_smooth_time(0.0, 0.12);
        let mut spring_120 = CriticallyDampedSpring::from_smooth_time(0.0, 0.12);

        for _ in 0..10 {
            spring_60.step(1.0, 0.016, 1e-4, 1e-4);
            assert!(spring_60.value() <= 1.0 + 1e-12);
        }
        for _ in 0..20 {
            spring_120.step(1.0, 0.008, 1e-4, 1e-4);
            assert!(spring_120.value() <= 1.0 + 1e-12);
        }

        assert!(
            (spring_60.value() - spring_120.value()).abs() < 1e-12,
            "spring differed across step sizes: {} vs {}",
            spring_60.value(),
            spring_120.value()
        );

        let mut active = true;
        for _ in 0..500 {
            active = spring_60.step(1.0, 0.016, 1e-4, 1e-4);
            if !active {
                break;
            }
        }
        assert!(!active);
        assert_eq!(spring_60.value(), 1.0);
        assert_eq!(spring_60.velocity(), 0.0);
    }

    #[test]
    fn exp_damper_half_life_and_settling() {
        let mut damper = ExpDamper::from_half_life(0.0, 0.1);
        assert!(damper.step(100.0, 0.1, 1e-3));
        assert!((damper.value() - 50.0).abs() < 1e-9);

        let mut d_fast = ExpDamper::from_half_life(0.0, 0.1);
        for _ in 0..10 {
            d_fast.step(100.0, 0.01, 1e-3);
        }
        assert!((d_fast.value() - 50.0).abs() < 1e-9);

        let mut active = true;
        for _ in 0..500 {
            active = damper.step(100.0, 0.016, 1e-3);
            if !active {
                break;
            }
        }
        assert!(!active);
        assert_eq!(damper.value(), 100.0);
    }
}
