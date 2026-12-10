//! Material 3 Expressive GSK GPU Slider Widget paired with inline editable numeric inputs.

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, pango};

use crate::canvas::{
    TextAlign, draw_pango_text, fill_circle, fill_rounded_rect, stroke_line, stroke_rounded_rect,
};
use crate::controller::AppController;
use crate::model::NumericField;
use crate::theme::{Palette, rgba_with_alpha};

const TRACK_HEIGHT: f32 = 14.0;
const TRACK_RADIUS: f32 = 7.0;
const THUMB_WIDTH: f32 = 4.0;
const THUMB_HEIGHT: f32 = 26.0;
const THUMB_RADIUS: f32 = 2.0;
const SPLIT_GAP_HALF: f32 = 4.0;
const TRACK_PAD_X: f32 = 10.0;
const DEFAULT_SLIDER_HEIGHT: i32 = 54;
const COMPACT_SLIDER_HEIGHT: i32 = 44;

/// Clamps and normalizes `value` cleanly into `0.0..=1.0`.
pub fn clamp_ratio(value: f64, min: f64, max: f64) -> f32 {
    if !value.is_finite() || !min.is_finite() || !max.is_finite() || max <= min {
        return 0.0;
    }
    ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
}

/// Snaps `value` to nearest `step` within `min..=max` without float precision drift.
pub fn quantize_value(value: f64, min: f64, max: f64, step: f64) -> f64 {
    if !value.is_finite() || !min.is_finite() || !max.is_finite() || max <= min {
        return min;
    }
    let clamped = value.clamp(min, max);
    if !step.is_finite() || step <= 0.0 {
        return clamped;
    }
    let steps = ((clamped - min) / step).round();
    let quantized = (min + steps * step).clamp(min, max);
    if step >= 1.0 {
        quantized.round()
    } else {
        (quantized * 1000.0).round() / 1000.0
    }
}

struct SliderInner {
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    enabled: bool,
    compact: bool,
    tick_count: Option<u32>,
    min_label: String,
    max_label: String,
    value_bubble: String,
    accent: gdk::RGBA,
    palette: Palette,
    visual_ratio: f32,
    hovered: bool,
    dragging: bool,
    last_frame_us: Option<i64>,
    tick_id: Option<gtk4::TickCallbackId>,
    on_change: Option<Box<dyn Fn(f64)>>,
}

