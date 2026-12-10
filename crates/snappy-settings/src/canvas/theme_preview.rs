//! Live Theme & Context Menu GPU preview canvas (`ThemePreviewWidget`).

use std::borrow::Cow;
use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene, pango};
use snappy_core::config::{DockConfig, LauncherPos};

use crate::canvas::{
    TextAlign, draw_dot_grid, draw_icon_or_monogram, draw_pango_text, fallback_preview_items,
    fill_circle, fill_rounded_rect, rounded_rect, stroke_rounded_rect,
};
use crate::icons::PreviewIconItem;
use crate::model::friendly_app_label;
use crate::theme::{Palette, rgba_with_alpha, to_gdk_rgba};

const WIDGET_HEIGHT: i32 = 180;
const MAX_MINI_APPS: usize = 5;

struct ThemePreviewInner {
    palette: Palette,
    cfg: DockConfig,
    items: Vec<PreviewIconItem>,
}

impl Default for ThemePreviewInner {
    fn default() -> Self {
        Self {
            palette: Palette::DARK,
            cfg: DockConfig::default(),
            items: Vec::new(),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ThemePreviewWidget {
        pub(super) inner: RefCell<ThemePreviewInner>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ThemePreviewWidget {
        const NAME: &'static str = "SnappyThemePreviewWidget";
        type Type = super::ThemePreviewWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for ThemePreviewWidget {}

    impl WidgetImpl for ThemePreviewWidget {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (260, 560, -1, -1),
                gtk4::Orientation::Vertical => (WIDGET_HEIGHT, WIDGET_HEIGHT, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w <= 24.0 || h <= 24.0 {
                return;
            }
            self.obj().draw_snapshot(snapshot, w, h);
        }
    }
}

glib::wrapper! {
    /// Hardware-clipped live preview of dock pill and themed context menu card.
    pub struct ThemePreviewWidget(ObjectSubclass<imp::ThemePreviewWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl ThemePreviewWidget {
    pub fn new(palette: Palette, cfg: &DockConfig, items: Vec<PreviewIconItem>) -> Self {
        let obj: Self = glib::Object::new();
        obj.sync(palette, cfg, items);
        obj
    }

    pub fn sync(&self, palette: Palette, cfg: &DockConfig, items: Vec<PreviewIconItem>) {
        let mut st = self.imp().inner.borrow_mut();
        st.palette = palette;
        st.cfg = cfg.clone();
        st.items = items;
        drop(st);
        self.queue_draw();
    }

    fn draw_snapshot(&self, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
        let widget = self.upcast_ref::<gtk4::Widget>();
        let st = self.imp().inner.borrow();
        let p = st.palette;
        let cfg = &st.cfg;

        let apps: Cow<'_, [PreviewIconItem]> = if st.items.is_empty() {
            Cow::Owned(fallback_preview_items(MAX_MINI_APPS))
        } else {
            Cow::Borrowed(&st.items[..st.items.len().min(MAX_MINI_APPS)])
        };

        let is_dark = p.bg.red() < 0.5;
        let preview_bg = if is_dark {
            gtk4::gdk::RGBA::new(0.078, 0.075, 0.098, 1.0) // #141319 charcoal-lavender
        } else {
            p.bg
        };
        let preview_grid = if is_dark {
            gtk4::gdk::RGBA::new(0.224, 0.212, 0.259, 1.0) // #393642
        } else {
            p.outline_variant
        };
        let viewport = graphene::Rect::new(0.0, 0.0, w, h);
        snapshot.push_rounded_clip(&rounded_rect(&viewport, 12.0));
        snapshot.append_color(&preview_bg, &viewport);
        draw_dot_grid(
            snapshot,
            &viewport,
            14.0,
            0.85,
            &rgba_with_alpha(preview_grid, 0.45),
        );

        let has_launcher = cfg.launcher_pos != LauncherPos::None;
        let slot_count = apps.len() + usize::from(has_launcher);
        let mini_icon = (cfg.icon_size as f32 * 0.56).clamp(20.0, 32.0);
        let item_pad = 4.0;
        let cell = mini_icon + item_pad * 2.0;
        let spacing = (cfg.icon_spacing as f32 * 0.85).clamp(1.0, 10.0);
        let dock_pad_x = 8.0;
        let dock_pad_top = 5.0;
        let dock_pad_bottom = 10.0;

        let content_w = slot_count as f32 * cell + (slot_count.saturating_sub(1)) as f32 * spacing;
        let pill_w = content_w + dock_pad_x * 2.0;
        let pill_h = cell + dock_pad_top + dock_pad_bottom;
        let pill_x = ((w - pill_w) * 0.5).max(8.0);
        let pill_y = (h - pill_h - 10.0).max(8.0);
        let radius = (cfg.theme.radius as f32 * 0.72).clamp(0.0, pill_h * 0.5);

        let dock_rect = graphene::Rect::new(pill_x, pill_y, pill_w, pill_h);
        fill_rounded_rect(snapshot, &dock_rect, radius, &to_gdk_rgba(cfg.theme.bg));
        if cfg.theme.border_width > 0 {
            stroke_rounded_rect(
                snapshot,
                &dock_rect,
                radius,
                (cfg.theme.border_width as f32).min(4.0),
                &to_gdk_rgba(cfg.theme.border_color),
            );
        }

        let start_x = pill_x + dock_pad_x;
        let icon_y = pill_y + dock_pad_top + item_pad;
        let dot_y = pill_y + pill_h - 5.5;
        let active_idx = usize::from(has_launcher && cfg.launcher_pos == LauncherPos::Start);
        let mut cursor_x = start_x;
        let mut active_slot_cx = pill_x + pill_w * 0.5;
        let mut active_app_title = apps
            .first()
            .map(|a| friendly_app_label(&a.class_name))
            .unwrap_or_else(|| "Firefox".to_string());

        let text_col = to_gdk_rgba(cfg.theme.text_color);
        let launcher_hover_col = to_gdk_rgba(cfg.theme.launcher_hover_bg);
        let icon_hover_col = to_gdk_rgba(cfg.theme.icon_hover_bg);
        let dot_active_col = to_gdk_rgba(cfg.theme.dot_active);
        let dot_running_col = to_gdk_rgba(cfg.theme.dot_running);

        let draw_launcher = |snap: &gtk4::Snapshot, lx: f32| {
            if cfg.launcher_hover_bg {
                let hr =
                    graphene::Rect::new(lx - 1.0, icon_y - item_pad + 1.0, cell + 2.0, cell - 2.0);
                fill_rounded_rect(
                    snap,
                    &hr,
                    (cell * 0.25).clamp(4.0, 9.0),
                    &launcher_hover_col,
                );
            }
            let cx = lx + cell * 0.5;
            let cy = icon_y + mini_icon * 0.5;
            let step = (mini_icon * 0.23).clamp(4.5, 7.5);
            for gy in -1..=1 {
                for gx in -1..=1 {
                    fill_circle(
                        snap,
                        cx + gx as f32 * step,
                        cy + gy as f32 * step,
                        1.45,
                        &text_col,
                    );
                }
            }
        };

        if cfg.launcher_pos == LauncherPos::Start {
            draw_launcher(snapshot, cursor_x);
            cursor_x += cell + spacing;
        }

        for (i, app) in apps.iter().enumerate() {
            let slot_idx = i + usize::from(cfg.launcher_pos == LauncherPos::Start);
            let cx = cursor_x + cell * 0.5;
            if slot_idx == active_idx || (i == 0 && cfg.launcher_pos != LauncherPos::Start) {
                active_slot_cx = cx;
                active_app_title = if app.label.is_empty() {
                    friendly_app_label(&app.class_name)
                } else {
                    app.label.clone()
                };
                if cfg.icon_hover_bg {
                    let hr = graphene::Rect::new(
                        cursor_x + item_pad - 2.0,
                        icon_y - 2.0,
                        mini_icon + 4.0,
                        mini_icon + 4.0,
                    );
                    fill_rounded_rect(
                        snapshot,
                        &hr,
                        (mini_icon * 0.25).clamp(4.0, 9.0),
                        &icon_hover_col,
                    );
                }
            }

            let irec = graphene::Rect::new(cursor_x + item_pad, icon_y, mini_icon, mini_icon);
            draw_icon_or_monogram(widget, snapshot, &irec, app, p, 1.0);

            if i == 0 {
                let dpill = graphene::Rect::new(cx - 5.5, dot_y - 1.5, 11.0, 3.0);
                fill_rounded_rect(snapshot, &dpill, 1.5, &dot_active_col);
            } else if i == 1 || i == 3 {
                fill_circle(snapshot, cx, dot_y, 1.8, &dot_running_col);
            }

            cursor_x += cell + spacing;
        }

        if cfg.launcher_pos == LauncherPos::End {
            draw_launcher(snapshot, cursor_x);
        }

        // Themed Context Menu Popup Preview
        let menu_w = 190.0_f32;
        let menu_h = 84.0_f32;
        let menu_x = (active_slot_cx - menu_w * 0.25).clamp(12.0, (w - menu_w - 12.0).max(12.0));
        let menu_y = (pill_y - menu_h - 10.0).max(8.0);
        let menu_rect = graphene::Rect::new(menu_x, menu_y, menu_w, menu_h);

        let menu_bg = to_gdk_rgba(cfg.theme.menu_bg);
        let menu_border = to_gdk_rgba(cfg.theme.menu_border);
        let menu_hover = to_gdk_rgba(cfg.theme.menu_hover_bg);
        let menu_text = to_gdk_rgba(cfg.theme.menu_text_color);
        let menu_accent = to_gdk_rgba(cfg.theme.menu_accent);
        let menu_sep = to_gdk_rgba(cfg.theme.menu_separator);

        fill_rounded_rect(snapshot, &menu_rect, 10.0, &menu_bg);
        stroke_rounded_rect(snapshot, &menu_rect, 10.0, 1.0, &menu_border);

        draw_pango_text(
            widget,
            snapshot,
            &active_app_title,
            menu_x + 12.0,
            menu_y + 9.0,
            10.5,
            pango::Weight::Semibold,
            false,
            TextAlign::Start,
            TextAlign::Start,
            &menu_accent,
        );

        let sep_rect = graphene::Rect::new(menu_x + 10.0, menu_y + 27.0, menu_w - 20.0, 1.0);
        snapshot.append_color(&menu_sep, &sep_rect);

        let hover_rect = graphene::Rect::new(menu_x + 6.0, menu_y + 33.0, menu_w - 12.0, 22.0);
        fill_rounded_rect(snapshot, &hover_rect, 6.0, &menu_hover);

        let accent_bar = graphene::Rect::new(menu_x + 7.0, menu_y + 37.0, 2.5, 14.0);
        fill_rounded_rect(snapshot, &accent_bar, 1.25, &menu_accent);

        draw_pango_text(
            widget,
            snapshot,
            "Launch New Window",
            menu_x + 16.0,
            menu_y + 44.0,
            10.0,
            pango::Weight::Medium,
            false,
            TextAlign::Start,
            TextAlign::Center,
            &menu_text,
        );

        draw_pango_text(
            widget,
            snapshot,
            "Unpin from Dock",
            menu_x + 16.0,
            menu_y + 68.0,
            10.0,
            pango::Weight::Normal,
            false,
            TextAlign::Start,
            TextAlign::Center,
            &rgba_with_alpha(menu_text, 0.85),
        );

        snapshot.pop();
        stroke_rounded_rect(snapshot, &viewport, 12.0, 1.0, &preview_grid);
    }
}
