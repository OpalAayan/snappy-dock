//! Page 5: Hardware-Clipped Drag-and-Drop Pinned Shelf, Card List, Inline Overrides, and Picker.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;

use crate::canvas::pinned_shelf::PinnedShelfWidget;
use crate::controller::{AppController, ChangeScope};
use crate::icons::UiIcon;
use crate::model::friendly_app_label;
use crate::widgets::{app_thumb_widget, pref_group};

/// Builds Page 5 (`Pinned Apps`) and returns `(root, close_drawers)` for `Escape`.
pub fn build(ctrl: &AppController) -> (gtk4::Box, Box<dyn Fn() -> bool>) {
    let p = ctrl.palette();
    let editing_override: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    // 1. Visual Dock Order Preview (Clipped GPU Card Shuffle)
    let shelf = PinnedShelfWidget::new(p, Vec::new());
    {
        let c = ctrl.clone();
        shelf.connect_reorder(move |from, to| {
            c.mutate_pinned(|m| {
                m.move_pinned(from, to);
            });
        });
    }
    {
        let c = ctrl.clone();
        let eo = Rc::clone(&editing_override);
        shelf.connect_unpin(move |idx| {
            c.mutate_pinned(|m| {
                if let Some(removed) = m.unpin_at(idx)
                    && eo
                        .borrow()
                        .as_deref()
                        .is_some_and(|k| k.eq_ignore_ascii_case(&removed.class_name))
                {
                    *eo.borrow_mut() = None;
                }
            });
        });
    }

    let empty_shelf_icon = UiIcon::Pin.image(24, p.text_muted);
    let empty_shelf_t = gtk4::Label::new(Some("No pinned applications yet"));
    empty_shelf_t.add_css_class("row-title");
    let empty_shelf_s = gtk4::Label::new(Some(
        "Pin apps from the list below or right-click a running icon on your dock.",
    ));
    empty_shelf_s.add_css_class("row-subtitle");
    let empty_shelf_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    empty_shelf_box.set_halign(gtk4::Align::Center);
    empty_shelf_box.add_css_class("inset-card");
    empty_shelf_box.set_margin_top(4);
    empty_shelf_box.set_margin_bottom(4);
    empty_shelf_box.set_margin_start(4);
    empty_shelf_box.set_margin_end(4);
    empty_shelf_box.append(&empty_shelf_icon);
    empty_shelf_box.append(&empty_shelf_t);
    empty_shelf_box.append(&empty_shelf_s);
    empty_shelf_t.set_margin_top(2);
    empty_shelf_icon.set_margin_top(16);
    empty_shelf_s.set_margin_bottom(16);
    empty_shelf_s.set_margin_start(16);
    empty_shelf_s.set_margin_end(16);

    let shelf_holder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    shelf_holder.set_margin_top(12);
    shelf_holder.set_margin_bottom(14);
    shelf_holder.set_margin_start(18);
    shelf_holder.set_margin_end(18);
    shelf_holder.append(&shelf);
    shelf_holder.append(&empty_shelf_box);

    let (shelf_group, _) = pref_group(
        "Visual Dock Order Preview",
        "Drag icons on the dock preview below to shuffle their live dock order, or click × to unpin.",
        &[shelf_holder.upcast_ref()],
    );

    // 2. Pinned Applications Card List
    let pinned_list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    pinned_list_box.set_margin_top(12);
    pinned_list_box.set_margin_bottom(14);
    pinned_list_box.set_margin_start(18);
    pinned_list_box.set_margin_end(18);

    let (pinned_list_group, pinned_title_lbl) = pref_group(
        "Pinned Applications",
        "Fine-tune app order, customize an icon override per app, or remove pinned entries.",
        &[pinned_list_box.upcast_ref()],
    );

    // 3. Searchable Installed App Picker
    let search_icon = UiIcon::Search.image(15, p.text_muted);
    let search_entry = gtk4::Entry::new();
    search_entry.set_placeholder_text(Some("Filter installed apps by name or WM class..."));
    search_entry.set_hexpand(true);
    search_entry.add_css_class("text-entry");
    {
        let c = ctrl.clone();
        search_entry.connect_changed(move |e| {
            c.set_app_search(e.text().to_string());
        });
    }

    let search_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    search_bar.set_margin_top(12);
    search_bar.set_margin_bottom(12);
    search_bar.set_margin_start(18);
    search_bar.set_margin_end(18);
    search_bar.append(&search_icon);
    search_bar.append(&search_entry);

    let picker_list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let (picker_group, _) = pref_group(
        "Add Installed Application",
        "Scans your XDG & Flatpak .desktop entries; resolved icons match live dock rendering.",
        &[search_bar.upcast_ref(), picker_list_box.upcast_ref()],
    );

    // 4. Manual [IconOverrides] Section
    let cls_entry = gtk4::Entry::new();
    cls_entry.set_placeholder_text(Some("Window class (e.g. firefox)"));
    cls_entry.set_hexpand(true);
    cls_entry.add_css_class("text-entry");

    let icon_entry = gtk4::Entry::new();
    icon_entry.set_placeholder_text(Some("Icon name or /path/to/icon.svg"));
    icon_entry.set_hexpand(true);
    icon_entry.add_css_class("text-entry");

    let add_plus_icon = UiIcon::Plus.image(12, p.text);
    let add_lbl = gtk4::Label::new(Some("Add"));
    let add_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    add_inner.append(&add_plus_icon);
    add_inner.append(&add_lbl);
    let add_btn = gtk4::Button::new();
    add_btn.set_child(Some(&add_inner));
    add_btn.add_css_class("chip-btn");

    let submit_manual_override = {
        let c = ctrl.clone();
        let ce = cls_entry.clone();
        let ie = icon_entry.clone();
        move || {
            let cls = ce.text().trim().to_string();
            let icon_val = ie.text().trim().to_string();
            if !cls.is_empty() && !icon_val.is_empty() {
                c.mutate_config_reload_icons(|m| {
                    m.set_icon_override(&cls, &icon_val);
                });
                ce.set_text("");
                ie.set_text("");
            }
        }
    };
    {
        let sub = submit_manual_override.clone();
        add_btn.connect_clicked(move |_| sub());
    }
    icon_entry.connect_activate(move |_| submit_manual_override());

    let add_override_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    add_override_row.set_margin_top(12);
    add_override_row.set_margin_bottom(12);
    add_override_row.set_margin_start(18);
    add_override_row.set_margin_end(18);
    add_override_row.append(&cls_entry);
    add_override_row.append(&icon_entry);
    add_override_row.append(&add_btn);

    let overrides_list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let (overrides_group, _) = pref_group(
        "Icon Overrides",
        "Map any compositor window class (including unpinned apps) to an explicit XDG icon name or path.",
        &[
            add_override_row.upcast_ref(),
            overrides_list_box.upcast_ref(),
        ],
    );

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    root.set_hexpand(true);
    root.append(&shelf_group);
    root.append(&pinned_list_group);
    root.append(&picker_group);
    root.append(&overrides_group);

    // Helper closures for rebuilding lists cleanly without touching search input focus!
    let sync_shelf = {
        let shelf = shelf.clone();
        let empty_box = empty_shelf_box.clone();
        let empty_icon = empty_shelf_icon.clone();
        move |c: &AppController| {
            let pal = c.palette();
            let count = c.with_model(|m| m.pinned.len());
            shelf.set_visible(count > 0);
            empty_box.set_visible(count == 0);
            UiIcon::Pin.apply_to(&empty_icon, pal.text_muted);
            if count > 0 {
                shelf.sync(pal, c.preview_icons(count));
            }
        }
    };

    let rebuild_pinned_cards = {
        let list_box = pinned_list_box.clone();
        let title_lbl = pinned_title_lbl.clone();
        let eo = Rc::clone(&editing_override);
        move |c: &AppController| {
            clear_box(&list_box);
            let pal = c.palette();
            let (pinned, overrides) =
                c.with_model(|m| (m.pinned.clone(), m.config.icon_overrides.clone()));

            let total = pinned.len();
            title_lbl.set_text(&if total == 0 {
                "Pinned Applications".to_string()
            } else {
                format!("Pinned Applications ({total})")
            });

            if pinned.is_empty() {
                let lbl =
                    gtk4::Label::new(Some("Add applications below to build your pinned list."));
                lbl.set_xalign(0.0);
                lbl.add_css_class("row-subtitle");
                lbl.set_margin_top(4);
                lbl.set_margin_bottom(4);
                list_box.append(&lbl);
                return;
            }

            let editing_key = eo.borrow().clone();

            for (idx, entry) in pinned.iter().enumerate() {
                let class_key = entry.class_name.trim().to_ascii_lowercase();
                let active_override = overrides.get(&class_key).cloned();
                let is_editing = editing_key.as_deref() == Some(class_key.as_str());

                let tex = c.with_icons(|ic| ic.cached_for_class(&entry.class_name).cloned());
                let thumb = app_thumb_widget(tex.as_ref(), &entry.class_name, 30);

                let grip = UiIcon::Grip.image(14, pal.text_muted);
                let num_badge = gtk4::Label::new(Some(&format!("#{}", idx + 1)));
                num_badge.add_css_class("badge-pill");

                let title = gtk4::Label::new(Some(&friendly_app_label(&entry.class_name)));
                title.set_xalign(0.0);
                title.add_css_class("row-title");
                let sub = gtk4::Label::new(Some(&entry.class_name));
                sub.set_xalign(0.0);
                sub.add_css_class("muted-label");

                let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                labels.set_hexpand(true);
                labels.set_valign(gtk4::Align::Center);
                labels.append(&title);
                labels.append(&sub);
                if let Some(ref ov) = active_override {
                    let ov_lbl = gtk4::Label::new(Some(&format!("override: {ov}")));
                    ov_lbl.set_xalign(0.0);
                    ov_lbl.add_css_class("accent-label");
                    labels.append(&ov_lbl);
                }

                // Up button
                let up_btn = gtk4::Button::new();
                up_btn.set_child(Some(&UiIcon::ArrowUp.image(
                    13,
                    if idx > 0 {
                        pal.text_secondary
                    } else {
                        pal.outline
                    },
                )));
                up_btn.add_css_class("icon-action-btn");
                up_btn.set_sensitive(idx > 0);
                {
                    let c_u = c.clone();
                    up_btn.connect_clicked(move |_| {
                        c_u.mutate_pinned(|m| {
                            m.move_pinned_left(idx);
                        });
                    });
                }

                // Down button
                let down_btn = gtk4::Button::new();
                down_btn.set_child(Some(&UiIcon::ArrowDown.image(
                    13,
                    if idx + 1 < total {
                        pal.text_secondary
                    } else {
                        pal.outline
                    },
                )));
                down_btn.add_css_class("icon-action-btn");
                down_btn.set_sensitive(idx + 1 < total);
                {
                    let c_d = c.clone();
                    down_btn.connect_clicked(move |_| {
                        c_d.mutate_pinned(|m| {
                            m.move_pinned_right(idx);
                        });
                    });
                }

                // Inline override toggle button
                let override_active = is_editing || active_override.is_some();
                let edit_btn = gtk4::Button::new();
                edit_btn.set_child(Some(&UiIcon::PaletteEdit.image(
                    14,
                    if override_active {
                        pal.primary
                    } else {
                        pal.text_secondary
                    },
                )));
                edit_btn.add_css_class("icon-action-btn");
                if override_active {
                    edit_btn.add_css_class("active");
                }

                // Delete button
                let trash_btn = gtk4::Button::new();
                trash_btn.set_child(Some(&UiIcon::Trash.image(13, pal.text_secondary)));
                trash_btn.add_css_class("icon-action-btn");
                trash_btn.add_css_class("danger");
                {
                    let c_t = c.clone();
                    let eo_t = Rc::clone(&eo);
                    let cls_del = class_key.clone();
                    trash_btn.connect_clicked(move |_| {
                        c_t.mutate_pinned(|m| {
                            m.unpin_at(idx);
                        });
                        if eo_t.borrow().as_deref() == Some(cls_del.as_str()) {
                            *eo_t.borrow_mut() = None;
                        }
                    });
                }

                let main_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                main_row.append(&grip);
                main_row.append(&num_badge);
                main_row.append(&thumb);
                main_row.append(&labels);
                main_row.append(&up_btn);
                main_row.append(&down_btn);
                main_row.append(&edit_btn);
                main_row.append(&trash_btn);

                // Inline Override Drawer
                let ov_entry = gtk4::Entry::new();
                ov_entry.set_placeholder_text(Some("XDG icon name or /path/to/icon.svg"));
                ov_entry.set_text(active_override.as_deref().unwrap_or(""));
                ov_entry.set_hexpand(true);
                ov_entry.add_css_class("text-entry");

                let save_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
                save_inner.append(&UiIcon::Check.image(12, pal.on_primary));
                save_inner.append(&gtk4::Label::new(Some("Save")));
                let save_btn = gtk4::Button::new();
                save_btn.set_child(Some(&save_inner));
                save_btn.add_css_class("primary-pill");

                let inline_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                inline_bar.add_css_class("inset-card");
                inline_bar.set_margin_top(10);
                inline_bar.append(&ov_entry);
                inline_bar.append(&save_btn);

                if active_override.is_some() {
                    let clear_btn = gtk4::Button::with_label("Clear");
                    clear_btn.add_css_class("tonal-pill");
                    let c_cl = c.clone();
                    let eo_cl = Rc::clone(&eo);
                    let cls_cl = class_key.clone();
                    clear_btn.connect_clicked(move |_| {
                        *eo_cl.borrow_mut() = None;
                        c_cl.mutate_config_reload_icons(|m| {
                            m.remove_icon_override(&cls_cl);
                        });
                    });
                    inline_bar.append(&clear_btn);
                }

                let drawer_rev = gtk4::Revealer::new();
                drawer_rev.set_transition_type(gtk4::RevealerTransitionType::SlideDown);
                drawer_rev.set_transition_duration(150);
                drawer_rev.set_reveal_child(is_editing);
                drawer_rev.set_child(Some(&inline_bar));

                let save_action = {
                    let c_sv = c.clone();
                    let eo_sv = Rc::clone(&eo);
                    let cls_sv = class_key.clone();
                    let entry_sv = ov_entry.clone();
                    move || {
                        let val = entry_sv.text().trim().to_string();
                        *eo_sv.borrow_mut() = None;
                        c_sv.mutate_config_reload_icons(|m| {
                            m.set_icon_override(&cls_sv, &val);
                        });
                    }
                };
                {
                    let sa = save_action.clone();
                    save_btn.connect_clicked(move |_| sa());
                }
                ov_entry.connect_activate(move |_| save_action());

                {
                    let eo_e = Rc::clone(&eo);
                    let cls_e = class_key.clone();
                    let rev_e = drawer_rev.clone();
                    let btn_e = edit_btn.clone();
                    let has_ov = active_override.is_some();
                    let oe = ov_entry.clone();
                    edit_btn.connect_clicked(move |_| {
                        let now_open = {
                            let mut cur = eo_e.borrow_mut();
                            if cur.as_deref() == Some(cls_e.as_str()) {
                                *cur = None;
                                false
                            } else {
                                *cur = Some(cls_e.clone());
                                true
                            }
                        };
                        rev_e.set_reveal_child(now_open);
                        if now_open || has_ov {
                            btn_e.add_css_class("active");
                        } else {
                            btn_e.remove_css_class("active");
                        }
                        if now_open {
                            oe.grab_focus();
                        }
                    });
                }

                let card = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                card.add_css_class("pinned-row-card");
                card.append(&main_row);
                card.append(&drawer_rev);
                list_box.append(&card);
            }
        }
    };

    let rebuild_picker_list = {
        let list_box = picker_list_box.clone();
        move |c: &AppController| {
            clear_box(&list_box);
            let pal = c.palette();

            let rows_data: Vec<(String, String, Option<String>, bool)> = c.with_model(|m| {
                m.filtered_installed_apps()
                    .into_iter()
                    .map(|app| {
                        (
                            app.name.clone(),
                            app.class_name.clone(),
                            app.icon.clone(),
                            m.is_pinned(&app.class_name),
                        )
                    })
                    .collect()
            });

            if rows_data.is_empty() {
                let lbl = gtk4::Label::new(Some("No matching .desktop applications found."));
                lbl.set_xalign(0.0);
                lbl.add_css_class("row-subtitle");
                lbl.set_margin_top(10);
                lbl.set_margin_bottom(14);
                lbl.set_margin_start(18);
                lbl.set_margin_end(18);
                list_box.append(&lbl);
                return;
            }

            for (name, class_name, icon_name, is_pinned) in rows_data {
                let div = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                div.add_css_class("pref-divider");
                div.set_margin_start(18);
                div.set_margin_end(18);
                list_box.append(&div);

                let tex = c.with_icons(|ic| {
                    ic.cached_for_class(&class_name)
                        .or_else(|| {
                            icon_name
                                .as_deref()
                                .and_then(|n| ic.cached_for_icon_name(n))
                        })
                        .cloned()
                });
                let thumb = app_thumb_widget(tex.as_ref(), &class_name, 26);

                let title = gtk4::Label::new(Some(&name));
                title.set_xalign(0.0);
                title.add_css_class("row-title");
                let sub = gtk4::Label::new(Some(&class_name));
                sub.set_xalign(0.0);
                sub.add_css_class("muted-label");

                let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                labels.set_hexpand(true);
                labels.set_valign(gtk4::Align::Center);
                labels.append(&title);
                labels.append(&sub);

                let action_widget: gtk4::Widget = if is_pinned {
                    let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
                    pill.add_css_class("badge-pill");
                    pill.set_valign(gtk4::Align::Center);
                    pill.append(&UiIcon::Check.image(12, pal.on_secondary_container));
                    pill.append(&gtk4::Label::new(Some("Pinned")));
                    pill.upcast()
                } else {
                    let pin_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
                    pin_box.append(&UiIcon::Plus.image(12, pal.on_primary));
                    pin_box.append(&gtk4::Label::new(Some("Pin")));
                    let pin_btn = gtk4::Button::new();
                    pin_btn.set_child(Some(&pin_box));
                    pin_btn.add_css_class("primary-pill");
                    pin_btn.set_valign(gtk4::Align::Center);
                    let c_p = c.clone();
                    let cls_p = class_name.clone();
                    pin_btn.connect_clicked(move |_| {
                        c_p.mutate_pinned(|m| {
                            m.pin_app(&cls_p);
                        });
                    });
                    pin_btn.upcast()
                };

                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
                row.set_margin_top(10);
                row.set_margin_bottom(10);
                row.set_margin_start(18);
                row.set_margin_end(18);
                row.append(&thumb);
                row.append(&labels);
                row.append(&action_widget);
                list_box.append(&row);
            }
        }
    };

    let rebuild_overrides_list = {
        let list_box = overrides_list_box.clone();
        move |c: &AppController| {
            clear_box(&list_box);
            let pal = c.palette();
            let overrides: Vec<(String, String)> = c.with_model(|m| {
                m.config
                    .icon_overrides
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            });

            for (cls, icon_val) in overrides {
                let div = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
                div.add_css_class("pref-divider");
                div.set_margin_start(18);
                div.set_margin_end(18);
                list_box.append(&div);

                let title = gtk4::Label::new(Some(&cls));
                title.set_xalign(0.0);
                title.add_css_class("row-title");
                let sub = gtk4::Label::new(Some(&icon_val));
                sub.set_xalign(0.0);
                sub.add_css_class("muted-label");

                let labels = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                labels.set_hexpand(true);
                labels.set_valign(gtk4::Align::Center);
                labels.append(&title);
                labels.append(&sub);

                let del_btn = gtk4::Button::new();
                del_btn.set_child(Some(&UiIcon::Trash.image(13, pal.text_secondary)));
                del_btn.add_css_class("icon-action-btn");
                del_btn.add_css_class("danger");
                let c_r = c.clone();
                let key_r = cls.clone();
                del_btn.connect_clicked(move |_| {
                    c_r.mutate_config_reload_icons(|m| {
                        m.remove_icon_override(&key_r);
                    });
                });

                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                row.set_margin_top(10);
                row.set_margin_bottom(10);
                row.set_margin_start(18);
                row.set_margin_end(18);
                row.append(&labels);
                row.append(&del_btn);
                list_box.append(&row);
            }
        }
    };

    // Initial render
    sync_shelf(ctrl);
    rebuild_pinned_cards(ctrl);
    rebuild_picker_list(ctrl);
    rebuild_overrides_list(ctrl);

    // Scoped reactive updates
    let eo_esc = Rc::clone(&editing_override);
    let eo_sync = Rc::clone(&editing_override);
    let rbc_esc = rebuild_pinned_cards.clone();
    let ctrl_esc = ctrl.clone();

    ctrl.connect_changed(move |c, scope| {
        let pal = c.palette();
        if scope.intersects(ChangeScope::THEME_MODE) {
            UiIcon::Search.apply_to(&search_icon, pal.text_muted);
            UiIcon::Plus.apply_to(&add_plus_icon, pal.text);
        }

        if scope.intersects(
            ChangeScope::PINNED
                .union(ChangeScope::ICONS)
                .union(ChangeScope::THEME_MODE),
        ) {
            sync_shelf(c);
        }

        if scope.intersects(ChangeScope::PINNED.union(ChangeScope::THEME_MODE))
            || (scope.intersects(ChangeScope::ICONS) && eo_sync.borrow().is_none())
        {
            rebuild_pinned_cards(c);
        }

        if scope.intersects(
            ChangeScope::SEARCH
                .union(ChangeScope::PINNED)
                .union(ChangeScope::ICONS)
                .union(ChangeScope::THEME_MODE),
        ) {
            rebuild_picker_list(c);
        }

        if scope.intersects(ChangeScope::CONFIG.union(ChangeScope::THEME_MODE)) {
            rebuild_overrides_list(c);
        }
    });

    let close_drawers: Box<dyn Fn() -> bool> = Box::new(move || {
        if eo_esc.borrow_mut().take().is_some() {
            rbc_esc(&ctrl_esc);
            return true;
        }
        false
    });

    (root, close_drawers)
}

fn clear_box(bx: &gtk4::Box) {
    while let Some(child) = bx.first_child() {
        bx.remove(&child);
    }
}