impl Default for SliderInner {
    fn default() -> Self {
        Self {
            min: 0.0,
            max: 100.0,
            step: 1.0,
            value: 0.0,
            enabled: true,
            compact: false,
            tick_count: None,
            min_label: String::new(),
            max_label: String::new(),
            value_bubble: String::new(),
            accent: Palette::DARK.primary,
            palette: Palette::DARK,
            visual_ratio: 0.0,
            hovered: false,
            dragging: false,
            last_frame_us: None,
            tick_id: None,
            on_change: None,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct M3SliderWidget {
        pub(super) inner: RefCell<SliderInner>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for M3SliderWidget {
        const NAME: &'static str = "SnappyM3SliderWidget";
        type Type = super::M3SliderWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for M3SliderWidget {}

    impl WidgetImpl for M3SliderWidget {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let st = self.inner.borrow();
            match orientation {
                gtk4::Orientation::Horizontal => (140, 230, -1, -1),
                gtk4::Orientation::Vertical => {
                    let h = if st.compact {
                        COMPACT_SLIDER_HEIGHT
                    } else {
                        DEFAULT_SLIDER_HEIGHT
                    };
                    (h, h, -1, -1)
                }
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w <= 4.0 || h <= 4.0 {
                return;
            }
            self.obj().draw_snapshot(snapshot, w, h);
        }
    }
}

glib::wrapper! {
    /// Custom GTK4 GPU-drawn Material 3 Expressive slider widget.
    pub struct M3SliderWidget(ObjectSubclass<imp::M3SliderWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl M3SliderWidget {
    pub fn new(min: f64, max: f64, step: f64, initial: f64, palette: Palette) -> Self {
        let obj: Self = glib::Object::new();
        {
            let mut st = obj.imp().inner.borrow_mut();
            st.min = min;
            st.max = max;
            st.step = step;
            st.value = initial.clamp(min, max);
            st.accent = palette.primary;
            st.palette = palette;
            st.visual_ratio = clamp_ratio(st.value, min, max);
        }
        obj.init_controllers();
        obj
    }

    pub fn set_compact(&self, compact: bool) {
        self.imp().inner.borrow_mut().compact = compact;
        self.queue_resize();
        self.queue_draw();
    }

    pub fn set_tick_count(&self, ticks: Option<u32>) {
        self.imp().inner.borrow_mut().tick_count = ticks;
        self.queue_draw();
    }

    pub fn set_labels(&self, min_label: String, max_label: String, bubble: String) {
        let mut st = self.imp().inner.borrow_mut();
        st.min_label = min_label;
        st.max_label = max_label;
        st.value_bubble = bubble;
        drop(st);
        self.queue_draw();
    }

    pub fn set_palette(&self, palette: Palette, accent: Option<gdk::RGBA>) {
        let mut st = self.imp().inner.borrow_mut();
        st.palette = palette;
        st.accent = accent.unwrap_or(palette.primary);
        drop(st);
        self.queue_draw();
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut st = self.imp().inner.borrow_mut();
        if st.enabled != enabled {
            st.enabled = enabled;
            if !enabled {
                st.hovered = false;
                st.dragging = false;
            }
            drop(st);
            self.set_cursor_from_name(None);
            self.queue_draw();
        }
    }

    /// Updates value programmatically, smoothly easing the visual thumb when idle.
    pub fn set_value(&self, value: f64, bubble: String) {
        let needs_anim = {
            let mut st = self.imp().inner.borrow_mut();
            st.value = value.clamp(st.min, st.max);
            st.value_bubble = bubble;
            let target = clamp_ratio(st.value, st.min, st.max);
            if st.dragging || !st.enabled {
                st.visual_ratio = target;
                false
            } else {
                (target - st.visual_ratio).abs() > 0.002
            }
        };

        if needs_anim {
            self.ensure_tick_callback();
        }
        self.queue_draw();
    }

    pub fn connect_changed(&self, f: impl Fn(f64) + 'static) {
        self.imp().inner.borrow_mut().on_change = Some(Box::new(f));
    }

    fn track_geom(&self, w: f32, h: f32) -> (f32, f32, f32) {
        let compact = self.imp().inner.borrow().compact;
        let track_x = TRACK_PAD_X;
        let track_w = (w - TRACK_PAD_X * 2.0).max(20.0);
        let center_y = if compact {
            h * 0.50
        } else {
            (h * 0.56).clamp(TRACK_HEIGHT, h - 14.0)
        };
        (track_x, track_w, center_y)
    }

    fn value_from_x(&self, x: f32) -> f64 {
        let w = self.width() as f32;
        let (track_x, track_w, _) = self.track_geom(w, self.height() as f32);
        let st = self.imp().inner.borrow();
        let ratio = f64::from(((x - track_x) / track_w).clamp(0.0, 1.0));
        let raw = st.min + ratio * (st.max - st.min);
        quantize_value(raw, st.min, st.max, st.step)
    }

    fn init_controllers(&self) {
        let motion = gtk4::EventControllerMotion::new();
        let w_enter = self.clone();
        motion.connect_enter(move |_, _, _| {
            let enabled = {
                let mut st = w_enter.imp().inner.borrow_mut();
                if st.enabled {
                    st.hovered = true;
                }
                st.enabled
            };
            if enabled {
                w_enter.set_cursor_from_name(Some("pointer"));
                w_enter.queue_draw();
            }
        });

        let w_leave = self.clone();
        motion.connect_leave(move |_| {
            let dragging = {
                let mut st = w_leave.imp().inner.borrow_mut();
                if !st.dragging {
                    st.hovered = false;
                }
                st.dragging
            };
            if !dragging {
                w_leave.set_cursor_from_name(None);
                w_leave.queue_draw();
            }
        });
        self.add_controller(motion);

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);

        let w_beg = self.clone();
        drag.connect_drag_begin(move |_, x, _| {
            let enabled = w_beg.imp().inner.borrow().enabled;
            if !enabled {
                return;
            }
            let next_val = w_beg.value_from_x(x as f32);
            let next_ratio = {
                let st = w_beg.imp().inner.borrow();
                clamp_ratio(next_val, st.min, st.max)
            };
            {
                let mut st = w_beg.imp().inner.borrow_mut();
                st.dragging = true;
                st.hovered = true;
                st.value = next_val;
                st.visual_ratio = next_ratio;
            }
            w_beg.set_cursor_from_name(Some("grabbing"));
            w_beg.emit_changed(next_val);
            w_beg.queue_draw();
        });

        let w_upd = self.clone();
        drag.connect_drag_update(move |gesture, dx, _| {
            let enabled = w_upd.imp().inner.borrow().enabled;
            if !enabled {
                return;
            }
            let Some((start_x, _)) = gesture.start_point() else {
                return;
            };
            let next_val = w_upd.value_from_x((start_x + dx) as f32);
            let (changed, next_ratio) = {
                let st = w_upd.imp().inner.borrow();
                (
                    (st.value - next_val).abs() > 1e-9,
                    clamp_ratio(next_val, st.min, st.max),
                )
            };
            if changed {
                {
                    let mut st = w_upd.imp().inner.borrow_mut();
                    st.value = next_val;
                    st.visual_ratio = next_ratio;
                }
                w_upd.emit_changed(next_val);
                w_upd.queue_draw();
            }
        });

        let w_end = self.clone();
        drag.connect_drag_end(move |_, _, _| {
            let enabled = {
                let mut st = w_end.imp().inner.borrow_mut();
                st.dragging = false;
                st.enabled
            };
            w_end.set_cursor_from_name(if enabled { Some("pointer") } else { None });
            w_end.queue_draw();
        });

        self.add_controller(drag);
    }

    fn emit_changed(&self, val: f64) {
        let has_cb = self.imp().inner.borrow().on_change.is_some();
        if !has_cb {
            return;
        }
        // Take callback temporarily so we never hold RefCell borrow across handler execution.
        let cb = self.imp().inner.borrow_mut().on_change.take();
        if let Some(ref f) = cb {
            f(val);
        }
        let mut st = self.imp().inner.borrow_mut();
        if st.on_change.is_none() {
            st.on_change = cb;
        }
    }

    fn ensure_tick_callback(&self) {
        if self.imp().inner.borrow().tick_id.is_some() {
            return;
        }
        let id = self.add_tick_callback(|widget, clock| {
            let Some(slider) = widget.downcast_ref::<M3SliderWidget>() else {
                return glib::ControlFlow::Break;
            };
            let now_us = clock.frame_time();
            let mut st = slider.imp().inner.borrow_mut();
            let target = clamp_ratio(st.value, st.min, st.max);
            if st.dragging || !st.enabled {
                st.visual_ratio = target;
                st.last_frame_us = None;
                st.tick_id = None;
                slider.queue_draw();
                return glib::ControlFlow::Break;
            }

            let dt = st
                .last_frame_us
                .map(|prev| ((now_us - prev).max(0) as f32) / 1_000_000.0)
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.05);
            st.last_frame_us = Some(now_us);

            let diff = target - st.visual_ratio;
            if diff.abs() <= 0.002 {
                st.visual_ratio = target;
                st.last_frame_us = None;
                st.tick_id = None;
                drop(st);
                slider.queue_draw();
                return glib::ControlFlow::Break;
            }

            let alpha = 1.0 - (-dt * 20.0).exp();
            let next = st.visual_ratio + diff * alpha;
            let done = (target - next).abs() <= 0.002;
            st.visual_ratio = if done { target } else { next };
            if done {
                st.last_frame_us = None;
                st.tick_id = None;
            }
            drop(st);
            slider.queue_draw();
            if done {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        self.imp().inner.borrow_mut().tick_id = Some(id);
    }

    fn resolved_tick_count(st: &SliderInner) -> u32 {
        if let Some(count) = st.tick_count {
            return count.clamp(2, 16);
        }
        if st.step > 0.0 {
            let ticks = ((st.max - st.min) / st.step).round();
            if (2.0..=12.0).contains(&ticks) {
                return ticks as u32 + 1;
            }
        }
        7
    }

    fn draw_snapshot(&self, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
        let (track_x, track_w, center_y) = self.track_geom(w, h);
        let st = self.imp().inner.borrow();
        let p = st.palette;
        let track_y = center_y - TRACK_HEIGHT * 0.5;
        let ratio = if st.dragging || !st.enabled {
            clamp_ratio(st.value, st.min, st.max)
        } else {
            st.visual_ratio
        };
        let thumb_x = track_x + ratio * track_w;

        let active_col = if st.enabled {
            st.accent
        } else {
            rgba_with_alpha(p.text_muted, 0.45)
        };
        let inactive_col = if st.enabled {
            p.surface_highest
        } else {
            p.surface_high
        };
        let thumb_col = if st.enabled { st.accent } else { p.text_muted };

        // 1. Active left track segment (ends 4 px before thumb center X)
        let left_w = (thumb_x - SPLIT_GAP_HALF - track_x).max(0.0);
        if left_w > 0.5 {
            let r = graphene::Rect::new(track_x, track_y, left_w, TRACK_HEIGHT);
            fill_rounded_rect(snapshot, &r, TRACK_RADIUS, &active_col);
        }

        // 2. Inactive right track segment (starts 4 px after thumb center X)
        let track_right = track_x + track_w;
        let right_start = (thumb_x + SPLIT_GAP_HALF).min(track_right);
        let right_w = (track_right - right_start).max(0.0);
        if right_w > 0.5 {
            let r = graphene::Rect::new(right_start, track_y, right_w, TRACK_HEIGHT);
            fill_rounded_rect(snapshot, &r, TRACK_RADIUS, &inactive_col);
            stroke_rounded_rect(snapshot, &r, TRACK_RADIUS, 1.0, &p.outline_variant);
        }

        // 3. Embedded tick dots (3 px diameter) + subtle 3 px hairline ticks beneath track
        let dot_count = Self::resolved_tick_count(&st);
        if dot_count >= 2 {
            let inset_start = track_x + TRACK_RADIUS;
            let inset_span = (track_w - TRACK_RADIUS * 2.0).max(0.0);
            let tick_y_top = track_y + TRACK_HEIGHT + 2.0;
            let tick_y_bot = tick_y_top + 3.0;
            let hairline_col = rgba_with_alpha(p.outline, 0.55);

            for i in 0..dot_count {
                let t = i as f32 / (dot_count - 1) as f32;
                let dot_x = inset_start + t * inset_span;
                stroke_line(
                    snapshot,
                    dot_x,
                    tick_y_top,
                    dot_x,
                    tick_y_bot,
                    1.0,
                    &hairline_col,
                    None,
                );

                if (dot_x - thumb_x).abs() <= 5.0 {
                    continue;
                }
                let dot_col = if dot_x < thumb_x {
                    rgba_with_alpha(p.on_primary, 0.55)
                } else {
                    p.outline
                };
                fill_circle(snapshot, dot_x, center_y, 1.5, &dot_col);
            }
        }

        // 4. Vertical capsule thumb (4 × 26 px)
        let thumb_rect = graphene::Rect::new(
            thumb_x - THUMB_WIDTH * 0.5,
            center_y - THUMB_HEIGHT * 0.5,
            THUMB_WIDTH,
            THUMB_HEIGHT,
        );
        fill_rounded_rect(snapshot, &thumb_rect, THUMB_RADIUS, &thumb_col);

        // 5. Min/Max endpoint labels beneath track (non-compact sliders)
        let widget = self.upcast_ref::<gtk4::Widget>();
        if !st.compact {
            let label_y = center_y + THUMB_HEIGHT * 0.5 + 1.0;
            let endpoint_col = rgba_with_alpha(p.text_muted, 0.72);
            if !st.min_label.is_empty() {
                draw_pango_text(
                    widget,
                    snapshot,
                    &st.min_label,
                    track_x,
                    label_y,
                    9.5,
                    pango::Weight::Normal,
                    false,
                    TextAlign::Start,
                    TextAlign::Start,
                    &endpoint_col,
                );
            }
            if !st.max_label.is_empty() {
                draw_pango_text(
                    widget,
                    snapshot,
                    &st.max_label,
                    track_right,
                    label_y,
                    9.5,
                    pango::Weight::Normal,
                    false,
                    TextAlign::End,
                    TextAlign::Start,
                    &endpoint_col,
                );
            }
        }

        // 6. Floating value indicator pill above thumb while hovered or dragging
        if st.enabled && (st.hovered || st.dragging) && !st.value_bubble.is_empty() {
            let layout = widget.create_pango_layout(Some(&st.value_bubble));
            let mut font_desc = pango::FontDescription::new();
            font_desc.set_family("sans");
            font_desc.set_weight(pango::Weight::Semibold);
            font_desc.set_absolute_size(10.5 * f64::from(pango::SCALE));
            layout.set_font_description(Some(&font_desc));
            let (_, logical) = layout.pixel_extents();

            let bubble_w = (logical.width() as f32 + 12.0).clamp(32.0, 86.0);
            let bubble_h = 20.0;
            let bubble_x = (thumb_x - bubble_w * 0.5).clamp(2.0, (w - bubble_w - 2.0).max(2.0));
            let bubble_y = (center_y - THUMB_HEIGHT * 0.5 - bubble_h - 4.0).max(0.5);
            let bubble_rect = graphene::Rect::new(bubble_x, bubble_y, bubble_w, bubble_h);

            fill_rounded_rect(snapshot, &bubble_rect, 10.0, &st.accent);
            draw_pango_text(
                widget,
                snapshot,
                &st.value_bubble,
                bubble_x + bubble_w * 0.5,
                bubble_y + bubble_h * 0.5,
                10.5,
                pango::Weight::Semibold,
                false,
                TextAlign::Center,
                TextAlign::Center,
                &p.on_primary,
            );
        }
    }
}

fn format_u32_bubble(value: u32, zero_label: Option<&'static str>, unit: &str) -> String {
    if value == 0
        && let Some(zl) = zero_label
    {
        return zl.to_string();
    }
    if unit.is_empty() {
        value.to_string()
    } else if unit == "×" {
        format!("{value}{unit}")
    } else {
        format!("{value} {unit}")
    }
}

fn format_f64_bubble(value: f64, decimals: usize, unit: &str) -> String {
    if unit.is_empty() {
        format!("{value:.decimals$}")
    } else if unit == "×" {
        format!("{value:.decimals$}{unit}")
    } else {
        format!("{value:.decimals$} {unit}")
    }
}

/// Complete preference row pairing an `M3SliderWidget` with an inline editable `gtk4::Entry`.
pub struct SliderRowU32 {
    root: gtk4::Box,
    title_lbl: gtk4::Label,
    slider: M3SliderWidget,
    entry: gtk4::Entry,
    zero_label: Option<&'static str>,
    unit: &'static str,
    min: u32,
    max: u32,
}

impl SliderRowU32 {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ctrl: &AppController,
        title: &str,
        subtitle: &str,
        range: std::ops::RangeInclusive<u32>,
        step: u32,
        initial: u32,
        zero_label: Option<&'static str>,
        unit: &'static str,
        initial_text: &str,
        enabled: bool,
        on_slide: impl Fn(u32) + 'static,
        on_try_input: impl Fn(&str) -> bool + 'static,
        on_commit: impl Fn(&str) -> (u32, String) + 'static,
    ) -> Self {
        let min_u = *range.start();
        let max_u = *range.end();
        let clamped = initial.clamp(min_u, max_u);
        let min_lbl = if min_u == 0
            && let Some(zl) = zero_label
        {
            zl.to_string()
        } else {
            min_u.to_string()
        };

        let p = ctrl.palette();
        let slider = M3SliderWidget::new(
            f64::from(min_u),
            f64::from(max_u),
            f64::from(step.max(1)),
            f64::from(clamped),
            p,
        );
        slider.set_labels(
            min_lbl,
            max_u.to_string(),
            format_u32_bubble(clamped, zero_label, unit),
        );
        slider.set_enabled(enabled);
        slider.set_width_request(230);
        slider.set_valign(gtk4::Align::Center);

        let entry = gtk4::Entry::new();
        entry.set_text(initial_text);
        gtk4::prelude::EditableExt::set_alignment(&entry, 1.0);
        gtk4::prelude::EditableExt::set_width_chars(&entry, 5);
        gtk4::prelude::EditableExt::set_max_width_chars(&entry, 6);
        entry.set_width_request(64);
        entry.set_sensitive(enabled);
        entry.set_valign(gtk4::Align::Center);
        entry.add_css_class("numeric-entry");

        let right = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        right.set_valign(gtk4::Align::Center);
        right.append(&slider);
        right.append(&entry);
        if !unit.is_empty() {
            let unit_lbl = gtk4::Label::new(Some(unit));
            unit_lbl.set_xalign(0.0);
            unit_lbl.set_width_request(34);
            unit_lbl.add_css_class("muted-label");
            right.append(&unit_lbl);
        }

        let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        labels.set_hexpand(true);
        labels.set_valign(gtk4::Align::Center);
        let title_lbl = gtk4::Label::new(Some(title));
        title_lbl.set_xalign(0.0);
        title_lbl.add_css_class("row-title");
        labels.append(&title_lbl);
        if !subtitle.is_empty() {
            let sub_lbl = gtk4::Label::new(Some(subtitle));
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_wrap(true);
            sub_lbl.add_css_class("row-subtitle");
            labels.append(&sub_lbl);
        }

        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        root.set_hexpand(true);
        root.set_margin_top(10);
        root.set_margin_bottom(10);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.append(&labels);
        root.append(&right);

        // Slider -> model & entry
        let ctrl_s = ctrl.clone();
        let entry_s = entry.clone();
        slider.connect_changed(move |val| {
            if !ctrl_s.is_syncing() {
                let u = val.round().clamp(f64::from(min_u), f64::from(max_u)) as u32;
                on_slide(u);
                ctrl_s.with_syncing(|| {
                    entry_s.remove_css_class("invalid");
                    entry_s.set_text(&u.to_string());
                });
            }
        });

        // Typing -> live validation
        let ctrl_e = ctrl.clone();
        let slider_e = slider.clone();
        entry.connect_changed(move |e| {
            if ctrl_e.is_syncing() {
                return;
            }
            let raw = e.text().to_string();
            if on_try_input(&raw) {
                e.remove_css_class("invalid");
                if let Ok(parsed) = raw.trim().parse::<u32>() {
                    let c = parsed.clamp(min_u, max_u);
                    slider_e.set_value(f64::from(c), format_u32_bubble(c, zero_label, unit));
                }
            } else {
                e.add_css_class("invalid");
            }
        });

        // Commit on Enter or Focus-Out
        let on_commit = std::rc::Rc::new(on_commit);
        let commit_fn = {
            let ctrl_c = ctrl.clone();
            let slider_c = slider.clone();
            let entry_c = entry.clone();
            let cb = std::rc::Rc::clone(&on_commit);
            move || {
                let (val, formatted) = cb(entry_c.text().as_str());
                let c = val.clamp(min_u, max_u);
                ctrl_c.with_syncing(|| {
                    entry_c.remove_css_class("invalid");
                    if entry_c.text().as_str() != formatted {
                        entry_c.set_text(&formatted);
                    }
                    slider_c.set_value(f64::from(c), format_u32_bubble(c, zero_label, unit));
                });
            }
        };

        let commit_act = commit_fn.clone();
        entry.connect_activate(move |_| commit_act());

        let focus = gtk4::EventControllerFocus::new();
        focus.connect_leave(move |_| commit_fn());
        entry.add_controller(focus);

        Self {
            root,
            title_lbl,
            slider,
            entry,
            zero_label,
            unit,
            min: min_u,
            max: max_u,
        }
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Convenience constructor bound to a `NumericField` on `AppController`.
    #[allow(clippy::too_many_arguments)]
    pub fn for_field(
        ctrl: &AppController,
        field: NumericField,
        title: &str,
        subtitle: &str,
        range: std::ops::RangeInclusive<u32>,
        step: u32,
        zero_label: Option<&'static str>,
        enabled: bool,
        initial: u32,
        on_slide: impl Fn(&mut crate::model::SettingsModel, u32) + 'static,
    ) -> Self {
        let initial_text = ctrl.with_model(|m| field.format_input(&m.config));
        let min_u = *range.start();
        let max_u = *range.end();
        Self::new(
            ctrl,
            title,
            subtitle,
            range,
            step,
            initial,
            zero_label,
            field.unit(),
            &initial_text,
            enabled,
            {
                let c = ctrl.clone();
                move |v| c.mutate_config(|m| on_slide(m, v))
            },
            {
                let c = ctrl.clone();
                move |raw| c.try_apply_numeric(field, raw)
            },
            {
                let c = ctrl.clone();
                move |raw| {
                    let formatted = c.commit_numeric(field, raw);
                    let parsed = formatted
                        .trim()
                        .parse::<u32>()
                        .unwrap_or(min_u)
                        .clamp(min_u, max_u);
                    (parsed, formatted)
                }
            },
        )
    }

    pub fn sync(
        &self,
        ctrl: &AppController,
        value: u32,
        text: &str,
        enabled: bool,
        palette: Palette,
    ) {
        let clamped = value.clamp(self.min, self.max);
        self.slider.set_palette(palette, None);
        self.slider.set_enabled(enabled);
        self.slider.set_value(
            f64::from(clamped),
            format_u32_bubble(clamped, self.zero_label, self.unit),
        );
        self.entry.set_sensitive(enabled);
        self.title_lbl.set_opacity(if enabled { 1.0 } else { 0.55 });
        if !self.entry.has_focus() {
            ctrl.with_syncing(|| {
                self.entry.remove_css_class("invalid");
                if self.entry.text().as_str() != text {
                    self.entry.set_text(text);
                }
            });
        }
    }
}

/// Complete preference row pairing an `M3SliderWidget` with an inline float `gtk4::Entry`.
pub struct SliderRowF64 {
    root: gtk4::Box,
    title_lbl: gtk4::Label,
    slider: M3SliderWidget,
    entry: gtk4::Entry,
    decimals: usize,
    unit: &'static str,
    min: f64,
    max: f64,
}

impl SliderRowF64 {
    /// Convenience constructor bound to a float `NumericField` on `AppController`.
    #[allow(clippy::too_many_arguments)]
    pub fn for_field(
        ctrl: &AppController,
        field: NumericField,
        title: &str,
        subtitle: &str,
        range: std::ops::RangeInclusive<f64>,
        step: f64,
        initial: f64,
        decimals: usize,
        enabled: bool,
        on_slide: impl Fn(&mut crate::model::SettingsModel, f64) + 'static,
    ) -> Self {
        let initial_text = ctrl.with_model(|m| field.format_input(&m.config));
        let min_f = *range.start();
        let max_f = *range.end();
        Self::new(
            ctrl,
            title,
            subtitle,
            range,
            step,
            initial,
            decimals,
            field.unit(),
            &initial_text,
            enabled,
            {
                let c = ctrl.clone();
                move |v| c.mutate_config(|m| on_slide(m, v))
            },
            {
                let c = ctrl.clone();
                move |raw| c.try_apply_numeric(field, raw)
            },
            {
                let c = ctrl.clone();
                move |raw| {
                    let formatted = c.commit_numeric(field, raw);
                    let parsed = formatted
                        .trim()
                        .parse::<f64>()
                        .unwrap_or(min_f)
                        .clamp(min_f, max_f);
                    (parsed, formatted)
                }
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        ctrl: &AppController,
        title: &str,
        subtitle: &str,
        range: std::ops::RangeInclusive<f64>,
        step: f64,
        initial: f64,
        decimals: usize,
        unit: &'static str,
        initial_text: &str,
        enabled: bool,
        on_slide: impl Fn(f64) + 'static,
        on_try_input: impl Fn(&str) -> bool + 'static,
        on_commit: impl Fn(&str) -> (f64, String) + 'static,
    ) -> Self {
        let min_f = *range.start();
        let max_f = *range.end();
        let clamped = initial.clamp(min_f, max_f);

        let p = ctrl.palette();
        let slider = M3SliderWidget::new(min_f, max_f, step, clamped, p);
        slider.set_labels(
            format!("{min_f:.decimals$}"),
            format!("{max_f:.decimals$}"),
            format_f64_bubble(clamped, decimals, unit),
        );
        slider.set_enabled(enabled);
        slider.set_width_request(230);
        slider.set_valign(gtk4::Align::Center);

        let entry = gtk4::Entry::new();
        entry.set_text(initial_text);
        gtk4::prelude::EditableExt::set_alignment(&entry, 1.0);
        gtk4::prelude::EditableExt::set_width_chars(&entry, 5);
        gtk4::prelude::EditableExt::set_max_width_chars(&entry, 6);
        entry.set_width_request(64);
        entry.set_sensitive(enabled);
        entry.set_valign(gtk4::Align::Center);
        entry.add_css_class("numeric-entry");

        let right = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        right.set_valign(gtk4::Align::Center);
        right.append(&slider);
        right.append(&entry);
        if !unit.is_empty() {
            let unit_lbl = gtk4::Label::new(Some(unit));
            unit_lbl.set_xalign(0.0);
            unit_lbl.set_width_request(34);
            unit_lbl.add_css_class("muted-label");
            right.append(&unit_lbl);
        }

        let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        labels.set_hexpand(true);
        labels.set_valign(gtk4::Align::Center);
        let title_lbl = gtk4::Label::new(Some(title));
        title_lbl.set_xalign(0.0);
        title_lbl.add_css_class("row-title");
        labels.append(&title_lbl);
        if !subtitle.is_empty() {
            let sub_lbl = gtk4::Label::new(Some(subtitle));
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_wrap(true);
            sub_lbl.add_css_class("row-subtitle");
            labels.append(&sub_lbl);
        }

        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        root.set_hexpand(true);
        root.set_margin_top(10);
        root.set_margin_bottom(10);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.append(&labels);
        root.append(&right);

        let ctrl_s = ctrl.clone();
        let entry_s = entry.clone();
        slider.connect_changed(move |val| {
            if !ctrl_s.is_syncing() {
                let c = val.clamp(min_f, max_f);
                on_slide(c);
                ctrl_s.with_syncing(|| {
                    entry_s.remove_css_class("invalid");
                    entry_s.set_text(&format!("{c:.decimals$}"));
                });
            }
        });

        let ctrl_e = ctrl.clone();
        let slider_e = slider.clone();
        entry.connect_changed(move |e| {
            if ctrl_e.is_syncing() {
                return;
            }
            let raw = e.text().to_string();
            if on_try_input(&raw) {
                e.remove_css_class("invalid");
                if let Ok(parsed) = raw.trim().parse::<f64>()
                    && parsed.is_finite()
                {
                    let c = parsed.clamp(min_f, max_f);
                    slider_e.set_value(c, format_f64_bubble(c, decimals, unit));
                }
            } else {
                e.add_css_class("invalid");
            }
        });

        let on_commit = std::rc::Rc::new(on_commit);
        let commit_fn = {
            let ctrl_c = ctrl.clone();
            let slider_c = slider.clone();
            let entry_c = entry.clone();
            let cb = std::rc::Rc::clone(&on_commit);
            move || {
                let (val, formatted) = cb(entry_c.text().as_str());
                let c = val.clamp(min_f, max_f);
                ctrl_c.with_syncing(|| {
                    entry_c.remove_css_class("invalid");
                    if entry_c.text().as_str() != formatted {
                        entry_c.set_text(&formatted);
                    }
                    slider_c.set_value(c, format_f64_bubble(c, decimals, unit));
                });
            }
        };

        let commit_act = commit_fn.clone();
        entry.connect_activate(move |_| commit_act());

        let focus = gtk4::EventControllerFocus::new();
        focus.connect_leave(move |_| commit_fn());
        entry.add_controller(focus);

        Self {
            root,
            title_lbl,
            slider,
            entry,
            decimals,
            unit,
            min: min_f,
            max: max_f,
        }
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn sync(
        &self,
        ctrl: &AppController,
        value: f64,
        text: &str,
        enabled: bool,
        palette: Palette,
    ) {
        let clamped = value.clamp(self.min, self.max);
        self.slider.set_palette(palette, None);
        self.slider.set_enabled(enabled);
        self.slider.set_value(
            clamped,
            format_f64_bubble(clamped, self.decimals, self.unit),
        );
        self.entry.set_sensitive(enabled);
        self.title_lbl.set_opacity(if enabled { 1.0 } else { 0.55 });
        if !self.entry.has_focus() {
            ctrl.with_syncing(|| {
                self.entry.remove_css_class("invalid");
                if self.entry.text().as_str() != text {
                    self.entry.set_text(text);
                }
            });
        }
    }
}

/// Compact M3 slider row for RGBA color drawers (`0..=255`).
pub struct ColorChannelSlider {
    root: gtk4::Box,
    slider: M3SliderWidget,
    val_lbl: gtk4::Label,
}

impl ColorChannelSlider {
    pub fn new(
        ctrl: &AppController,
        label: &str,
        accent: gdk::RGBA,
        initial: u8,
        on_change: impl Fn(u8) + 'static,
    ) -> Self {
        let p = ctrl.palette();
        let name_lbl = gtk4::Label::new(Some(label));
        name_lbl.set_xalign(0.0);
        name_lbl.set_width_request(46);
        name_lbl.add_css_class("dim-label");

        let slider = M3SliderWidget::new(0.0, 255.0, 1.0, f64::from(initial), p);
        slider.set_compact(true);
        slider.set_tick_count(Some(5));
        slider.set_palette(p, Some(accent));
        slider.set_labels(String::new(), String::new(), initial.to_string());
        slider.set_hexpand(true);

        let val_lbl = gtk4::Label::new(Some(&format!("{initial:3}")));
        val_lbl.set_xalign(1.0);
        val_lbl.set_width_request(30);
        val_lbl.add_css_class("muted-label");

        let ctrl_c = ctrl.clone();
        let val_lbl_c = val_lbl.clone();
        slider.connect_changed(move |v| {
            if !ctrl_c.is_syncing() {
                let u = v.round().clamp(0.0, 255.0) as u8;
                val_lbl_c.set_text(&format!("{u:3}"));
                on_change(u);
            }
        });

        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        root.set_hexpand(true);
        root.append(&name_lbl);
        root.append(&slider);
        root.append(&val_lbl);

        Self {
            root,
            slider,
            val_lbl,
        }
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn sync(&self, value: u8, palette: Palette, accent: Option<gdk::RGBA>) {
        self.slider.set_palette(palette, accent);
        self.slider.set_value(f64::from(value), value.to_string());
        self.val_lbl.set_text(&format!("{value:3}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_clamping_handles_bounds_and_degenerate_ranges() {
        assert!((clamp_ratio(0.0, 0.0, 100.0) - 0.0).abs() < 1e-6);
        assert!((clamp_ratio(50.0, 0.0, 100.0) - 0.5).abs() < 1e-6);
        assert!((clamp_ratio(-25.0, 0.0, 100.0) - 0.0).abs() < 1e-6);
        assert!((clamp_ratio(250.0, 0.0, 100.0) - 1.0).abs() < 1e-6);
        assert!((clamp_ratio(10.0, 10.0, 10.0) - 0.0).abs() < 1e-6);
        assert!((clamp_ratio(f64::NAN, 0.0, 100.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn step_quantization_snaps_cleanly_within_range() {
        assert_eq!(quantize_value(124.0, 0.0, 3000.0, 50.0), 100.0);
        assert_eq!(quantize_value(126.0, 0.0, 3000.0, 50.0), 150.0);
        assert_eq!(quantize_value(-10.0, 16.0, 128.0, 2.0), 16.0);
        assert_eq!(quantize_value(999.0, 16.0, 128.0, 2.0), 128.0);
        assert!((quantize_value(1.423, 1.0, 3.0, 0.05) - 1.40).abs() < 1e-9);
        assert!((quantize_value(1.426, 1.0, 3.0, 0.05) - 1.45).abs() < 1e-9);
    }
}
