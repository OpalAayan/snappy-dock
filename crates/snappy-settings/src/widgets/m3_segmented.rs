//! Full-width `38 px` Material 3 pill segmented selector row.

use std::rc::Rc;

use gtk4::prelude::*;

use crate::controller::AppController;

/// Material 3 linked-pill segmented bar (`38 px` track, animated CSS transitions).
pub struct SegmentedRow<T: Copy + PartialEq + 'static> {
    root: gtk4::Box,
    buttons: Vec<(T, gtk4::ToggleButton)>,
}

impl<T: Copy + PartialEq + 'static> SegmentedRow<T> {
    pub fn new(
        ctrl: &AppController,
        title: &str,
        subtitle: &str,
        options: &[(&str, T)],
        selected: T,
        on_select: impl Fn(T) + 'static,
    ) -> Self {
        let header = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let title_lbl = gtk4::Label::new(Some(title));
        title_lbl.set_xalign(0.0);
        title_lbl.add_css_class("row-title");
        header.append(&title_lbl);

        if !subtitle.is_empty() {
            let sub_lbl = gtk4::Label::new(Some(subtitle));
            sub_lbl.set_xalign(0.0);
            sub_lbl.set_wrap(true);
            sub_lbl.add_css_class("row-subtitle");
            header.append(&sub_lbl);
        }

        let track = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        track.set_homogeneous(true);
        track.set_hexpand(true);
        track.set_size_request(-1, 38);
        track.add_css_class("segmented-track");

        let cb: Rc<dyn Fn(T)> = Rc::new(on_select);
        let mut group_head: Option<gtk4::ToggleButton> = None;
        let mut buttons = Vec::with_capacity(options.len());

        for &(label, val) in options {
            let btn = gtk4::ToggleButton::with_label(label);
            btn.set_hexpand(true);
            btn.add_css_class("segmented-pill");
            if let Some(ref head) = group_head {
                btn.set_group(Some(head));
            } else {
                group_head = Some(btn.clone());
            }
            if val == selected {
                btn.set_active(true);
            }

            let ctrl_c = ctrl.clone();
            let cb_c = Rc::clone(&cb);
            btn.connect_toggled(move |b| {
                if !ctrl_c.is_syncing() && b.is_active() {
                    cb_c(val);
                }
            });

            track.append(&btn);
            buttons.push((val, btn));
        }

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        root.set_hexpand(true);
        root.set_margin_top(13);
        root.set_margin_bottom(13);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.append(&header);
        root.append(&track);

        Self { root, buttons }
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn set_selected(&self, ctrl: &AppController, value: T) {
        ctrl.with_syncing(|| {
            for (opt_val, btn) in &self.buttons {
                let should_active = *opt_val == value;
                if btn.is_active() != should_active {
                    btn.set_active(should_active);
                }
            }
        });
    }
}
