//! Smooth `gtk::Revealer`-animated inline XDG icon theme selector (zero floating dropdowns).

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::icons::UiIcon;
use crate::theme::Palette;

struct PickerState {
    open: bool,
    current_value: String,
    themes: Vec<String>,
    palette: Palette,
}

/// Expandable in-flow XDG theme selector with live search filter and custom theme quick-apply.
#[derive(Clone)]
pub struct InlineThemePicker {
    root: gtk4::Box,
    trigger_btn: gtk4::Button,
    trigger_label: gtk4::Label,
    trigger_chevron: crate::icons::FixedIconWidget,
    revealer: gtk4::Revealer,
    search_entry: gtk4::Entry,
    custom_btn: gtk4::Button,
    custom_btn_icon: crate::icons::FixedIconWidget,
    custom_btn_label: gtk4::Label,
    list_box: gtk4::Box,
    empty_label: gtk4::Label,
    scrolled: gtk4::ScrolledWindow,
    state: Rc<RefCell<PickerState>>,
    on_select: Rc<dyn Fn(String)>,
}

impl InlineThemePicker {
    pub fn new(
        title: &str,
        subtitle: &str,
        initial_value: &str,
        themes: Vec<String>,
        palette: Palette,
        on_select: impl Fn(String) + 'static,
    ) -> Self {
        let on_select: Rc<dyn Fn(String)> = Rc::new(on_select);
        let state = Rc::new(RefCell::new(PickerState {
            open: false,
            current_value: initial_value.to_string(),
            themes,
            palette,
        }));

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

        let trigger_label = gtk4::Label::new(Some(&display_name(initial_value)));
        trigger_label.set_xalign(0.0);
        trigger_label.set_hexpand(true);
        trigger_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

        let trigger_chevron = UiIcon::ChevronDown.image(15, palette.text_secondary);

        let trigger_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        trigger_inner.append(&trigger_label);
        trigger_inner.append(&trigger_chevron);

        let trigger_btn = gtk4::Button::new();
        trigger_btn.set_child(Some(&trigger_inner));
        trigger_btn.set_width_request(220);
        trigger_btn.set_valign(gtk4::Align::Center);
        trigger_btn.add_css_class("picker-trigger");

        let trigger_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        trigger_row.set_hexpand(true);
        trigger_row.append(&labels);
        trigger_row.append(&trigger_btn);

        let search_icon = UiIcon::Search.image(15, palette.text_muted);
        let search_entry = gtk4::Entry::new();
        search_entry.set_placeholder_text(Some("Filter themes or type custom name..."));
        search_entry.set_hexpand(true);
        search_entry.add_css_class("text-entry");

        let search_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        search_bar.append(&search_icon);
        search_bar.append(&search_entry);

        let custom_btn_icon = UiIcon::Check.image(14, palette.primary);
        let custom_btn_label = gtk4::Label::new(None);
        custom_btn_label.set_xalign(0.0);
        let custom_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        custom_inner.append(&custom_btn_icon);
        custom_inner.append(&custom_btn_label);

        let custom_btn = gtk4::Button::new();
        custom_btn.set_child(Some(&custom_inner));
        custom_btn.add_css_class("tonal-pill");
        custom_btn.set_visible(false);

        let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        list_box.set_hexpand(true);

        let scrolled = gtk4::ScrolledWindow::new();
        scrolled.set_child(Some(&list_box));
        scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scrolled.set_max_content_height(190);
        scrolled.set_propagate_natural_height(true);
        scrolled.set_hexpand(true);

        let empty_label = gtk4::Label::new(Some("No matching installed icon themes."));
        empty_label.set_xalign(0.0);
        empty_label.add_css_class("muted-label");
        empty_label.set_margin_top(4);
        empty_label.set_visible(false);

        let tray = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        tray.add_css_class("inset-card");
        tray.set_margin_top(10);
        tray.append(&search_bar);
        tray.append(&custom_btn);
        tray.append(&scrolled);
        tray.append(&empty_label);

        let revealer = gtk4::Revealer::new();
        revealer.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
        revealer.set_transition_duration(180);
        revealer.set_reveal_child(false);
        revealer.set_child(Some(&tray));

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_margin_top(13);
        root.set_margin_bottom(13);
        root.set_margin_start(18);
        root.set_margin_end(18);
        root.append(&trigger_row);
        root.append(&revealer);

        let picker = Self {
            root,
            trigger_btn,
            trigger_label,
            trigger_chevron,
            revealer,
            search_entry,
            custom_btn,
            custom_btn_icon,
            custom_btn_label,
            list_box,
            empty_label,
            scrolled,
            state,
            on_select,
        };

        picker.wire_signals(search_icon);
        picker.rebuild_list();
        picker
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn is_open(&self) -> bool {
        self.state.borrow().open
    }

    pub fn close(&self) {
        let was_open = {
            let mut st = self.state.borrow_mut();
            let prev = st.open;
            st.open = false;
            prev
        };
        if was_open {
            self.search_entry.set_text("");
            self.apply_open_visuals();
        }
    }

    pub fn sync(&self, current_value: &str, themes: &[String], palette: Palette) {
        {
            let mut st = self.state.borrow_mut();
            st.current_value = current_value.to_string();
            st.themes = themes.to_vec();
            st.palette = palette;
        }
        self.trigger_label.set_text(&display_name(current_value));
        self.apply_open_visuals();
        self.rebuild_list();
    }

    fn wire_signals(&self, search_icon: crate::icons::FixedIconWidget) {
        let p_click = self.clone();
        self.trigger_btn.connect_clicked(move |_| {
            let now_open = {
                let mut st = p_click.state.borrow_mut();
                st.open = !st.open;
                st.open
            };
            if !now_open {
                p_click.search_entry.set_text("");
            } else {
                p_click.rebuild_list();
            }
            p_click.apply_open_visuals();
            if now_open {
                p_click.search_entry.grab_focus();
            }
        });

        let p_search = self.clone();
        let search_icon_c = search_icon;
        self.search_entry.connect_changed(move |_| {
            let p = p_search.state.borrow().palette;
            UiIcon::Search.apply_to(&search_icon_c, p.text_muted);
            p_search.rebuild_list();
        });

        let p_submit = self.clone();
        self.search_entry.connect_activate(move |entry| {
            let q = entry.text().trim().to_string();
            if !q.is_empty() {
                p_submit.close();
                (p_submit.on_select)(q);
            }
        });

        let p_custom = self.clone();
        self.custom_btn.connect_clicked(move |_| {
            let q = p_custom.search_entry.text().trim().to_string();
            if !q.is_empty() {
                p_custom.close();
                (p_custom.on_select)(q);
            }
        });
    }

    fn apply_open_visuals(&self) {
        let (open, p) = {
            let st = self.state.borrow();
            (st.open, st.palette)
        };
        if open {
            self.trigger_btn.add_css_class("open");
            UiIcon::ChevronUp.apply_to(&self.trigger_chevron, p.on_secondary_container);
        } else {
            self.trigger_btn.remove_css_class("open");
            UiIcon::ChevronDown.apply_to(&self.trigger_chevron, p.text_secondary);
        }
        UiIcon::Check.apply_to(&self.custom_btn_icon, p.primary);
        self.revealer.set_reveal_child(open);
    }

    fn rebuild_list(&self) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }

