//! Settings page builders wired to `AppController` with scoped minimal updates.

pub mod appearance;
pub mod launcher;
pub mod layout;
pub mod pinned;
pub mod snappy;

use gtk4::prelude::*;

/// Wraps a page root box inside a smoothly scrollable centered column (max 880 px wide).
pub fn wrap_page_scroll(page_box: &gtk4::Box) -> gtk4::ScrolledWindow {
    page_box.set_margin_top(20);
    page_box.set_margin_bottom(28);
    page_box.set_margin_start(28);
    page_box.set_margin_end(28);

    let clamp = crate::widgets::ClampBox::new(880);
    clamp.set_child(Some(page_box));

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));
    scroll
}
