//! Interactive 4-edge monitor placement GPU canvas (`PlacementWidget`).

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene, pango};
use snappy_core::config::{Alignment, Position};

use crate::canvas::{
    TextAlign, draw_dot_grid, draw_pango_text, fill_circle, fill_rounded_rect, rounded_rect,
    stroke_rounded_rect,
};
use crate::theme::{Palette, rgba_with_alpha};

const WIDGET_HEIGHT: i32 = 136;

struct PlacementInner {
    palette: Palette,
    position: Position,
    alignment: Alignment,
    full_width: bool,
    hovered: Option<Position>,
    on_select: Option<Box<dyn Fn(Position)>>,
}

impl Default for PlacementInner {
    fn default() -> Self {
        Self {
            palette: Palette::DARK,
            position: Position::Bottom,
            alignment: Alignment::Center,
            full_width: false,
            hovered: None,
            on_select: None,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct PlacementWidget {
        pub(super) inner: RefCell<PlacementInner>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PlacementWidget {
        const NAME: &'static str = "SnappyPlacementWidget";
        type Type = super::PlacementWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for PlacementWidget {}

    impl WidgetImpl for PlacementWidget {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (220, 420, -1, -1),
                gtk4::Orientation::Vertical => (WIDGET_HEIGHT, WIDGET_HEIGHT, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w <= 20.0 || h <= 20.0 {
                return;
            }
            self.obj().draw_snapshot(snapshot, w, h);
        }
    }
}

glib::wrapper! {
    /// Clickable 4-edge monitor diagram drawn via native GSK GPU primitives.
    pub struct PlacementWidget(ObjectSubclass<imp::PlacementWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl PlacementWidget {
    pub fn new(
        palette: Palette,
        position: Position,
        alignment: Alignment,
        full_width: bool,
    ) -> Self {
        let obj: Self = glib::Object::new();
        {
            let mut st = obj.imp().inner.borrow_mut();
            st.palette = palette;
            st.position = position;
            st.alignment = alignment;
            st.full_width = full_width;
        }
        obj.init_controllers();
        obj
    }

    pub fn sync(
        &self,
        palette: Palette,
        position: Position,
        alignment: Alignment,
        full_width: bool,
    ) {
        let mut st = self.imp().inner.borrow_mut();
        st.palette = palette;
        st.position = position;
        st.alignment = alignment;
        st.full_width = full_width;
        drop(st);
        self.queue_draw();
    }

    pub fn connect_selected(&self, f: impl Fn(Position) + 'static) {
        self.imp().inner.borrow_mut().on_select = Some(Box::new(f));
    }

    fn init_controllers(&self) {
        let motion = gtk4::EventControllerMotion::new();
        let w_m = self.clone();
        motion.connect_motion(move |_, x, y| {
            let hit = hit_test_edge(w_m.width() as f32, w_m.height() as f32, x as f32, y as f32);
            let changed = {
                let mut st = w_m.imp().inner.borrow_mut();
                if st.hovered != hit {
                    st.hovered = hit;
                    true
                } else {
                    false
                }
            };
            if changed {
                w_m.set_cursor_from_name(if hit.is_some() { Some("pointer") } else { None });
                w_m.queue_draw();
            }
        });

        let w_l = self.clone();
        motion.connect_leave(move |_| {
            let changed = w_l.imp().inner.borrow_mut().hovered.take().is_some();
            if changed {
                w_l.set_cursor_from_name(None);
                w_l.queue_draw();
            }
        });
        self.add_controller(motion);

        let click = gtk4::GestureClick::new();
        click.set_button(1);
        let w_c = self.clone();
        click.connect_released(move |_, _, x, y| {
            let hit = hit_test_edge(w_c.width() as f32, w_c.height() as f32, x as f32, y as f32);
            if let Some(pos) = hit {
                let cb = w_c.imp().inner.borrow_mut().on_select.take();
                if let Some(ref f) = cb {
                    f(pos);
                }
                let mut st = w_c.imp().inner.borrow_mut();
                if st.on_select.is_none() {
                    st.on_select = cb;
                }
            }
        });
        self.add_controller(click);
    }

    fn draw_snapshot(&self, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
        let st = self.imp().inner.borrow();
        let p = st.palette;
        let (bezel, screen) = monitor_geometry(w, h);

        // Outer monitor bezel
        fill_rounded_rect(snapshot, &bezel, 12.0, &p.surface_high);
        stroke_rounded_rect(snapshot, &bezel, 12.0, 1.5, &p.outline);

        // Hardware-clipped inner desktop backdrop + 1-pass dot grid
        let is_dark = p.bg.red() < 0.5;
        let screen_bg = if is_dark {
            gtk4::gdk::RGBA::new(0.078, 0.075, 0.098, 1.0) // #141319 charcoal-lavender
        } else {
            p.bg
        };
        let screen_grid = if is_dark {
            gtk4::gdk::RGBA::new(0.224, 0.212, 0.259, 1.0) // #393642
        } else {
            p.outline_variant
        };
        snapshot.push_rounded_clip(&rounded_rect(&screen, 7.0));
        snapshot.append_color(&screen_bg, &screen);
        draw_dot_grid(
            snapshot,
            &screen,
            14.0,
            0.9,
            &rgba_with_alpha(screen_grid, 0.55),
        );

        // 4 clickable edge hit bands
        for pos in [
            Position::Top,
            Position::Bottom,
            Position::Left,
            Position::Right,
        ] {
            let zone = edge_zone_rect(&screen, pos);
            let is_hovered = st.hovered == Some(pos);
            let is_active = st.position == pos;
            if is_hovered || is_active {
                let alpha = if is_hovered { 0.16 } else { 0.08 };
                let col = rgba_with_alpha(p.primary, alpha);
                fill_rounded_rect(snapshot, &zone, 4.0, &col);
            }
        }

        // Dock bar rendered on active edge
        let dock_rect = dock_bar_rect(&screen, st.position, st.alignment, st.full_width);
        let radius = (dock_rect.width().min(dock_rect.height()) * 0.45).min(6.0);
        fill_rounded_rect(snapshot, &dock_rect, radius, &p.primary);

        // Mini app dots inside dock bar
        let is_horiz = matches!(st.position, Position::Top | Position::Bottom);
        let slot_count = if st.full_width { 7 } else { 5 };
        for idx in 0..slot_count {
            let t = (idx as f32 + 0.5) / slot_count as f32;
            let (cx, cy) = if is_horiz {
                let span = (dock_rect.width() - 10.0).max(12.0);
                (
                    dock_rect.x() + 5.0 + t * span,
                    dock_rect.y() + dock_rect.height() * 0.5,
                )
            } else {
                let span = (dock_rect.height() - 10.0).max(12.0);
                (
                    dock_rect.x() + dock_rect.width() * 0.5,
                    dock_rect.y() + 5.0 + t * span,
                )
            };
            fill_circle(snapshot, cx, cy, 2.0, &p.on_primary);
        }

        // Centered metadata badge
        let summary = format!(
            "{:?} · {:?}{}",
            st.position,
            st.alignment,
            if st.full_width { " · Full Width" } else { "" }
        );
        draw_pango_text(
            self.upcast_ref(),
            snapshot,
            &summary,
            screen.x() + screen.width() * 0.5,
            screen.y() + screen.height() * 0.5,
            11.0,
            pango::Weight::Medium,
            false,
            TextAlign::Center,
            TextAlign::Center,
            &p.text_muted,
        );

        snapshot.pop();
        stroke_rounded_rect(snapshot, &screen, 7.0, 1.0, &p.outline_variant);
    }
}

fn monitor_geometry(w: f32, h: f32) -> (graphene::Rect, graphene::Rect) {
    let bw = (w * 0.60).clamp(180.0, 260.0);
    let bh = (h - 16.0).clamp(84.0, 118.0);
    let bx = (w - bw) * 0.5;
    let by = (h - bh) * 0.5;
    let bezel = graphene::Rect::new(bx, by, bw, bh);
    let screen = graphene::Rect::new(
        bx + 7.0,
        by + 7.0,
        (bw - 14.0).max(20.0),
        (bh - 14.0).max(20.0),
    );
    (bezel, screen)
}

fn edge_zone_rect(screen: &graphene::Rect, pos: Position) -> graphene::Rect {
    let strip_v = (screen.height() * 0.25).clamp(16.0, 26.0);
    let strip_h = (screen.width() * 0.19).clamp(22.0, 36.0);
    match pos {
        Position::Top => graphene::Rect::new(
            screen.x() + 26.0,
            screen.y() + 3.0,
            (screen.width() - 52.0).max(20.0),
            strip_v,
        ),
        Position::Bottom => graphene::Rect::new(
            screen.x() + 26.0,
            screen.y() + screen.height() - strip_v - 3.0,
            (screen.width() - 52.0).max(20.0),
            strip_v,
        ),
        Position::Left => graphene::Rect::new(
            screen.x() + 3.0,
            screen.y() + 18.0,
            strip_h,
            (screen.height() - 36.0).max(20.0),
        ),
        Position::Right => graphene::Rect::new(
            screen.x() + screen.width() - strip_h - 3.0,
            screen.y() + 18.0,
            strip_h,
            (screen.height() - 36.0).max(20.0),
        ),
    }
}

fn dock_bar_rect(
    screen: &graphene::Rect,
    position: Position,
    alignment: Alignment,
    full_width: bool,
) -> graphene::Rect {
    let pad = 6.0;
    let thick = 11.0;
    match position {
        Position::Top | Position::Bottom => {
            let max_len = (screen.width() - pad * 2.0).max(24.0);
            let len = if full_width {
                max_len
            } else {
                (screen.width() * 0.44).clamp(40.0, max_len)
            };
            let x = match alignment {
                Alignment::Start => screen.x() + pad,
                Alignment::Center => screen.x() + (screen.width() - len) * 0.5,
                Alignment::End => screen.x() + screen.width() - pad - len,
            };
            let y = if position == Position::Top {
                screen.y() + pad
            } else {
                screen.y() + screen.height() - pad - thick
            };
            graphene::Rect::new(x, y, len, thick)
        }
        Position::Left | Position::Right => {
            let max_len = (screen.height() - pad * 2.0).max(24.0);
            let len = if full_width {
                max_len
            } else {
                (screen.height() * 0.54).clamp(28.0, max_len)
            };
            let y = match alignment {
                Alignment::Start => screen.y() + pad,
                Alignment::Center => screen.y() + (screen.height() - len) * 0.5,
                Alignment::End => screen.y() + screen.height() - pad - len,
            };
            let x = if position == Position::Left {
                screen.x() + pad
            } else {
                screen.x() + screen.width() - pad - thick
            };
            graphene::Rect::new(x, y, thick, len)
        }
    }
}

fn hit_test_edge(w: f32, h: f32, px: f32, py: f32) -> Option<Position> {
    let (_, screen) = monitor_geometry(w, h);
    let pt = graphene::Point::new(px, py);
    [
        Position::Top,
        Position::Bottom,
        Position::Left,
        Position::Right,
    ]
    .into_iter()
    .find(|&pos| edge_zone_rect(&screen, pos).contains_point(&pt))
}
