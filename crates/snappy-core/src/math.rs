//! Pluggable magnification curves, zero-allocation layout calculation, and VSync spring dampers.

use std::f64::consts::{LN_2, PI};

use crate::config::{Alignment, MagnificationCurve};

const MAX_OMEGA: f64 = 20_000.0;
const MAX_DECAY_RATE: f64 = LN_2 / 1e-5;
const MAX_STEP_DT: f64 = 10.0;

#[inline]
fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

#[inline]
fn finite_non_neg(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

#[inline]
fn clamp_finite(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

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

    let weight = match curve {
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
    };
    weight.clamp(0.0, 1.0)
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
        let cell = finite_non_neg(self.cell_extent);
        let raw = cell * spread * 0.42;
        if raw.is_finite() { raw.max(40.0) } else { 40.0 }
    }

    /// Cutoff radius in logical pixels beyond which magnification weight is `0.0`.
    pub fn influence_radius(&self) -> f64 {
        let ir = self.sigma() * 2.8;
        if ir.is_finite() { ir } else { 40.0 * 2.8 }
    }

    /// Evaluates the curve weight `0.0..=1.0` at a raw pixel distance `dist`.
    pub fn weight_at_distance(&self, dist: f64) -> f64 {
        if !dist.is_finite() {
            return 0.0;
        }
        let ir = self.influence_radius();
        if !ir.is_finite() || ir <= 0.0 {
            return 0.0;
        }
        curve_weight(self.curve, dist / ir)
    }

    /// Evaluates the item scale factor `1.0..=(1.0 + magnification)` at pixel distance `dist`.
    pub fn scale_at_distance(&self, dist: f64) -> f64 {
        let mag = clamp_finite(self.magnification, 0.0, 2.0, 0.0);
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

        let cell = finite_non_neg(params.cell_extent);
        let sp = finite_non_neg(params.spacing);
        let mag = clamp_finite(params.magnification, 0.0, 2.0, 0.0);
        let rs = clamp_finite(params.rise_spacing, 0.0, 2.0, 0.0);

        let Some(mouse_axis) = pointer_axis.filter(|p| p.is_finite() && mag > 0.0) else {
            for i in 0..item_count {
                let center = i as f64 * (cell + sp) + cell * 0.5;
                self.scales.push(1.0);
                self.displacements.push(0.0);
                self.centers
                    .push(if center.is_finite() { center } else { 0.0 });
            }
            return;
        };

        for i in 0..item_count {
            let orig_center = i as f64 * (cell + sp) + cell * 0.5;
            let scale = if orig_center.is_finite() {
                params.scale_at_distance((orig_center - mouse_axis).abs())
            } else {
                1.0
            };
            self.scales.push(scale);
        }

        if rs <= 0.0 {
            for i in 0..item_count {
                let orig_center = i as f64 * (cell + sp) + cell * 0.5;
                self.displacements.push(0.0);
                self.centers.push(if orig_center.is_finite() {
                    orig_center
                } else {
                    0.0
                });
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
        if !pos.is_finite() || !raw_growth.is_finite() {
            self.centers.clear();
            self.displacements.clear();
            for i in 0..item_count {
                let orig_center = i as f64 * (cell + sp) + cell * 0.5;
                self.displacements.push(0.0);
                self.centers.push(if orig_center.is_finite() {
                    orig_center
                } else {
                    0.0
                });
            }
            return;
        }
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
            let disp = if disp.is_finite() { disp } else { 0.0 };
            self.displacements.push(disp);
            let shifted = orig_center + disp;
            self.centers[i] = if shifted.is_finite() { shifted } else { 0.0 };
        }
    }
}

/// Computes worst-case main-axis growth (cursor centered on the dock) for static surface sizing.
pub fn max_rise_growth(item_count: usize, params: &CurveParams) -> f64 {
    let mag = clamp_finite(params.magnification, 0.0, 2.0, 0.0);
    let rs = clamp_finite(params.rise_spacing, 0.0, 2.0, 0.0);
    if item_count == 0 || mag <= 0.0 || rs <= 0.0 {
        return 0.0;
    }

    let cell = finite_non_neg(params.cell_extent);
    let sp = finite_non_neg(params.spacing);
    let mid = (item_count as f64 * (cell + sp) - sp) * 0.5;
    if !mid.is_finite() {
        return 0.0;
    }

    let mut total = 0.0;
    for i in 0..item_count {
        let orig_center = i as f64 * (cell + sp) + cell * 0.5;
        let scale = params.scale_at_distance((orig_center - mid).abs());
        total += (scale - 1.0) * cell;
    }
    let res = total * rs;
    if res.is_finite() { res } else { 0.0 }
}

/// Computes cross-axis headroom (growth + lift + safety margin) for static layer-surface allocation.
pub fn snappy_headroom(icon_size: f64, item_padding: f64, magnification: f64) -> f64 {
    let mag = clamp_finite(magnification, 0.0, 2.0, 0.0);
    if mag <= 0.0 {
        return 0.0;
    }
    let icon = finite_non_neg(icon_size);
    let pad = finite_non_neg(item_padding);
    let extent = icon + pad * 2.0;
    let res = (mag * extent * 0.5 + mag * icon * 0.85 + 8.0).ceil();
    if res.is_finite() { res } else { 0.0 }
}

/// Computes symmetric main-axis overflow padding for static layer-surface allocation.
pub fn snappy_main_overflow(item_count: usize, params: &CurveParams) -> f64 {
    let mag = clamp_finite(params.magnification, 0.0, 2.0, 0.0);
    if item_count == 0 || mag <= 0.0 {
        return 0.0;
    }
    let cell = finite_non_neg(params.cell_extent);
    let rise = max_rise_growth(item_count, params);
    let res = (mag * cell * 0.5 + 8.0 + rise * 0.5).ceil() * 2.0;
    if res.is_finite() { res } else { 0.0 }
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
            value: finite_or(initial, 0.0),
            velocity: 0.0,
            omega: if omega.is_finite() {
                omega.clamp(0.001, MAX_OMEGA)
            } else {
                MAX_OMEGA
            },
        }
    }

    /// Creates a spring parameterized by approximate settling `smooth_time_secs`.
    pub fn from_smooth_time(initial: f64, smooth_time_secs: f64) -> Self {
        let st = if smooth_time_secs.is_finite() {
            smooth_time_secs.max(1e-4)
        } else {
            1e-4
        };
        let omega = (2.0 / st).clamp(0.001, MAX_OMEGA);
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
        self.value = finite_or(value, 0.0);
        self.velocity = 0.0;
    }

    /// Returns `true` if the spring is within `pos_eps` and `vel_eps` of `target`.
    pub fn is_settled(&self, target: f64, pos_eps: f64, vel_eps: f64) -> bool {
        if !target.is_finite() || !self.value.is_finite() || !self.velocity.is_finite() {
            return false;
        }
        let pe = finite_non_neg(pos_eps);
        let ve = finite_non_neg(vel_eps);
        (self.value - target).abs() <= pe && self.velocity.abs() <= ve
    }

    /// Advances the spring toward `target` over `dt` seconds.
    ///
    /// Returns `true` while still animating, or `false` once settled (snapping
    /// `value` to `target` and zeroing `velocity`).
    pub fn step(&mut self, target: f64, dt: f64, pos_eps: f64, vel_eps: f64) -> bool {
        if !target.is_finite() {
            if !self.value.is_finite() {
                self.value = 0.0;
            }
            self.velocity = 0.0;
            return false;
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }

        if dt > 0.0 && dt.is_finite() {
            let clamped_dt = dt.min(MAX_STEP_DT);
            let w = self.omega;
            let prod = w * clamped_dt;
            // exp(-50) < 2e-22 is far below f64 precision; snap directly to avoid 0.0 * Inf = NaN.
            if prod > 50.0 {
                self.value = target;
                self.velocity = 0.0;
                return false;
            }
            let y0 = self.value - target;
            let v0 = self.velocity;
            let e = (-prod).exp();
            let c = v0 + w * y0;

            self.value = target + e * (y0 + c * clamped_dt);
            self.velocity = e * (v0 - w * c * clamped_dt);

            if !self.value.is_finite() || !self.velocity.is_finite() {
                self.value = target;
                self.velocity = 0.0;
                return false;
            }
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
        let hl = if half_life_secs.is_finite() {
            half_life_secs.max(1e-5)
        } else {
            1e-5
        };
        Self {
            value: finite_or(initial, 0.0),
            decay_rate: (LN_2 / hl).clamp(0.0, MAX_DECAY_RATE),
        }
    }

    /// Creates an exponential damper from a continuous decay rate (1/s).
    pub fn from_decay_rate(initial: f64, decay_rate: f64) -> Self {
        let rate = if decay_rate.is_finite() {
            decay_rate.clamp(0.0, MAX_DECAY_RATE)
        } else if decay_rate.is_infinite() && decay_rate.is_sign_positive() {
            MAX_DECAY_RATE
        } else {
            0.0
        };
        Self {
            value: finite_or(initial, 0.0),
            decay_rate: rate,
        }
    }

    /// Current value.
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Teleports the damper to `value`.
    pub fn set_value(&mut self, value: f64) {
        self.value = finite_or(value, 0.0);
    }

    /// Returns `true` if `value` is within `eps` of `target`.
    pub fn is_settled(&self, target: f64, eps: f64) -> bool {
        if !target.is_finite() || !self.value.is_finite() {
            return false;
        }
        let eps = finite_non_neg(eps);
        (self.value - target).abs() <= eps
    }

    /// Advances the damper toward `target` over `dt` seconds.
    ///
    /// Returns `true` while still animating, or `false` once settled (snapping to `target`).
    pub fn step(&mut self, target: f64, dt: f64, eps: f64) -> bool {
        if !target.is_finite() {
            if !self.value.is_finite() {
                self.value = 0.0;
            }
            return false;
        }
        if !self.value.is_finite() {
            self.value = target;
            return false;
        }

        if dt > 0.0 && dt.is_finite() {
            let clamped_dt = dt.min(MAX_STEP_DT);
            let prod = self.decay_rate * clamped_dt;
            if prod > 50.0 {
                self.value = target;
                return false;
            }
            let alpha = 1.0 - (-prod).exp();
            self.value += (target - self.value) * alpha;
            if !self.value.is_finite() {
                self.value = target;
                return false;
            }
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
        assert_eq!(
            snappy_main_overflow(
                8,
                &CurveParams {
                    magnification: 0.0,
                    ..params
                }
            ),
            0.0
        );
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

    #[test]
    fn guards_non_finite_and_extreme_inputs() {
        for curve in [
            MagnificationCurve::Gaussian,
            MagnificationCurve::Cosine,
            MagnificationCurve::Cubic,
            MagnificationCurve::Linear,
        ] {
            assert_eq!(curve_weight(curve, f64::NAN), 0.0);
            assert_eq!(curve_weight(curve, f64::INFINITY), 0.0);
            assert_eq!(curve_weight(curve, f64::NEG_INFINITY), 0.0);
        }

        let bad_params = CurveParams {
            curve: MagnificationCurve::Gaussian,
            cell_extent: f64::NAN,
            spacing: f64::INFINITY,
            magnification: f64::NAN,
            spread: 0,
            rise_spacing: f64::INFINITY,
        };
        assert!(bad_params.sigma().is_finite());
        assert!(bad_params.influence_radius().is_finite());
        assert_eq!(bad_params.weight_at_distance(f64::NAN), 0.0);
        assert_eq!(bad_params.scale_at_distance(f64::INFINITY), 1.0);
        assert_eq!(snappy_headroom(f64::NAN, f64::INFINITY, f64::NAN), 0.0);
        assert_eq!(
            snappy_headroom(256.0, 12.0, 2.0),
            snappy_headroom(256.0, 12.0, 9.0)
        );
        assert_eq!(
            snappy_main_overflow(0, &default_params(MagnificationCurve::Linear)),
            0.0
        );
        assert_eq!(snappy_main_overflow(4, &bad_params), 0.0);

        // Single-item layout across all alignments and full_width combinations + extreme params.
        let mut layout = MagnificationLayout::with_capacity(4);
        for &cell in &[8.0, 256.0] {
            for &mag in &[0.0, 2.0] {
                for &rs in &[0.0, 2.0] {
                    let p = CurveParams {
                        curve: MagnificationCurve::Cubic,
                        cell_extent: cell,
                        spacing: 2.0,
                        magnification: mag,
                        spread: 3,
                        rise_spacing: rs,
                    };
                    for alignment in [Alignment::Start, Alignment::Center, Alignment::End] {
                        for full_width in [false, true] {
                            layout.compute(1, Some(cell * 0.5), &p, alignment, full_width);
                            assert_eq!(layout.scales.len(), 1);
                            assert!(layout.scales[0].is_finite());
                            assert!(layout.displacements[0].is_finite());
                            assert!(layout.centers[0].is_finite());
                            assert!(layout.total_growth.is_finite());
                        }
                    }
                }
            }
        }

        // Non-finite pointer_axis falls back cleanly to unmagnified layout.
        let p = default_params(MagnificationCurve::Gaussian);
        for bad_ptr in [Some(f64::NAN), Some(f64::INFINITY), Some(f64::NEG_INFINITY)] {
            layout.compute(3, bad_ptr, &p, Alignment::Center, false);
            assert_eq!(layout.scales, vec![1.0; 3]);
            assert_eq!(layout.displacements, vec![0.0; 3]);
        }
    }

    #[test]
    fn spring_and_damper_handle_dt_spikes_and_non_finite_inputs() {
        // Negative / zero / NaN / Inf dt never produces NaN or advances out of bounds.
        let mut s = CriticallyDampedSpring::from_smooth_time(0.25, 0.12);
        assert!(s.step(1.0, 0.0, 1e-4, 1e-4));
        assert_eq!(s.value(), 0.25);
        assert!(s.step(1.0, -0.5, 1e-4, 1e-4));
        assert_eq!(s.value(), 0.25);
        assert!(s.step(1.0, f64::NAN, 1e-4, 1e-4));
        assert_eq!(s.value(), 0.25);
        assert!(s.step(1.0, f64::INFINITY, 1e-4, 1e-4));
        assert_eq!(s.value(), 0.25);
        assert!(s.step(1.0, f64::NEG_INFINITY, 1e-4, 1e-4));
        assert_eq!(s.value(), 0.25);

        // Extreme multi-second dt spike settles cleanly without 0.0 * Inf = NaN.
        assert!(!s.step(1.0, 100.0, 1e-4, 1e-4));
        assert_eq!(s.value(), 1.0);
        assert_eq!(s.velocity(), 0.0);

        // smooth_time <= 0 or NaN snaps cleanly and never yields NaN.
        for bad_st in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut snap_spring = CriticallyDampedSpring::from_smooth_time(0.0, bad_st);
            assert!(!snap_spring.step(1.0, 0.016, 1e-4, 1e-4));
            assert_eq!(snap_spring.value(), 1.0);
            assert_eq!(snap_spring.velocity(), 0.0);
        }

        // Non-finite current/target stay finite.
        let mut nan_spring = CriticallyDampedSpring::new(f64::NAN, f64::NAN);
        assert_eq!(nan_spring.value(), 0.0);
        assert!(!nan_spring.step(f64::NAN, 0.016, 1e-4, 1e-4));
        assert!(nan_spring.value().is_finite());

        // ExpDamper edge cases.
        let mut d = ExpDamper::from_half_life(0.0, -0.5);
        assert!(!d.step(50.0, 0.016, 1e-3));
        assert_eq!(d.value(), 50.0);

        let mut d2 = ExpDamper::from_half_life(10.0, 0.1);
        assert!(d2.step(50.0, 0.0, 1e-3));
        assert_eq!(d2.value(), 10.0);
        assert!(d2.step(50.0, f64::NAN, 1e-3));
        assert_eq!(d2.value(), 10.0);
        assert!(d2.step(50.0, f64::INFINITY, 1e-3));
        assert_eq!(d2.value(), 10.0);
        assert!(!d2.step(50.0, 100.0, 1e-3));
        assert_eq!(d2.value(), 50.0);

        let mut d_nan = ExpDamper::from_decay_rate(f64::INFINITY, f64::NAN);
        assert_eq!(d_nan.value(), 0.0);
        assert!(!d_nan.step(f64::INFINITY, 0.016, 1e-3));
        assert!(d_nan.value().is_finite());
    }
}
