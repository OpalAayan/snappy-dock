//! Hardware-clipped drag-and-drop pinned dock shelf (`PinnedShelfWidget`) at locked 165 Hz.

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, graphene, gsk, pango};
use snappy_core::math::{CriticallyDampedSpring, ExpDamper};

use crate::canvas::{
    TextAlign, draw_icon_or_monogram, draw_pango_text, fill_circle, fill_rounded_rect,
    rounded_rect, stroke_line, stroke_rounded_rect,
};
use crate::icons::PreviewIconItem;
use crate::theme::{Palette, rgba_with_alpha};

const WIDGET_HEIGHT: i32 = 112;
const CELL_SIZE: f32 = 52.0;
const CELL_SPACING: f32 = 8.0;
const CELL_STEP: f32 = CELL_SIZE + CELL_SPACING;
const SHELF_PAD: f32 = 16.0;
const ICON_SIZE: f32 = 32.0;
const UNPIN_RADIUS: f32 = 9.0;
const UNPIN_HIT_RADIUS: f32 = 12.0;

const SLOT_SMOOTH_SECS: f64 = 0.085;
const HOVER_SMOOTH_SECS: f64 = 0.055;
const TILT_HALF_LIFE_SECS: f64 = 0.045;
const EDGE_SCROLL_ZONE: f32 = 38.0;
const EDGE_SCROLL_MAX_SPEED: f32 = 280.0;

/// Computes the target visual slot index for item `index` during drag `(from, to)`.
pub fn visual_slot_index(index: usize, drag: Option<(usize, usize)>) -> usize {
    let Some((from, to)) = drag else {
        return index;
    };
    if index == from {
        return to;
    }
    if from < to && index > from && index <= to {
        return index - 1;
    }
    if from > to && index >= to && index < from {
        return index + 1;
    }
    index
}

/// Computes the 1-based badge number displayed on tile `index`.
pub fn slot_display_number(index: usize, drag: Option<(usize, usize)>) -> usize {
    visual_slot_index(index, drag) + 1
}

#[derive(Debug, Clone, Copy)]
struct DragState {
    from_index: usize,
    to_index: usize,
    drag_field_x: f32,
    last_field_x: f32,
    cursor_local_x: f32,
}

#[derive(Debug, Clone, Copy)]
struct ScrollbarDrag {
    grab_offset_x: f32,
}

struct ShelfInner {
    palette: Palette,
    items: Vec<PreviewIconItem>,
    scroll_x: f32,
    hovered_index: Option<usize>,
    hovered_unpin: bool,
    drag: Option<DragState>,
    scrollbar_hovered: bool,
    scrollbar_drag: Option<ScrollbarDrag>,
    slot_x_springs: Vec<CriticallyDampedSpring>,
    hover_scale_springs: Vec<CriticallyDampedSpring>,
    tilt_damper: ExpDamper,
    last_frame_us: Option<i64>,
    tick_id: Option<gtk4::TickCallbackId>,
    on_reorder: Option<Box<dyn Fn(usize, usize)>>,
    on_unpin: Option<Box<dyn Fn(usize)>>,
}

impl Default for ShelfInner {
    fn default() -> Self {
        Self {
            palette: Palette::DARK,
            items: Vec::new(),
            scroll_x: 0.0,
            hovered_index: None,
            hovered_unpin: false,
            drag: None,
            scrollbar_hovered: false,
            scrollbar_drag: None,
            slot_x_springs: Vec::new(),
            hover_scale_springs: Vec::new(),
            tilt_damper: ExpDamper::from_half_life(0.0, TILT_HALF_LIFE_SECS),
            last_frame_us: None,
            tick_id: None,
            on_reorder: None,
            on_unpin: None,
        }
    }
}

impl ShelfInner {
    fn sync_len(&mut self, count: usize) {
        if self.slot_x_springs.len() == count {
            return;
        }
        self.slot_x_springs.clear();
        self.hover_scale_springs.clear();
        for i in 0..count {
            self.slot_x_springs
                .push(CriticallyDampedSpring::from_smooth_time(
                    f64::from(rest_field_x(i)),
                    SLOT_SMOOTH_SECS,
                ));
            self.hover_scale_springs
                .push(CriticallyDampedSpring::from_smooth_time(
                    1.0,
                    HOVER_SMOOTH_SECS,
                ));
        }
        self.hovered_index = self.hovered_index.filter(|&i| i < count);
        if self.hovered_index.is_none() {
            self.hovered_unpin = false;
        }
        if self
            .drag
            .is_some_and(|d| d.from_index >= count || d.to_index >= count)
        {
            self.drag = None;
            self.tilt_damper.set_value(0.0);
        }
    }

    fn snap_slots_to_rest(&mut self, count: usize) {
        for i in 0..count {
            if let Some(spring) = self.slot_x_springs.get_mut(i) {
                spring.set_value(f64::from(rest_field_x(i)));
            }
        }
    }
}

