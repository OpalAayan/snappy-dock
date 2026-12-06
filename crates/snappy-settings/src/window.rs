//! Root Material 3 GTK4 shell window (`dev.snappydock.settings`) for Hyprland.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, glib};

use crate::controller::{AppController, ChangeScope};
use crate::icons::UiIcon;
use crate::model::{DockStatus, Page};
use crate::pages;
use crate::theme::build_css;

/// Builds and presents the main `ApplicationWindow` with sidebar navigation,
/// draggable header bar, 165 Hz `gtk::Stack`, and global keyboard shortcuts.
pub fn build_and_present(app: &gtk4::Application) {
    let ctrl = AppController::new();
    let p = ctrl.palette();

    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Snappy Dock Settings")
        .default_width(1120)
        .default_height(760)
        .resizable(true)
        .decorated(false)
        .build();
    window.set_size_request(680, 520);
    window.add_css_class("app-window");

    // Apply initial CSS theme stylesheet
    let css_provider = gtk4::CssProvider::new();
    let initial_dark = ctrl.with_model(|m| m.dark_mode);
    css_provider.load_from_string(&build_css(initial_dark));
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &css_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    // ── Left Sidebar ──────────────────────────────────────────────────────
    let brand_icon = UiIcon::Bolt.image(18, p.on_primary);
    let brand_badge = gtk4::CenterBox::new();
    brand_badge.add_css_class("brand-badge");
    brand_badge.set_size_request(34, 34);
    brand_badge.set_halign(gtk4::Align::Start);
    brand_badge.set_valign(gtk4::Align::Center);
    brand_badge.set_hexpand(false);
    brand_badge.set_vexpand(false);
    brand_icon.set_halign(gtk4::Align::Center);
    brand_icon.set_valign(gtk4::Align::Center);
    brand_badge.set_center_widget(Some(&brand_icon));

    let brand_title = gtk4::Label::new(Some("Snappy Dock"));
    brand_title.set_xalign(0.0);
    brand_title.add_css_class("brand-title");
    let brand_ver = gtk4::Label::new(Some(&format!("v{}", env!("CARGO_PKG_VERSION"))));
    brand_ver.set_xalign(0.0);
    brand_ver.add_css_class("brand-version");

    let brand_text = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    brand_text.set_valign(gtk4::Align::Center);
    brand_text.set_hexpand(false);
    brand_text.append(&brand_title);
    brand_text.append(&brand_ver);

    let brand_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    brand_row.set_hexpand(false);
    brand_row.set_vexpand(false);
    brand_row.set_margin_top(16);
    brand_row.set_margin_bottom(14);
    brand_row.set_margin_start(16);
    brand_row.set_margin_end(16);
    brand_row.append(&brand_badge);
    brand_row.append(&brand_text);

    let brand_handle = gtk4::WindowHandle::new();
    brand_handle.set_hexpand(false);
    brand_handle.set_vexpand(false);
    brand_handle.set_child(Some(&brand_row));

    let nav_col = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    nav_col.set_margin_top(6);
    nav_col.set_margin_start(10);
    nav_col.set_margin_end(10);

    let mut nav_items: Vec<(Page, gtk4::Button, crate::icons::FixedIconWidget)> =
        Vec::with_capacity(Page::ALL.len());
    for &page in Page::ALL {
        let active = page == Page::Layout;
        let icon_img = page_icon(page).image(
            16,
            if active {
                p.on_secondary_container
            } else {
                p.text_secondary
            },
        );
        let lbl = gtk4::Label::new(Some(page.title()));
        lbl.set_xalign(0.0);
        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        lbl.set_hexpand(true);
        let hint = gtk4::Label::new(Some(page.shortcut()));
        hint.add_css_class("muted-label");

        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        row.append(&icon_img);
        row.append(&lbl);
        row.append(&hint);

        let btn = gtk4::Button::new();
        btn.set_child(Some(&row));
        btn.add_css_class("nav-pill");
        if active {
            btn.add_css_class("active");
        }
        let c = ctrl.clone();
        btn.connect_clicked(move |_| c.set_active_page(page));
        nav_col.append(&btn);
        nav_items.push((page, btn, icon_img));
    }

    let sidebar_spacer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    sidebar_spacer.set_vexpand(true);

    // Dock status card in sidebar footer
    let status_dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    status_dot.set_valign(gtk4::Align::Center);
    status_dot.add_css_class("status-dot");

    let status_title = gtk4::Label::new(None);
    status_title.set_xalign(0.0);
    status_title.set_hexpand(true);
    status_title.add_css_class("row-title");

    let status_action_btn = gtk4::Button::new();
    let status_action_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    let status_action_icon = UiIcon::Refresh.image(12, p.text);
    let status_action_lbl = gtk4::Label::new(Some("Reload"));
    status_action_inner.append(&status_action_icon);
    status_action_inner.append(&status_action_lbl);
    status_action_btn.set_child(Some(&status_action_inner));
    {
        let c = ctrl.clone();
        status_action_btn.connect_clicked(move |_| {
            let st = c.with_model(|m| m.dock_status.clone());
            match st {
                DockStatus::Running(_) => c.reload_dock(),
                DockStatus::NotRunning => c.start_dock(),
                DockStatus::Error(_) => c.refresh_status(),
            }
        });
    }

    let status_top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    status_top.append(&status_dot);
    status_top.append(&status_title);
    status_top.append(&status_action_btn);

    let status_sub = gtk4::Label::new(None);
    status_sub.set_xalign(0.0);
    status_sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    status_sub.add_css_class("muted-label");

    let status_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    status_card.add_css_class("inset-card");
    status_card.append(&status_top);
    status_card.append(&status_sub);

    // Light / Dark Mode Toggle
    let theme_btn_icon = UiIcon::Sun.image(15, p.text_secondary);
    let theme_btn_lbl = gtk4::Label::new(Some("Light Mode"));
    let theme_btn_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    theme_btn_inner.append(&theme_btn_icon);
    theme_btn_inner.append(&theme_btn_lbl);
    let theme_btn = gtk4::Button::new();
    theme_btn.set_child(Some(&theme_btn_inner));
    theme_btn.add_css_class("tonal-pill");
    {
        let c = ctrl.clone();
        theme_btn.connect_clicked(move |_| c.toggle_dark_mode());
    }

    let footer = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    footer.set_margin_top(8);
    footer.set_margin_bottom(12);
    footer.set_margin_start(12);
    footer.set_margin_end(12);
    footer.append(&status_card);
    footer.append(&theme_btn);

    let sidebar = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    sidebar.set_width_request(210);
    sidebar.set_hexpand(false);
    sidebar.add_css_class("sidebar");
    sidebar.append(&brand_handle);
    sidebar.append(&nav_col);
    sidebar.append(&sidebar_spacer);
    sidebar.append(&footer);

    // ── Header Bar ────────────────────────────────────────────────────────
    let header_title = gtk4::Label::new(Some(Page::Layout.title()));
    header_title.set_xalign(0.0);
    header_title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    header_title.add_css_class("header-title");
    let header_sub = gtk4::Label::new(Some(Page::Layout.subtitle()));
    header_sub.set_xalign(0.0);
    header_sub.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    header_sub.add_css_class("header-subtitle");

    let title_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    title_box.set_hexpand(true);
    title_box.append(&header_title);
    title_box.append(&header_sub);

    let title_handle = gtk4::WindowHandle::new();
    title_handle.set_hexpand(true);
    title_handle.set_child(Some(&title_box));

    let live_lbl = gtk4::Label::new(Some("Live"));
    live_lbl.add_css_class("dim-label");
    let live_switch = crate::widgets::M3SwitchWidget::new(ctrl.with_model(|m| m.live_apply), p);
    {
        let c = ctrl.clone();
        live_switch.connect_toggled(move |active| {
            if !c.is_syncing() {
                c.toggle_live_apply(active);
            }
        });
    }

    let revert_icon = UiIcon::Revert.image(13, p.text_muted);
    let revert_lbl = gtk4::Label::new(Some("Revert"));
    let revert_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    revert_inner.append(&revert_icon);
    revert_inner.append(&revert_lbl);
    let revert_btn = gtk4::Button::new();
    revert_btn.set_child(Some(&revert_inner));
    revert_btn.add_css_class("tonal-pill");
    {
        let c = ctrl.clone();
        revert_btn.connect_clicked(move |_| c.revert_session());
    }

    let reset_icon = UiIcon::Reset.image(13, p.text_secondary);
    let reset_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    reset_inner.append(&reset_icon);
    reset_inner.append(&gtk4::Label::new(Some("Reset")));
    let reset_btn = gtk4::Button::new();
    reset_btn.set_child(Some(&reset_inner));
    reset_btn.add_css_class("tonal-pill");
    {
        let c = ctrl.clone();
        reset_btn.connect_clicked(move |_| c.reset_defaults());
    }

    let apply_icon = UiIcon::Check.image(13, p.text_muted);
    let apply_lbl = gtk4::Label::new(Some("Saved"));
    let apply_inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    apply_inner.append(&apply_icon);
    apply_inner.append(&apply_lbl);
    let apply_btn = gtk4::Button::new();
    apply_btn.set_child(Some(&apply_inner));
    apply_btn.add_css_class("primary-pill");
    apply_btn.add_css_class("soft-disabled");
    {
        let c = ctrl.clone();
        apply_btn.connect_clicked(move |_| c.apply_now(true));
    }

    let close_icon = UiIcon::Close.image(14, p.text_secondary);
    let close_btn = gtk4::Button::new();
    close_btn.set_child(Some(&close_icon));
    close_btn.add_css_class("close-btn");
    {
        let w = window.clone();
        close_btn.connect_clicked(move |_| w.close());
    }

    let actions_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions_row.set_valign(gtk4::Align::Center);
    actions_row.append(&live_lbl);
    actions_row.append(&live_switch);
    actions_row.append(&revert_btn);
    actions_row.append(&reset_btn);
    actions_row.append(&apply_btn);
    actions_row.append(&close_btn);

    let header_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    header_bar.add_css_class("header-bar");
    header_bar.append(&title_handle);
    header_bar.append(&actions_row);

    // ── Pages Stack (all 5 constructed once, swapped by GPU Crossfade) ─────
    let stack = gtk4::Stack::new();
    stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
    stack.set_transition_duration(140);
    stack.set_hexpand(true);
    stack.set_vexpand(true);

    let layout_page = pages::layout::build(&ctrl);
    let snappy_page = pages::snappy::build(&ctrl);
    let (appearance_page, close_appearance_drawers) = pages::appearance::build(&ctrl);
    let launcher_page = pages::launcher::build(&ctrl);
    let (pinned_page, close_pinned_drawers) = pages::pinned::build(&ctrl);

    stack.add_named(&pages::wrap_page_scroll(&layout_page), Some(Page::Layout.id()));
    stack.add_named(&pages::wrap_page_scroll(&snappy_page), Some(Page::Snappy.id()));
    stack.add_named(&pages::wrap_page_scroll(&appearance_page), Some(Page::Appearance.id()));
    stack.add_named(&pages::wrap_page_scroll(&launcher_page), Some(Page::Launcher.id()));
    stack.add_named(&pages::wrap_page_scroll(&pinned_page), Some(Page::Pinned.id()));
    stack.set_visible_child_name(Page::Layout.id());

    let right_pane = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    right_pane.set_hexpand(true);
    right_pane.set_vexpand(true);
    right_pane.append(&header_bar);
    right_pane.append(&stack);

    let root_split = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    root_split.add_css_class("root-split");
    root_split.set_hexpand(true);
    root_split.set_vexpand(true);
    root_split.set_start_child(Some(&sidebar));
    root_split.set_end_child(Some(&right_pane));
    root_split.set_resize_start_child(false);
    root_split.set_shrink_start_child(false);
    root_split.set_resize_end_child(true);
    root_split.set_shrink_end_child(true);
    root_split.set_wide_handle(false);
    root_split.set_position(252);
    root_split.connect_position_notify(|paned| {
        const MIN_SIDEBAR_W: i32 = 210;
        let w = paned.width();
        let max_w = if w > 0 {
            380.min((w - 420).max(MIN_SIDEBAR_W))
        } else {
            380
        };
        let pos = paned.position();
        if pos < MIN_SIDEBAR_W {
            paned.set_position(MIN_SIDEBAR_W);
        } else if pos > max_w {
            paned.set_position(max_w);
        }
    });
    window.set_child(Some(&root_split));

    // ── Shell Sync Helper ─────────────────────────────────────────────────
    let sync_shell = {
        let css = css_provider.clone();
        let st = stack.clone();
        let nav_items = nav_items;
        let header_title = header_title;
        let header_sub = header_sub;
        let live_switch = live_switch;
        let revert_btn = revert_btn;
        let revert_icon = revert_icon;
        let reset_icon = reset_icon;
        let apply_btn = apply_btn;
        let apply_icon = apply_icon;
        let apply_lbl = apply_lbl;
        let close_icon = close_icon;
        let brand_icon = brand_icon;
        let status_dot = status_dot;
        let status_title = status_title;
        let status_sub = status_sub;
        let status_action_btn = status_action_btn;
        let status_action_icon = status_action_icon;
        let status_action_lbl = status_action_lbl;
        let theme_btn_icon = theme_btn_icon;
        let theme_btn_lbl = theme_btn_lbl;

        Rc::new(move |c: &AppController, scope: ChangeScope| {
            let pal = c.palette();
            let (dark_mode, active_page, live_apply, unsaved, differs, status) =
                c.with_model(|m| {
                    (
                        m.dark_mode,
                        m.active_page,
                        m.live_apply,
                        m.has_unsaved_changes(),
                        m.differs_from_session_start(),
                        m.dock_status.clone(),
                    )
                });
            let toast = c.toast();

            if scope.intersects(ChangeScope::THEME_MODE) {
                css.load_from_string(&build_css(dark_mode));
                live_switch.set_palette(pal);
                UiIcon::Bolt.apply_to(&brand_icon, pal.on_primary);
                UiIcon::Reset.apply_to(&reset_icon, pal.text_secondary);
                UiIcon::Close.apply_to(&close_icon, pal.text_secondary);
                if dark_mode {
                    UiIcon::Sun.apply_to(&theme_btn_icon, pal.text_secondary);
                    theme_btn_lbl.set_text("Light Mode");
                } else {
                    UiIcon::Moon.apply_to(&theme_btn_icon, pal.text_secondary);
                    theme_btn_lbl.set_text("Dark Mode");
                }
            }

            if scope.intersects(ChangeScope::HEADER.union(ChangeScope::THEME_MODE)) {
                st.set_visible_child_name(active_page.id());
                header_title.set_text(active_page.title());
                header_sub.set_text(active_page.subtitle());

                for &(p_kind, ref btn, ref img) in &nav_items {
                    let is_act = p_kind == active_page;
                    if is_act {
                        btn.add_css_class("active");
                    } else {
                        btn.remove_css_class("active");
                    }
                    page_icon(p_kind).apply_to(
                        img,
                        if is_act {
                            pal.on_secondary_container
                        } else {
                            pal.text_secondary
                        },
                    );
                }

                if live_switch.is_active() != live_apply {
                    live_switch.set_active(live_apply);
                }
                revert_btn.set_sensitive(differs);
                UiIcon::Revert.apply_to(&revert_icon, if differs { pal.text } else { pal.text_muted });

                apply_btn.remove_css_class("soft-disabled");
                apply_btn.remove_css_class("toast-error");
                if let Some((ref msg, is_err)) = toast {
                    apply_lbl.set_text(msg);
                    if is_err {
                        apply_btn.add_css_class("toast-error");
                        UiIcon::Warning.apply_to(&apply_icon, pal.danger);
                    } else {
                        UiIcon::Check.apply_to(&apply_icon, pal.on_primary);
                    }
                } else if unsaved {
                    apply_lbl.set_text("Apply");
                    UiIcon::Check.apply_to(&apply_icon, pal.on_primary);
                } else {
                    apply_lbl.set_text("Saved");
                    apply_btn.add_css_class("soft-disabled");
                    UiIcon::Check.apply_to(&apply_icon, pal.text_muted);
                }
            }

            if scope.intersects(ChangeScope::STATUS.union(ChangeScope::THEME_MODE)) {
                status_dot.remove_css_class("running");
                status_dot.remove_css_class("stopped");
                status_dot.remove_css_class("warning");
                status_action_btn.remove_css_class("tonal-pill");
                status_action_btn.remove_css_class("primary-pill");

                match &status {
                    DockStatus::Running(detail) => {
                        let short = detail
                            .strip_prefix("running ")
                            .unwrap_or(detail.as_str())
                            .trim_matches(|ch| ch == '(' || ch == ')');
                        status_dot.add_css_class("running");
                        status_title.set_text("Dock Running");
                        status_sub.set_text(short);
                        status_action_btn.add_css_class("tonal-pill");
                        status_action_lbl.set_text("Reload");
                        UiIcon::Refresh.apply_to(&status_action_icon, pal.text);
                    }
                    DockStatus::NotRunning => {
                        status_dot.add_css_class("stopped");
                        status_title.set_text("Dock Stopped");
                        status_sub.set_text("Changes save to config.ini");
                        status_action_btn.add_css_class("primary-pill");
                        status_action_lbl.set_text("Start");
                        UiIcon::Play.apply_to(&status_action_icon, pal.on_primary);
                    }
                    DockStatus::Error(err) => {
                        status_dot.add_css_class("warning");
                        status_title.set_text("IPC Warning");
                        status_sub.set_text(err);
                        status_action_btn.add_css_class("tonal-pill");
                        status_action_lbl.set_text("Retry");
                        UiIcon::Refresh.apply_to(&status_action_icon, pal.text);
                    }
                }
            }
        })
    };

    sync_shell(&ctrl, ChangeScope::ALL);
    {
        let ss = Rc::clone(&sync_shell);
        ctrl.connect_changed(move |c, scope| ss(c, scope));
    }

    // ── Global Keyboard Shortcuts (Ctrl+Q, Ctrl+S, Alt+1..5, Escape) ──────
    let key_ctrl = gtk4::EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let c = ctrl.clone();
        let w = window.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, modifiers| {
            if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                match key {
                    gdk::Key::q | gdk::Key::Q => {
                        w.close();
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::s | gdk::Key::S => {
                        c.apply_now(true);
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }

            if modifiers.contains(gdk::ModifierType::ALT_MASK) {
                let target = match key {
                    gdk::Key::_1 => Some(Page::Layout),
                    gdk::Key::_2 => Some(Page::Snappy),
                    gdk::Key::_3 => Some(Page::Appearance),
                    gdk::Key::_4 => Some(Page::Launcher),
                    gdk::Key::_5 => Some(Page::Pinned),
                    _ => None,
                };
                if let Some(page) = target {
                    c.set_active_page(page);
                    return glib::Propagation::Stop;
                }
            }

            if key == gdk::Key::Escape {
                if close_appearance_drawers() || close_pinned_drawers() {
                    return glib::Propagation::Stop;
                }
                w.close();
                return glib::Propagation::Stop;
            }

            glib::Propagation::Proceed
        });
    }
    window.add_controller(key_ctrl);

    window.present();
}

const fn page_icon(page: Page) -> UiIcon {
    match page {
        Page::Layout => UiIcon::Layout,
        Page::Snappy => UiIcon::Motion,
        Page::Appearance => UiIcon::Palette,
        Page::Launcher => UiIcon::Launcher,
        Page::Pinned => UiIcon::Pin,
    }
}
