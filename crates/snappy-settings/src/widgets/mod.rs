//! Reusable Material 3 preference groups, rows, banners, and GPU widgets.

pub mod inline_picker;
pub mod m3_segmented;
pub mod m3_slider;

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene};

use crate::canvas::{fill_circle, fill_rounded_rect, stroke_rounded_rect};
use crate::controller::AppController;
use crate::icons::{FixedIconWidget, UiIcon};
use crate::model::friendly_app_label;
use crate::theme::{Palette, rgba_with_alpha};

mod switch_imp {
    use super::*;

    pub struct SwitchState {
        pub active: bool,
        pub visual_pos: f32,
        pub hovered: bool,
        pub palette: Palette,
        pub last_frame_us: Option<i64>,
        pub tick_id: Option<gtk4::TickCallbackId>,
        pub on_toggled: Option<Box<dyn Fn(bool)>>,
    }

    impl Default for SwitchState {
        fn default() -> Self {
            Self {
                active: false,
                visual_pos: 0.0,
                hovered: false,
                palette: Palette::DARK,
                last_frame_us: None,
                tick_id: None,
                on_toggled: None,
            }
        }
    }

    #[derive(Default)]
    pub struct M3SwitchWidget {
        pub(super) inner: RefCell<SwitchState>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for M3SwitchWidget {
        const NAME: &'static str = "SnappyM3SwitchWidget";
        type Type = super::M3SwitchWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for M3SwitchWidget {}

    impl WidgetImpl for M3SwitchWidget {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (46, 46, -1, -1),
                gtk4::Orientation::Vertical => (26, 26, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let st = self.inner.borrow();
            let p = st.palette;
            let t = st.visual_pos.clamp(0.0, 1.0);
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w < 12.0 || h < 12.0 {
                return;
            }

            let track_rect = graphene::Rect::new(0.0, 0.0, w, h);
            let track_col = if st.active {
                p.primary
            } else {
                p.surface_highest
            };
            let border_col = if st.active { p.primary } else { p.outline };
            fill_rounded_rect(snapshot, &track_rect, h * 0.5, &track_col);
            stroke_rounded_rect(snapshot, &track_rect, h * 0.5, 1.25, &border_col);

            let thumb_r = if st.active {
                8.5
            } else if st.hovered {
                7.5
            } else {
                6.5
            };
            let left_cx = h * 0.5;
            let right_cx = w - h * 0.5;
            let cx = left_cx + (right_cx - left_cx) * t;
            let cy = h * 0.5;

            if st.hovered {
                let halo_col = rgba_with_alpha(if st.active { p.on_primary } else { p.text }, 0.14);
                fill_circle(snapshot, cx, cy, thumb_r + 3.5, &halo_col);
            }
            let thumb_col = if st.active {
                p.on_primary
            } else {
                p.text_secondary
            };
            fill_circle(snapshot, cx, cy, thumb_r, &thumb_col);
        }
    }
}

glib::wrapper! {
    /// Custom GTK4 GPU Material 3 toggle switch (zero baseline warnings, 165 Hz animated thumb).
    pub struct M3SwitchWidget(ObjectSubclass<switch_imp::M3SwitchWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl M3SwitchWidget {
    pub fn new(initial: bool, palette: Palette) -> Self {
        let obj: Self = glib::Object::new();
        {
            let mut st = obj.imp().inner.borrow_mut();
            st.active = initial;
            st.visual_pos = if initial { 1.0 } else { 0.0 };
            st.palette = palette;
        }
        obj.set_valign(gtk4::Align::Center);
        obj.set_cursor_from_name(Some("pointer"));

        let motion = gtk4::EventControllerMotion::new();
        let w_e = obj.clone();
        motion.connect_enter(move |_, _, _| {
            w_e.imp().inner.borrow_mut().hovered = true;
            w_e.queue_draw();
        });
        let w_l = obj.clone();
        motion.connect_leave(move |_| {
            w_l.imp().inner.borrow_mut().hovered = false;
            w_l.queue_draw();
        });
        obj.add_controller(motion);

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let w_c = obj.clone();
        click.connect_released(move |_, _, _, _| {
            let next = {
                let mut st = w_c.imp().inner.borrow_mut();
                st.active = !st.active;
                st.active
            };
            w_c.ensure_tick();
            w_c.queue_draw();
            let cb = w_c.imp().inner.borrow_mut().on_toggled.take();
            if let Some(ref f) = cb {
                f(next);
            }
            let mut st = w_c.imp().inner.borrow_mut();
            if st.on_toggled.is_none() {
                st.on_toggled = cb;
            }
        });
        obj.add_controller(click);
        obj
    }

    pub fn is_active(&self) -> bool {
        self.imp().inner.borrow().active
    }

    pub fn set_active(&self, active: bool) {
        let changed = {
            let mut st = self.imp().inner.borrow_mut();
            let prev = st.active;
            st.active = active;
            prev != active
        };
        if changed {
            self.ensure_tick();
            self.queue_draw();
        }
    }

    pub fn set_palette(&self, palette: Palette) {
        self.imp().inner.borrow_mut().palette = palette;
        self.queue_draw();
    }

    pub fn connect_toggled(&self, f: impl Fn(bool) + 'static) {
        self.imp().inner.borrow_mut().on_toggled = Some(Box::new(f));
    }

    fn ensure_tick(&self) {
        if self.imp().inner.borrow().tick_id.is_some() {
            return;
        }
        let id = self.add_tick_callback(|widget, clock| {
            let Some(sw) = widget.downcast_ref::<M3SwitchWidget>() else {
                return glib::ControlFlow::Break;
            };
            let now_us = clock.frame_time();
            let mut st = sw.imp().inner.borrow_mut();
            let target = if st.active { 1.0 } else { 0.0 };
            let dt = st
                .last_frame_us
                .map(|prev| ((now_us - prev).max(0) as f32) / 1_000_000.0)
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.05);
            st.last_frame_us = Some(now_us);
            let diff = target - st.visual_pos;
            let alpha = 1.0 - (-dt * 22.0).exp();
            let next = st.visual_pos + diff * alpha;
            let done = (target - next).abs() <= 0.005;
            st.visual_pos = if done { target } else { next };
            if done {
                st.last_frame_us = None;
                st.tick_id = None;
            }
            drop(st);
            sw.queue_draw();
            if done {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        self.imp().inner.borrow_mut().tick_id = Some(id);
    }
}

/// Wraps rows into a rounded `.pref-card` group with a section title and subtitle.
pub fn pref_group(title: &str, subtitle: &str, rows: &[&gtk4::Widget]) -> (gtk4::Box, gtk4::Label) {
    let header = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    let title_lbl = gtk4::Label::new(Some(title));
    title_lbl.set_xalign(0.0);
    title_lbl.add_css_class("section-title");
    header.append(&title_lbl);

    if !subtitle.is_empty() {
        let sub_lbl = gtk4::Label::new(Some(subtitle));
        sub_lbl.set_xalign(0.0);
        sub_lbl.set_wrap(true);
        sub_lbl.add_css_class("section-subtitle");
        header.append(&sub_lbl);
    }

    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    card.add_css_class("pref-card");
    card.set_hexpand(true);

    for (idx, widget) in rows.iter().enumerate() {
        card.append(*widget);
        if idx + 1 < rows.len() {
            let div = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            div.add_css_class("pref-divider");
            div.set_margin_start(18);
            div.set_margin_end(18);
            card.append(&div);
        }
    }

    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    outer.set_hexpand(true);
    outer.append(&header);
    outer.append(&card);

    (outer, title_lbl)
}

/// Builds a two-column preference row with title/subtitle on the left and `trailing` on the right.
pub fn action_row(
    title: &str,
    subtitle: &str,
    trailing: &impl IsA<gtk4::Widget>,
) -> (gtk4::Box, gtk4::Label) {
    let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    labels.set_hexpand(true);
    labels.set_valign(gtk4::Align::Center);

    let title_lbl = gtk4::Label::new(Some(title));
    title_lbl.set_xalign(0.0);
    title_lbl.add_css_class("row-title");
    labels.append(&title_lbl);

    let sub_lbl = gtk4::Label::new(Some(subtitle));
    sub_lbl.set_xalign(0.0);
    sub_lbl.set_wrap(true);
    sub_lbl.add_css_class("row-subtitle");
    if subtitle.is_empty() {
        sub_lbl.set_visible(false);
    }
    labels.append(&sub_lbl);

    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    row.set_hexpand(true);
    row.set_margin_top(12);
    row.set_margin_bottom(12);
    row.set_margin_start(18);
    row.set_margin_end(18);
    row.append(&labels);
    row.append(trailing);

    (row, sub_lbl)
}

/// Builds a preference row with a custom GPU Material 3 toggle switch (`M3SwitchWidget`).
pub fn toggle_row(
    ctrl: &AppController,
    title: &str,
    subtitle: &str,
    initial: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> (gtk4::Box, M3SwitchWidget) {
    let switch = M3SwitchWidget::new(initial, ctrl.palette());

    let ctrl_c = ctrl.clone();
    switch.connect_toggled(move |active| {
        if !ctrl_c.is_syncing() {
            on_toggle(active);
        }
    });

    let (row, _) = action_row(title, subtitle, &switch);
    (row, switch)
}

/// Builds a text-entry preference row with title/subtitle and styled `gtk4::Entry`.
pub fn text_row(
    ctrl: &AppController,
    title: &str,
    subtitle: &str,
    placeholder: &str,
    initial: &str,
    width_px: i32,
    on_changed: impl Fn(String) + 'static,
) -> (gtk4::Box, gtk4::Entry) {
    let entry = gtk4::Entry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.set_text(initial);
    entry.set_width_request(width_px);
    entry.set_valign(gtk4::Align::Center);
    entry.add_css_class("text-entry");

    let ctrl_c = ctrl.clone();
    entry.connect_changed(move |e| {
        if !ctrl_c.is_syncing() {
            on_changed(e.text().to_string());
        }
    });

    let (row, _) = action_row(title, subtitle, &entry);
    (row, entry)
}

/// Contextual amber warning banner row embedded inside a card.
pub fn warning_banner(message: &str, palette: Palette) -> (gtk4::Box, FixedIconWidget) {
    let icon = UiIcon::Warning.image(16, palette.warning);
    let label = gtk4::Label::new(Some(message));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_hexpand(true);

    let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    inner.add_css_class("warning-banner");
    inner.set_hexpand(true);
    inner.append(&icon);
    inner.append(&label);

    let outer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    outer.set_margin_top(10);
    outer.set_margin_bottom(10);
    outer.set_margin_start(18);
    outer.set_margin_end(18);
    outer.append(&inner);
    (outer, icon)
}

/// Contextual blue info banner row embedded inside a card.
pub fn info_banner(message: &str, palette: Palette) -> (gtk4::Box, FixedIconWidget) {
    let icon = UiIcon::Info.image(16, palette.info);
    let label = gtk4::Label::new(Some(message));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_hexpand(true);

    let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    inner.add_css_class("info-banner");
    inner.set_hexpand(true);
    inner.append(&icon);
    inner.append(&label);

    let outer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    outer.set_margin_top(10);
    outer.set_margin_bottom(10);
    outer.set_margin_start(18);
    outer.set_margin_end(18);
    outer.append(&inner);
    (outer, icon)
}

/// Renders an app thumbnail (`FixedIconWidget` backed by `gdk::Texture`) or stylized monogram badge.
pub fn app_thumb_widget(
    texture: Option<&gdk::Texture>,
    class_name: &str,
    size: i32,
) -> gtk4::Widget {
    if let Some(tex) = texture {
        return FixedIconWidget::new(size, Some(tex.clone())).upcast();
    }

    let letter = friendly_app_label(class_name)
        .chars()
        .next()
        .unwrap_or('?')
        .to_ascii_uppercase()
        .to_string();
    let badge = gtk4::Label::new(Some(&letter));
    badge.set_size_request(size, size);
    badge.set_halign(gtk4::Align::Center);
    badge.set_valign(gtk4::Align::Center);
    badge.add_css_class("monogram-badge");
    badge.upcast()
}

/// Wraps a single child and clamps its maximum width cleanly without blocking smaller sizes.
mod clamp_imp {
    use std::cell::Cell;

    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct ClampBox {
        pub(super) max_width: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClampBox {
        const NAME: &'static str = "SnappyClampBox";
        type Type = super::ClampBox;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for ClampBox {
        fn dispose(&self) {
            if let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ClampBox {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.obj().first_child() else {
                return (0, 0, -1, -1);
            };
            let max_w = self.max_width.get().max(200);
            match orientation {
                gtk4::Orientation::Horizontal => {
                    let (min, nat, _, _) = child.measure(orientation, for_size);
                    (min.min(max_w), nat.min(max_w), -1, -1)
                }
                gtk4::Orientation::Vertical => {
                    let clamped_for = if for_size > 0 {
                        for_size.min(max_w)
                    } else {
                        for_size
                    };
                    child.measure(orientation, clamped_for)
                }
                _ => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.obj().first_child() else {
                return;
            };
            let max_w = self.max_width.get().max(200);
            let child_w = width.min(max_w);
            let x = ((width - child_w) / 2).max(0);
            child.size_allocate(&gtk4::Allocation::new(x, 0, child_w, height), baseline);
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            if let Some(child) = self.obj().first_child() {
                self.obj().snapshot_child(&child, snapshot);
            }
        }
    }
}

gtk4::glib::wrapper! {
    /// Single-child container clamping content to a centered maximum width (e.g. `880 px`).
    pub struct ClampBox(ObjectSubclass<clamp_imp::ClampBox>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl ClampBox {
    pub fn new(max_width: i32) -> Self {
        let obj: Self = gtk4::glib::Object::new();
        gtk4::subclass::prelude::ObjectSubclassIsExt::imp(&obj)
            .max_width
            .set(max_width);
        obj.set_hexpand(true);
        obj
    }

    pub fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        if let Some(prev) = self.first_child() {
            prev.unparent();
        }
        if let Some(w) = child {
            w.set_parent(self);
        }
    }
}

/// Safely sets `entry` text only when its text differs, keeping cursor intact when focused.
pub fn sync_entry_if_unfocused(ctrl: &AppController, entry: &gtk4::Entry, value: &str) {
    if !entry.has_focus() && entry.text().as_str() != value {
        ctrl.with_syncing(|| entry.set_text(value));
    }
}