fn rest_field_x(index: usize) -> f32 {
    SHELF_PAD + index as f32 * CELL_STEP
}

fn content_width(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * CELL_SIZE + (count.saturating_sub(1)) as f32 * CELL_SPACING + SHELF_PAD * 2.0
    }
}

fn max_scroll_for(bounds_w: f32, count: usize) -> f32 {
    (content_width(count) - bounds_w).max(0.0)
}

fn base_offset_x(bounds_w: f32, count: usize, scroll_x: f32) -> f32 {
    let cw = content_width(count);
    if cw <= bounds_w {
        ((bounds_w - cw) * 0.5).max(0.0)
    } else {
        let clamped = scroll_x.clamp(0.0, cw - bounds_w);
        -clamped
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ScrollbarGeom {
    track_x: f32,
    track_w: f32,
    thumb_x: f32,
    thumb_w: f32,
    max_scroll: f32,
}

impl ScrollbarGeom {
    fn hit_test(&self, lx: f32, ly: f32, h: f32) -> bool {
        ly >= h - 20.0 && lx >= self.track_x - 6.0 && lx <= self.track_x + self.track_w + 6.0
    }

    fn hits_thumb(&self, lx: f32) -> bool {
        lx >= self.thumb_x - 4.0 && lx <= self.thumb_x + self.thumb_w + 4.0
    }

    fn scroll_x_for_thumb_left(&self, thumb_left_x: f32) -> f32 {
        let travel = (self.track_w - self.thumb_w).max(0.0);
        if travel <= 0.0 || self.max_scroll <= 0.0 {
            return 0.0;
        }
        ((thumb_left_x - self.track_x) / travel).clamp(0.0, 1.0) * self.max_scroll
    }
}

fn scrollbar_geometry(w: f32, _h: f32, count: usize, scroll_x: f32) -> Option<ScrollbarGeom> {
    let cw = content_width(count);
    let max_scroll = (cw - w).max(0.0);
    if max_scroll <= 0.0 || w <= 48.0 {
        return None;
    }
    let track_x = 14.0;
    let track_w = (w - 28.0).max(28.0);
    let thumb_w = ((w / cw) * track_w).clamp(28.0, track_w);
    let ratio = (scroll_x / max_scroll).clamp(0.0, 1.0);
    let thumb_x = track_x + ratio * (track_w - thumb_w);
    Some(ScrollbarGeom {
        track_x,
        track_w,
        thumb_x,
        thumb_w,
        max_scroll,
    })
}

fn unpin_badge_center(tile_x: f32, tile_y: f32, scale: f32) -> graphene::Point {
    let half = CELL_SIZE * 0.5 * scale;
    let cx = tile_x + CELL_SIZE * 0.5;
    let cy = tile_y + CELL_SIZE * 0.5;
    graphene::Point::new(
        cx + half - UNPIN_RADIUS * 0.45,
        cy - half + UNPIN_RADIUS * 0.45,
    )
}

#[allow(clippy::too_many_arguments)]
fn hit_test_shelf(
    lx: f32,
    ly: f32,
    w: f32,
    h: f32,
    count: usize,
    scroll_x: f32,
    current_hovered: Option<usize>,
    scales: &[CriticallyDampedSpring],
) -> (Option<usize>, bool) {
    if count == 0 {
        return (None, false);
    }
    let offset_x = base_offset_x(w, count, scroll_x);
    let tile_y = (h - CELL_SIZE) * 0.5;

    if let Some(hi) = current_hovered
        && hi < count
    {
        let scale = scales.get(hi).map(|s| s.value() as f32).unwrap_or(1.0);
        let tile_x = offset_x + rest_field_x(hi);
        let c = unpin_badge_center(tile_x, tile_y, scale);
        let dx = lx - c.x();
        let dy = ly - c.y();
        if (dx * dx + dy * dy).sqrt() <= UNPIN_HIT_RADIUS {
            return (Some(hi), true);
        }
    }

    for i in 0..count {
        let tile_x = offset_x + rest_field_x(i);
        let rect =
            graphene::Rect::new(tile_x - 2.0, tile_y - 4.0, CELL_SIZE + 4.0, CELL_SIZE + 8.0);
        if rect.contains_point(&graphene::Point::new(lx, ly)) {
            return (Some(i), false);
        }
    }

    (None, false)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct PinnedShelfWidget {
        pub(super) inner: RefCell<ShelfInner>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PinnedShelfWidget {
        const NAME: &'static str = "SnappyPinnedShelfWidget";
        type Type = super::PinnedShelfWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for PinnedShelfWidget {}

    impl WidgetImpl for PinnedShelfWidget {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (240, 620, -1, -1),
                gtk4::Orientation::Vertical => (WIDGET_HEIGHT, WIDGET_HEIGHT, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let w = self.obj().width() as f32;
            let h = self.obj().height() as f32;
            if w <= 16.0 || h <= 16.0 {
                return;
            }
            self.obj().draw_snapshot(snapshot, w, h);
        }
    }
}

glib::wrapper! {
    /// Interactive horizontal pinned apps card-shuffle widget clipped cleanly by hardware.
    pub struct PinnedShelfWidget(ObjectSubclass<imp::PinnedShelfWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl PinnedShelfWidget {
    pub fn new(palette: Palette, items: Vec<PreviewIconItem>) -> Self {
        let obj: Self = glib::Object::new();
        obj.sync(palette, items);
        obj.init_controllers();
        obj
    }

    pub fn sync(&self, palette: Palette, items: Vec<PreviewIconItem>) {
        let mut st = self.imp().inner.borrow_mut();
        st.palette = palette;
        let len = items.len();
        st.items = items;
        st.sync_len(len);
        let w = self.width() as f32;
        if w > 0.0 {
            st.scroll_x = st.scroll_x.clamp(0.0, max_scroll_for(w, len));
        }
        drop(st);
        self.queue_draw();
    }

    pub fn connect_reorder(&self, f: impl Fn(usize, usize) + 'static) {
        self.imp().inner.borrow_mut().on_reorder = Some(Box::new(f));
    }

    pub fn connect_unpin(&self, f: impl Fn(usize) + 'static) {
        self.imp().inner.borrow_mut().on_unpin = Some(Box::new(f));
    }

    fn init_controllers(&self) {
        // 1. Horizontal scroll (or wheel when shelf overflows); never steals wheel when centered!
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        let w_s = self.clone();
        scroll.connect_scroll(move |_, dx, dy| {
            let w = w_s.width() as f32;
            let mut st = w_s.imp().inner.borrow_mut();
            let count = st.items.len();
            let max_scroll = max_scroll_for(w, count);
            if max_scroll <= 0.5 {
                return glib::Propagation::Proceed;
            }
            let delta = if dx.abs() > 0.01 { dx } else { dy } as f32 * 44.0;
            let next_scroll = (st.scroll_x + delta).clamp(0.0, max_scroll);
            if (next_scroll - st.scroll_x).abs() > 0.1 {
                st.scroll_x = next_scroll;
                drop(st);
                w_s.queue_draw();
            }
            glib::Propagation::Stop
        });
        self.add_controller(scroll);

        // 2. Hover tracking
        let motion = gtk4::EventControllerMotion::new();
        let w_m = self.clone();
        motion.connect_motion(move |_, x, y| {
            let w = w_m.width() as f32;
            let h = w_m.height() as f32;
            let (changed, cursor_name) = {
                let mut st = w_m.imp().inner.borrow_mut();
                if st.drag.is_some() || st.scrollbar_drag.is_some() {
                    return;
                }
                let count = st.items.len();
                let sb_hit = scrollbar_geometry(w, h, count, st.scroll_x)
                    .is_some_and(|g| g.hit_test(x as f32, y as f32, h));
                if sb_hit {
                    let ch =
                        !st.scrollbar_hovered || st.hovered_index.is_some() || st.hovered_unpin;
                    st.scrollbar_hovered = true;
                    st.hovered_index = None;
                    st.hovered_unpin = false;
                    (ch, Some("pointer"))
                } else {
                    let (hi, hu) = hit_test_shelf(
                        x as f32,
                        y as f32,
                        w,
                        h,
                        count,
                        st.scroll_x,
                        st.hovered_index,
                        &st.hover_scale_springs,
                    );
                    let ch =
                        st.scrollbar_hovered || st.hovered_index != hi || st.hovered_unpin != hu;
                    st.scrollbar_hovered = false;
                    st.hovered_index = hi;
                    st.hovered_unpin = hu;
                    let cname = if hu {
                        Some("pointer")
                    } else if hi.is_some() {
                        Some("grab")
                    } else {
                        None
                    };
                    (ch, cname)
                }
            };
            w_m.set_cursor_from_name(cursor_name);
            if changed {
                w_m.ensure_tick_callback();
                w_m.queue_draw();
            }
        });

        let w_l = self.clone();
        motion.connect_leave(move |_| {
            let changed = {
                let mut st = w_l.imp().inner.borrow_mut();
                if st.drag.is_some() || st.scrollbar_drag.is_some() {
                    return;
                }
                let ch = st.scrollbar_hovered || st.hovered_index.is_some() || st.hovered_unpin;
                st.scrollbar_hovered = false;
                st.hovered_index = None;
                st.hovered_unpin = false;
                ch
            };
            w_l.set_cursor_from_name(None);
            if changed {
                w_l.ensure_tick_callback();
                w_l.queue_draw();
            }
        });
        self.add_controller(motion);

        // 3. Drag-and-drop card shuffle + unpin click
        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);

        let w_db = self.clone();
        drag.connect_drag_begin(move |_, start_x, start_y| {
            let w = w_db.width() as f32;
            let h = w_db.height() as f32;
            let sx = start_x as f32;
            let sy = start_y as f32;
            let sb_started = {
                let mut st = w_db.imp().inner.borrow_mut();
                let count = st.items.len();
                if let Some(geom) = scrollbar_geometry(w, h, count, st.scroll_x)
                    && geom.hit_test(sx, sy, h)
                {
                    st.scrollbar_hovered = true;
                    st.hovered_index = None;
                    st.hovered_unpin = false;
                    st.drag = None;
                    if geom.hits_thumb(sx) {
                        st.scrollbar_drag = Some(ScrollbarDrag {
                            grab_offset_x: sx - geom.thumb_x,
                        });
                    } else {
                        st.scroll_x = geom.scroll_x_for_thumb_left(sx - geom.thumb_w * 0.5);
                        st.scrollbar_drag = Some(ScrollbarDrag {
                            grab_offset_x: geom.thumb_w * 0.5,
                        });
                    }
                    true
                } else {
                    false
                }
            };
            if sb_started {
                w_db.set_cursor_from_name(Some("grabbing"));
                w_db.queue_draw();
                return;
            }

            let action = {
                let mut st = w_db.imp().inner.borrow_mut();
                let count = st.items.len();
                let (hi, hu) = hit_test_shelf(
                    sx,
                    sy,
                    w,
                    h,
                    count,
                    st.scroll_x,
                    st.hovered_index,
                    &st.hover_scale_springs,
                );
                if hu {
                    if let Some(idx) = hi {
                        st.hovered_index = None;
                        st.hovered_unpin = false;
                        st.drag = None;
                        Some(idx)
                    } else {
                        None
                    }
                } else if let Some(idx) = hi {
                    let offset_x = base_offset_x(w, count, st.scroll_x);
                    let field_x = start_x as f32 - offset_x;
                    let max_fx = rest_field_x(count.saturating_sub(1));
                    st.drag = Some(DragState {
                        from_index: idx,
                        to_index: idx,
                        drag_field_x: (field_x - CELL_SIZE * 0.5).clamp(SHELF_PAD, max_fx),
                        last_field_x: field_x,
                        cursor_local_x: start_x as f32,
                    });
                    st.tilt_damper.set_value(0.0);
                    st.hovered_unpin = false;
                    None
                } else {
                    None
                }
            };

            if let Some(unpin_idx) = action {
                w_db.emit_unpin(unpin_idx);
                w_db.queue_draw();
            } else if w_db.imp().inner.borrow().drag.is_some() {
                w_db.set_cursor_from_name(Some("grabbing"));
                w_db.ensure_tick_callback();
                w_db.queue_draw();
            }
        });

        let w_du = self.clone();
        drag.connect_drag_update(move |gesture, dx, _| {
            let Some((start_x, _)) = gesture.start_point() else {
                return;
            };
            let local_x = (start_x + dx) as f32;
            let w = w_du.width() as f32;
            let h = w_du.height() as f32;
            let sb_updated = {
                let mut st = w_du.imp().inner.borrow_mut();
                if let Some(sb) = st.scrollbar_drag {
                    let count = st.items.len();
                    if let Some(geom) = scrollbar_geometry(w, h, count, st.scroll_x) {
                        st.scroll_x = geom.scroll_x_for_thumb_left(local_x - sb.grab_offset_x);
                    }
                    true
                } else {
                    false
                }
            };
            if sb_updated {
                w_du.queue_draw();
                return;
            }

            let moved = {
                let mut st = w_du.imp().inner.borrow_mut();
                let count = st.items.len();
                let scroll_x = st.scroll_x;
                let offset_x = base_offset_x(w, count, scroll_x);
                let field_x = local_x - offset_x;

                let tilt_val = if let Some(d) = st.drag {
                    let step_dx = field_x - d.last_field_x;
                    Some((f64::from(step_dx) * 1.6).clamp(-8.0, 8.0))
                } else {
                    None
                };

                if let Some(tilt) = tilt_val {
                    st.tilt_damper.set_value(tilt);
                }

                if let Some(ref mut d) = st.drag {
                    d.last_field_x = field_x;
                    d.cursor_local_x = local_x;
                    let max_fx = rest_field_x(count.saturating_sub(1));
                    d.drag_field_x = (field_x - CELL_SIZE * 0.5).clamp(SHELF_PAD, max_fx);

                    let raw_idx = (field_x - SHELF_PAD) / CELL_STEP;
                    d.to_index = (raw_idx + 0.1)
                        .floor()
                        .clamp(0.0, count.saturating_sub(1) as f32)
                        as usize;
                    true
                } else {
                    false
                }
            };
            if moved {
                w_du.ensure_tick_callback();
                w_du.queue_draw();
            }
        });

        let w_de = self.clone();
        drag.connect_drag_end(move |_, _, _| {
            let sb_cursor = {
                let mut st = w_de.imp().inner.borrow_mut();
                if st.scrollbar_drag.take().is_some() {
                    Some(if st.scrollbar_hovered { "pointer" } else { "" })
                } else {
                    None
                }
            };
            if let Some(c) = sb_cursor {
                w_de.set_cursor_from_name(if c.is_empty() { None } else { Some(c) });
                w_de.queue_draw();
                return;
            }

            let reorder = {
                let mut st = w_de.imp().inner.borrow_mut();
                let count = st.items.len();
                let res = st.drag.take().map(|d| (d.from_index, d.to_index));
                st.tilt_damper.set_value(0.0);
                st.snap_slots_to_rest(count);
                res
            };
            w_de.set_cursor_from_name(Some("grab"));
            w_de.ensure_tick_callback();
            if let Some((from, to)) = reorder
                && from != to
            {
                w_de.emit_reorder(from, to);
            }
            w_de.queue_draw();
        });

        self.add_controller(drag);
    }

    fn emit_reorder(&self, from: usize, to: usize) {
        let cb = self.imp().inner.borrow_mut().on_reorder.take();
        if let Some(ref f) = cb {
            f(from, to);
        }
        let mut st = self.imp().inner.borrow_mut();
        if st.on_reorder.is_none() {
            st.on_reorder = cb;
        }
    }

    fn emit_unpin(&self, idx: usize) {
        let cb = self.imp().inner.borrow_mut().on_unpin.take();
        if let Some(ref f) = cb {
            f(idx);
        }
        let mut st = self.imp().inner.borrow_mut();
        if st.on_unpin.is_none() {
            st.on_unpin = cb;
        }
    }

    fn ensure_tick_callback(&self) {
        if self.imp().inner.borrow().tick_id.is_some() {
            return;
        }
        let id = self.add_tick_callback(|widget, clock| {
            let Some(shelf) = widget.downcast_ref::<PinnedShelfWidget>() else {
                return glib::ControlFlow::Break;
            };
            let w = shelf.width() as f32;
            let now_us = clock.frame_time();
            let mut st = shelf.imp().inner.borrow_mut();
            let count = st.items.len();
            st.sync_len(count);

            let dt = st
                .last_frame_us
                .map(|prev| ((now_us - prev).max(0) as f64) / 1_000_000.0)
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.05);
            st.last_frame_us = Some(now_us);

            let mut moving = false;

            // Edge auto-scroll during drag
            if let Some(d) = st.drag {
                let max_scroll = max_scroll_for(w, count);
                if max_scroll > 0.0 {
                    let lx = d.cursor_local_x;
                    let scroll_vel = if lx < EDGE_SCROLL_ZONE {
                        let fac = ((EDGE_SCROLL_ZONE - lx) / EDGE_SCROLL_ZONE).clamp(0.0, 1.0);
                        -EDGE_SCROLL_MAX_SPEED * fac
                    } else if lx > w - EDGE_SCROLL_ZONE {
                        let fac =
                            ((lx - (w - EDGE_SCROLL_ZONE)) / EDGE_SCROLL_ZONE).clamp(0.0, 1.0);
                        EDGE_SCROLL_MAX_SPEED * fac
                    } else {
                        0.0
                    };
                    if scroll_vel.abs() > 0.5 {
                        let next_scroll =
                            (st.scroll_x + scroll_vel * dt as f32).clamp(0.0, max_scroll);
                        if (next_scroll - st.scroll_x).abs() > 0.05 {
                            st.scroll_x = next_scroll;
                            let offset_x = base_offset_x(w, count, st.scroll_x);
                            let field_x = lx - offset_x;
                            if let Some(ref mut d_mut) = st.drag {
                                let max_fx = rest_field_x(count.saturating_sub(1));
                                d_mut.last_field_x = field_x;
                                d_mut.drag_field_x =
                                    (field_x - CELL_SIZE * 0.5).clamp(SHELF_PAD, max_fx);
                                let raw_idx = (field_x - SHELF_PAD) / CELL_STEP;
                                d_mut.to_index = (raw_idx + 0.1)
                                    .floor()
                                    .clamp(0.0, count.saturating_sub(1) as f32)
                                    as usize;
                            }
                            moving = true;
                        }
                    }
                }
            }

            let drag_pair = st.drag.map(|d| (d.from_index, d.to_index));
            let hovered = st.hovered_index;
            let has_drag = st.drag.is_some();

            for i in 0..count {
                let target_fx = f64::from(rest_field_x(visual_slot_index(i, drag_pair)));
                if st.slot_x_springs[i].step(target_fx, dt, 0.25, 0.25) {
                    moving = true;
                }
                let target_scale = if !has_drag && hovered == Some(i) {
                    1.08
                } else {
                    1.0
                };
                if st.hover_scale_springs[i].step(target_scale, dt, 1e-3, 1e-3) {
                    moving = true;
                }
            }

            let tilt_target = 0.0;
            if st.tilt_damper.step(tilt_target, dt, 0.05) || st.drag.is_some() {
                moving = true;
            } else {
                st.tilt_damper.set_value(0.0);
            }

            if !moving {
                st.last_frame_us = None;
                st.tick_id = None;
            }
            drop(st);
            shelf.queue_draw();

            if moving {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        self.imp().inner.borrow_mut().tick_id = Some(id);
    }

    fn draw_snapshot(&self, snapshot: &gtk4::Snapshot, w: f32, h: f32) {
        let widget = self.upcast_ref::<gtk4::Widget>();
        let st = self.imp().inner.borrow();
        let p = st.palette;
        let count = st.items.len();

        let bar_rect = graphene::Rect::new(0.0, 0.0, w, h);
        fill_rounded_rect(snapshot, &bar_rect, 14.0, &p.surface_high);

        // Hardware clip strictly inside outer pill border -> zero icon overflow!
        let clip_rect = graphene::Rect::new(2.0, 2.0, (w - 4.0).max(4.0), (h - 4.0).max(4.0));
        snapshot.push_rounded_clip(&rounded_rect(&clip_rect, 12.0));

        if count == 0 {
            draw_pango_text(
                widget,
                snapshot,
                "No pinned applications",
                w * 0.5,
                h * 0.5,
                12.5,
                pango::Weight::Normal,
                false,
                TextAlign::Center,
                TextAlign::Center,
                &p.text_muted,
            );
            snapshot.pop();
            stroke_rounded_rect(snapshot, &bar_rect, 14.0, 1.0, &p.outline_variant);
            return;
        }

        let offset_x = base_offset_x(w, count, st.scroll_x);
        let tile_y = (h - CELL_SIZE) * 0.5;
        let drag_pair = st.drag.map(|d| (d.from_index, d.to_index));

        // 1. Base non-hovered tiles first
        for (i, item) in st.items.iter().enumerate() {
            let field_x = st
                .slot_x_springs
                .get(i)
                .map(|s| s.value() as f32)
                .unwrap_or_else(|| rest_field_x(visual_slot_index(i, drag_pair)));
            let tile_x = offset_x + field_x;
            if tile_x + CELL_SIZE < -12.0 || tile_x > w + 12.0 {
                continue;
            }

            let is_dragged_ghost = st.drag.is_some_and(|d| d.from_index == i);
            let is_hovered = st.drag.is_none() && st.hovered_index == Some(i);
            let display_num = slot_display_number(i, drag_pair);

            if is_dragged_ghost {
                Self::draw_ghost_slot(widget, snapshot, tile_x, tile_y, item, display_num, p);
            } else if !is_hovered {
                let scale = st
                    .hover_scale_springs
                    .get(i)
                    .map(|s| s.value() as f32)
                    .unwrap_or(1.0);
                Self::draw_regular_tile(
                    widget,
                    snapshot,
                    tile_x,
                    tile_y,
                    scale,
                    false,
                    item,
                    display_num,
                    p,
                );
            }
        }

        // 2. Hovered tile + unpin button drawn above neighbors
        if st.drag.is_none()
            && let Some(hi) = st.hovered_index
            && let Some(item) = st.items.get(hi)
        {
            let field_x = st
                .slot_x_springs
                .get(hi)
                .map(|s| s.value() as f32)
                .unwrap_or_else(|| rest_field_x(hi));
            let tile_x = offset_x + field_x;
            if tile_x + CELL_SIZE >= -12.0 && tile_x <= w + 12.0 {
                let scale = st
                    .hover_scale_springs
                    .get(hi)
                    .map(|s| s.value() as f32)
                    .unwrap_or(1.08);
                Self::draw_regular_tile(
                    widget,
                    snapshot,
                    tile_x,
                    tile_y,
                    scale,
                    true,
                    item,
                    hi + 1,
                    p,
                );
                Self::draw_unpin_button(snapshot, tile_x, tile_y, scale, st.hovered_unpin, p);
            }
        }

        // 3. Soft edge fades + interactive horizontal scrollbar when overflowing
        if let Some(sb) = scrollbar_geometry(w, h, count, st.scroll_x) {
            if st.scroll_x > 1.0 {
                let fade_l = graphene::Rect::new(2.0, 2.0, 18.0, h - 4.0);
                snapshot.append_linear_gradient(
                    &fade_l,
                    &graphene::Point::new(2.0, 0.0),
                    &graphene::Point::new(20.0, 0.0),
                    &[
                        gsk::ColorStop::new(0.0, p.surface_high),
                        gsk::ColorStop::new(1.0, rgba_with_alpha(p.surface_high, 0.0)),
                    ],
                );
            }
            if sb.max_scroll - st.scroll_x > 1.0 {
                let fade_r = graphene::Rect::new(w - 20.0, 2.0, 18.0, h - 4.0);
                snapshot.append_linear_gradient(
                    &fade_r,
                    &graphene::Point::new(w - 20.0, 0.0),
                    &graphene::Point::new(w - 2.0, 0.0),
                    &[
                        gsk::ColorStop::new(0.0, rgba_with_alpha(p.surface_high, 0.0)),
                        gsk::ColorStop::new(1.0, p.surface_high),
                    ],
                );
            }

            let active = st.scrollbar_hovered || st.scrollbar_drag.is_some();
            let bar_h = if active { 6.0 } else { 4.0 };
            let bar_r = bar_h * 0.5;
            let track_y = h - 8.0 - bar_r;
            fill_rounded_rect(
                snapshot,
                &graphene::Rect::new(sb.track_x, track_y, sb.track_w, bar_h),
                bar_r,
                &rgba_with_alpha(p.outline_variant, if active { 0.48 } else { 0.32 }),
            );
            let thumb_col = if st.scrollbar_drag.is_some() {
                p.primary
            } else if st.scrollbar_hovered {
                rgba_with_alpha(p.primary, 0.85)
            } else {
                rgba_with_alpha(p.outline, 0.85)
            };
            fill_rounded_rect(
                snapshot,
                &graphene::Rect::new(sb.thumb_x, track_y, sb.thumb_w, bar_h),
                bar_r,
                &thumb_col,
            );
        }

        // 4. Elevated tilted floating drag proxy (rendered last inside clip)
        if let Some(drag) = st.drag
            && let Some(item) = st.items.get(drag.from_index)
        {
            let proxy_cx = (offset_x + drag.drag_field_x + CELL_SIZE * 0.5)
                .clamp(CELL_SIZE * 0.5, w - CELL_SIZE * 0.5);
            let proxy_cy = h * 0.5;
            let tilt_deg = st.tilt_damper.value() as f32;
            Self::draw_floating_drag_proxy(
                widget,
                snapshot,
                proxy_cx,
                proxy_cy,
                tilt_deg,
                item,
                drag.to_index + 1,
                p,
            );
        }

        snapshot.pop();
        stroke_rounded_rect(snapshot, &bar_rect, 14.0, 1.0, &p.outline_variant);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_regular_tile(
        widget: &gtk4::Widget,
        snapshot: &gtk4::Snapshot,
        tile_x: f32,
        tile_y: f32,
        scale: f32,
        hovered: bool,
        item: &PreviewIconItem,
        badge_num: usize,
        p: Palette,
    ) {
        let size = CELL_SIZE * scale;
        let x = tile_x + (CELL_SIZE - size) * 0.5;
        let y = tile_y + (CELL_SIZE - size) * 0.5;
        let rect = graphene::Rect::new(x, y, size, size);

        fill_rounded_rect(
            snapshot,
            &rect,
            11.0,
            if hovered {
                &p.surface_highest
            } else {
                &p.surface
            },
        );
        stroke_rounded_rect(
            snapshot,
            &rect,
            11.0,
            if hovered { 1.4 } else { 1.0 },
            if hovered {
                &p.primary
            } else {
                &p.outline_variant
            },
        );

        let icon_dim = ICON_SIZE * scale;
        let irec = graphene::Rect::new(
            x + (size - icon_dim) * 0.5,
            y + (size - icon_dim) * 0.5,
            icon_dim,
            icon_dim,
        );
        draw_icon_or_monogram(widget, snapshot, &irec, item, p, 1.0);

        let badge_r = 8.0;
        let bx = x + size - badge_r + 1.5;
        let by = y + size - badge_r + 1.5;
        fill_circle(snapshot, bx, by, badge_r, &p.secondary_container);
        draw_pango_text(
            widget,
            snapshot,
            &badge_num.to_string(),
            bx,
            by,
            9.0,
            pango::Weight::Semibold,
            false,
            TextAlign::Center,
            TextAlign::Center,
            &p.on_secondary_container,
        );
    }

    fn draw_ghost_slot(
        widget: &gtk4::Widget,
        snapshot: &gtk4::Snapshot,
        tile_x: f32,
        tile_y: f32,
        item: &PreviewIconItem,
        badge_num: usize,
        p: Palette,
    ) {
        let rect = graphene::Rect::new(tile_x, tile_y, CELL_SIZE, CELL_SIZE);
        fill_rounded_rect(
            snapshot,
            &rect,
            11.0,
            &rgba_with_alpha(p.primary_container, 0.25),
        );
        stroke_rounded_rect(
            snapshot,
            &rect,
            11.0,
            1.5,
            &rgba_with_alpha(p.primary, 0.65),
        );

        let irec = graphene::Rect::new(
            tile_x + (CELL_SIZE - ICON_SIZE) * 0.5,
            tile_y + (CELL_SIZE - ICON_SIZE) * 0.5,
            ICON_SIZE,
            ICON_SIZE,
        );
        draw_icon_or_monogram(widget, snapshot, &irec, item, p, 0.22);

        let bx = tile_x + CELL_SIZE - 6.5;
        let by = tile_y + CELL_SIZE - 6.5;
        draw_pango_text(
            widget,
            snapshot,
            &badge_num.to_string(),
            bx,
            by,
            9.0,
            pango::Weight::Semibold,
            false,
            TextAlign::Center,
            TextAlign::Center,
            &rgba_with_alpha(p.primary, 0.70),
        );
    }

    fn draw_unpin_button(
        snapshot: &gtk4::Snapshot,
        tile_x: f32,
        tile_y: f32,
        scale: f32,
        hovered_unpin: bool,
        p: Palette,
    ) {
        let c = unpin_badge_center(tile_x, tile_y, scale);
        fill_circle(
            snapshot,
            c.x(),
            c.y(),
            UNPIN_RADIUS,
            if hovered_unpin {
                &p.danger
            } else {
                &p.surface_highest
            },
        );
        let stroke_col = if hovered_unpin { p.on_primary } else { p.text };
        let arm = 3.2;
        stroke_line(
            snapshot,
            c.x() - arm,
            c.y() - arm,
            c.x() + arm,
            c.y() + arm,
            1.6,
            &stroke_col,
            None,
        );
        stroke_line(
            snapshot,
            c.x() + arm,
            c.y() - arm,
            c.x() - arm,
            c.y() + arm,
            1.6,
            &stroke_col,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_floating_drag_proxy(
        widget: &gtk4::Widget,
        snapshot: &gtk4::Snapshot,
        cx: f32,
        cy: f32,
        tilt_deg: f32,
        item: &PreviewIconItem,
        live_slot_num: usize,
        p: Palette,
    ) {
        let proxy_size = CELL_SIZE * 1.22;
        let half = proxy_size * 0.5;
        let icon_dim = ICON_SIZE * 1.22;

        snapshot.save();
        snapshot.translate(&graphene::Point::new(cx, cy));
        snapshot.rotate(tilt_deg);

        let glow =
            graphene::Rect::new(-half - 3.0, -half - 2.0, proxy_size + 6.0, proxy_size + 6.0);
        fill_rounded_rect(snapshot, &glow, 15.0, &rgba_with_alpha(p.primary, 0.20));

        let card = graphene::Rect::new(-half, -half, proxy_size, proxy_size);
        fill_rounded_rect(snapshot, &card, 13.0, &p.surface_highest);
        stroke_rounded_rect(snapshot, &card, 13.0, 2.0, &p.primary);

        let irec = graphene::Rect::new(-icon_dim * 0.5, -icon_dim * 0.5, icon_dim, icon_dim);
        draw_icon_or_monogram(widget, snapshot, &irec, item, p, 1.0);

        let badge_r = 9.5;
        let bx = half - badge_r + 3.0;
        let by = half - badge_r + 3.0;
        fill_circle(snapshot, bx, by, badge_r, &p.primary);
        draw_pango_text(
            widget,
            snapshot,
            &live_slot_num.to_string(),
            bx,
            by,
            10.0,
            pango::Weight::Bold,
            false,
            TextAlign::Center,
            TextAlign::Center,
            &p.on_primary,
        );

        snapshot.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_drag_slot_and_badge_numbers() {
        let drag = Some((0, 2));
        assert_eq!(visual_slot_index(0, drag), 2);
        assert_eq!(visual_slot_index(1, drag), 0);
        assert_eq!(visual_slot_index(2, drag), 1);
        assert_eq!(visual_slot_index(3, drag), 3);

        assert_eq!(slot_display_number(0, drag), 3);
        assert_eq!(slot_display_number(1, drag), 1);
        assert_eq!(slot_display_number(2, drag), 2);
        assert_eq!(slot_display_number(3, drag), 4);
    }

    #[test]
    fn backward_drag_slot_and_badge_numbers() {
        let drag = Some((3, 1));
        assert_eq!(visual_slot_index(0, drag), 0);
        assert_eq!(visual_slot_index(1, drag), 2);
        assert_eq!(visual_slot_index(2, drag), 3);
        assert_eq!(visual_slot_index(3, drag), 1);

        assert_eq!(slot_display_number(0, drag), 1);
        assert_eq!(slot_display_number(1, drag), 3);
        assert_eq!(slot_display_number(2, drag), 4);
        assert_eq!(slot_display_number(3, drag), 2);
    }

    #[test]
    fn idle_slot_numbers_are_identity() {
        for i in 0..5 {
            assert_eq!(visual_slot_index(i, None), i);
            assert_eq!(slot_display_number(i, None), i + 1);
        }
    }

    #[test]
    fn scrollbar_geometry_and_scrub_mapping() {
        assert!(scrollbar_geometry(600.0, 112.0, 4, 0.0).is_none());

        let g0 = scrollbar_geometry(600.0, 112.0, 20, 0.0).expect("overflowing shelf");
        assert!((g0.thumb_x - g0.track_x).abs() < 1e-4);
        assert!((g0.scroll_x_for_thumb_left(g0.track_x) - 0.0).abs() < 1e-4);
        assert!(
            (g0.scroll_x_for_thumb_left(g0.track_x + g0.track_w - g0.thumb_w) - g0.max_scroll)
                .abs()
                < 1e-3
        );
        assert!(g0.hit_test(100.0, 106.0, 112.0));
        assert!(!g0.hit_test(100.0, 60.0, 112.0));
    }
}