        let query_raw = self.search_entry.text().trim().to_string();
        let query_lower = query_raw.to_ascii_lowercase();

        let (current_value, themes, p) = {
            let st = self.state.borrow();
            (st.current_value.clone(), st.themes.clone(), st.palette)
        };

        let exact = themes
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&query_raw));
        if !query_raw.is_empty() && !exact {
            self.custom_btn_label
                .set_text(&format!("Apply custom theme '{query_raw}'"));
            self.custom_btn.set_visible(true);
        } else {
            self.custom_btn.set_visible(false);
        }

        let mut count = 0usize;
        for theme in themes {
            if !query_lower.is_empty() && !theme.to_ascii_lowercase().contains(&query_lower) {
                continue;
            }
            count += 1;

            let selected = if current_value.trim().is_empty() {
                theme.eq_ignore_ascii_case("default")
            } else {
                theme == current_value
            };

            let label_str = if theme.eq_ignore_ascii_case("default") {
                "default (System Default)"
            } else {
                theme.as_str()
            };

            let lbl = gtk4::Label::new(Some(label_str));
            lbl.set_xalign(0.0);
            lbl.set_hexpand(true);

            let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row_box.append(&lbl);
            if selected {
                row_box.append(&UiIcon::Check.image(14, p.on_secondary_container));
            }

            let btn = gtk4::Button::new();
            btn.set_child(Some(&row_box));
            btn.add_css_class("picker-item");
            if selected {
                btn.add_css_class("selected");
            }

            let theme_val = theme.clone();
            let picker_c = self.clone();
            btn.connect_clicked(move |_| {
                picker_c.close();
                (picker_c.on_select)(theme_val.clone());
            });

            self.list_box.append(&btn);
        }

        self.scrolled.set_visible(count > 0);
        self.empty_label.set_visible(count == 0);
    }
}

fn display_name(current: &str) -> String {
    if current.trim().is_empty() {
        "System Default".to_string()
    } else {
        current.to_string()
    }
}
