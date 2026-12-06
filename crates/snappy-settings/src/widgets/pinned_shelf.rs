//! Interactive horizontal pinned-apps shelf with spring-animated drag-and-drop reorder & unpin.

use std::time::Instant;

use iced::alignment::Vertical;
use iced::border::Radius;
use iced::mouse;
use iced::widget::canvas::{self, Action, Event, Frame, Geometry, Path, Stroke, Text};
use iced::widget::text;
use iced::window;
use iced::{Color, Font, Pixels, Point, Radians, Rectangle, Size, Theme, Vector};
use snappy_core::math::{CriticallyDampedSpring, ExpDamper};

use crate::preview::{PreviewIconItem, draw_icon_or_monogram};
use crate::theme::Palette;

const CELL_SIZE: f32 = 52.0;
const CELL_SPACING: f32 = 8.0;
const CELL_STEP: f32 = CELL_SIZE + CELL_SPACING;
const SHELF_PAD: f32 = 16.0;
const ICON_SIZE: f32 = 32.0;
const UNPIN_RADIUS: f32 = 9.0;
const UNPIN_HIT_RADIUS: f32 = 11.5;

const SLOT_SMOOTH_SECS: f64 = 0.085;
const HOVER_SMOOTH_SECS: f64 = 0.055;
const TILT_HALF_LIFE_SECS: f64 = 0.045;
const EDGE_SCROLL_ZONE: f32 = 38.0;
const EDGE_SCROLL_MAX_SPEED: f32 = 280.0;

/// Computes the target visual slot index for item `index` during a drag `(from, to)`.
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

/// Interactive horizontal pinned apps shelf (`height = 108.0`).
#[derive(Debug, Clone)]
pub struct PinnedShelfCanvas<Message> {
    pub palette: Palette,
    pub items: Vec<PreviewIconItem>,
    pub on_reorder: fn(usize, usize) -> Message,
    pub on_unpin: fn(usize) -> Message,
}

#[derive(Debug, Clone, Copy)]
struct DragState {
    from_index: usize,
    to_index: usize,
    drag_field_x: f32,
    last_field_x: f32,
    cursor_local_x: f32,
}

#[derive(Debug)]
pub struct PinnedShelfState {
    scroll_x: f32,
    hovered_index: Option<usize>,
    hovered_unpin: bool,
    drag: Option<DragState>,
    slot_x_springs: Vec<CriticallyDampedSpring>,
    hover_scale_springs: Vec<CriticallyDampedSpring>,
    tilt_damper: ExpDamper,
    last_tick: Option<Instant>,
    animating: bool,
}

impl Default for PinnedShelfState {
    fn default() -> Self {
        Self {
            scroll_x: 0.0,
            hovered_index: None,
            hovered_unpin: false,
            drag: None,
            slot_x_springs: Vec::new(),
            hover_scale_springs: Vec::new(),
            tilt_damper: ExpDamper::from_half_life(0.0, TILT_HALF_LIFE_SECS),
            last_tick: None,
            animating: false,
        }
    }
}

impl PinnedShelfState {
    fn sync_len(&mut self, count: usize) {
        if self.slot_x_springs.len() == count {
            return;
        }
        self.slot_x_springs.clear();
        self.hover_scale_springs.clear();
        for i in 0..count {
            self.slot_x_springs.push(CriticallyDampedSpring::from_smooth_time(
                f64::from(rest_field_x(i)),
                SLOT_SMOOTH_SECS,
            ));
            self.hover_scale_springs.push(CriticallyDampedSpring::from_smooth_time(
                1.0,
                HOVER_SMOOTH_SECS,
            ));
        }
        self.hovered_index = self.hovered_index.filter(|&idx| idx < count);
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
    let max_scroll = (cw - bounds_w).max(0.0);
    if max_scroll <= 0.0 {
        (bounds_w - cw) * 0.5
    } else {
        -scroll_x.clamp(0.0, max_scroll)
    }
}

fn unpin_center_for_tile(tile_x: f32, tile_y: f32, scale: f32) -> Point {
    let cx = tile_x + CELL_SIZE * 0.5;
    let cy = tile_y + CELL_SIZE * 0.5;
    let half = CELL_SIZE * 0.5 * scale;
    Point::new(cx + half - 1.5, cy - half + 1.5)
}

fn hit_test_shelf(
    local_pt: Point,
    bounds: Size,
    count: usize,
    scroll_x: f32,
    current_hover: Option<usize>,
    hover_scale_springs: &[CriticallyDampedSpring],
) -> (Option<usize>, bool) {
    if count == 0 {
        return (None, false);
    }
    let offset_x = base_offset_x(bounds.width, count, scroll_x);
    let tile_y = (bounds.height - CELL_SIZE) * 0.5;

    // Check active unpin button first so clicking 'x' takes priority over tile drag
    if let Some(hi) = current_hover.filter(|&i| i < count) {
        let scale = hover_scale_springs
            .get(hi)
            .map(|s| s.value() as f32)
            .unwrap_or(1.08);
        let tile_x = offset_x + rest_field_x(hi);
        let uc = unpin_center_for_tile(tile_x, tile_y, scale);
        let dx = local_pt.x - uc.x;
        let dy = local_pt.y - uc.y;
        if dx * dx + dy * dy <= UNPIN_HIT_RADIUS * UNPIN_HIT_RADIUS {
            return (Some(hi), true);
        }
    }

    for i in 0..count {
        let tile_x = offset_x + rest_field_x(i);
        let tile_rect = Rectangle::new(
            Point::new(tile_x - 2.0, tile_y - 4.0),
            Size::new(CELL_SIZE + 4.0, CELL_SIZE + 8.0),
        );
        if tile_rect.contains(local_pt) {
            return (Some(i), false);
        }
    }

    (None, false)
}

impl<Message> canvas::Program<Message> for PinnedShelfCanvas<Message> {
    type State = PinnedShelfState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let count = self.items.len();
        state.sync_len(count);
        let max_scroll = max_scroll_for(bounds.width, count);
        state.scroll_x = state.scroll_x.clamp(0.0, max_scroll);

        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if state.drag.is_some() || max_scroll <= 0.0 {
                    return None;
                }
                let local_pt = cursor.position_in(bounds)?;
                let step = match delta {
                    mouse::ScrollDelta::Lines { x, y } => -(x + y) * 36.0,
                    mouse::ScrollDelta::Pixels { x, y } => -(x + y),
                };
                let next_scroll = (state.scroll_x + step).clamp(0.0, max_scroll);
                if (next_scroll - state.scroll_x).abs() > 0.1 {
                    state.scroll_x = next_scroll;
                    let (hi, hu) = hit_test_shelf(
                        local_pt,
                        bounds.size(),
                        count,
                        state.scroll_x,
                        state.hovered_index,
                        &state.hover_scale_springs,
                    );
                    state.hovered_index = hi;
                    state.hovered_unpin = hu;
                    return Some(Action::request_redraw().and_capture());
                }
                None
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(drag) = &mut state.drag {
                    let abs_pos = cursor.position()?;
                    let local_x = abs_pos.x - bounds.x;
                    let offset_x = base_offset_x(bounds.width, count, state.scroll_x);
                    let field_x = local_x - offset_x;

                    let dx = field_x - drag.last_field_x;
                    drag.last_field_x = field_x;
                    drag.cursor_local_x = local_x;
                    let tilt = (f64::from(dx) * 1.6).clamp(-8.0, 8.0);
                    state.tilt_damper.set_value(tilt);

                    let max_field_x = rest_field_x(count.saturating_sub(1));
                    drag.drag_field_x = (field_x - CELL_SIZE * 0.5).clamp(SHELF_PAD, max_field_x);

                    let raw_idx = (field_x - SHELF_PAD) / CELL_STEP;
                    let target = (raw_idx + 0.1)
                        .floor()
                        .clamp(0.0, count.saturating_sub(1) as f32)
                        as usize;
                    drag.to_index = target;
                    state.animating = true;
                    return Some(Action::request_redraw());
                }

                let (hi, hu) = match cursor.position_in(bounds) {
                    Some(pt) => hit_test_shelf(
                        pt,
                        bounds.size(),
                        count,
                        state.scroll_x,
                        state.hovered_index,
                        &state.hover_scale_springs,
                    ),
                    None => (None, false),
                };

                if state.hovered_index != hi || state.hovered_unpin != hu {
                    state.hovered_index = hi;
                    state.hovered_unpin = hu;
                    state.animating = true;
                    return Some(Action::request_redraw());
                }
                None
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.drag.is_none() && (state.hovered_index.is_some() || state.hovered_unpin) {
                    state.hovered_index = None;
                    state.hovered_unpin = false;
                    state.animating = true;
                    return Some(Action::request_redraw());
                }
                None
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let local_pt = cursor.position_in(bounds)?;
                let (hi, hu) = hit_test_shelf(
                    local_pt,
                    bounds.size(),
                    count,
                    state.scroll_x,
                    state.hovered_index,
                    &state.hover_scale_springs,
                );

                if hu {
                    if let Some(idx) = hi {
                        state.hovered_index = None;
                        state.hovered_unpin = false;
                        state.drag = None;
                        return Some(Action::publish((self.on_unpin)(idx)).and_capture());
                    }
                    return None;
                }

                if let Some(idx) = hi {
                    let offset_x = base_offset_x(bounds.width, count, state.scroll_x);
                    let field_x = local_pt.x - offset_x;
                    let max_field_x = rest_field_x(count.saturating_sub(1));
                    state.drag = Some(DragState {
                        from_index: idx,
                        to_index: idx,
                        drag_field_x: (field_x - CELL_SIZE * 0.5).clamp(SHELF_PAD, max_field_x),
                        last_field_x: field_x,
                        cursor_local_x: local_pt.x,
                    });
                    state.tilt_damper.set_value(0.0);
                    state.hovered_unpin = false;
                    state.animating = true;
                    return Some(Action::request_redraw().and_capture());
                }
                None
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(drag) = state.drag.take() {
                    state.tilt_damper.set_value(0.0);
                    state.snap_slots_to_rest(count);
                    state.animating = true;

                    if let Some(local_pt) = cursor.position_in(bounds) {
                        let (hi, hu) = hit_test_shelf(
                            local_pt,
                            bounds.size(),
                            count,
                            state.scroll_x,
                            None,
                            &state.hover_scale_springs,
                        );
                        state.hovered_index = hi;
                        state.hovered_unpin = hu;
                    } else {
                        state.hovered_index = None;
                        state.hovered_unpin = false;
                    }

                    if drag.from_index != drag.to_index
                        && drag.from_index < count
                        && drag.to_index < count
                    {
                        return Some(
                            Action::publish((self.on_reorder)(drag.from_index, drag.to_index))
                                .and_capture(),
                        );
                    }
                    return Some(Action::request_redraw().and_capture());
                }
                None
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                if !state.animating && state.drag.is_none() {
                    return None;
                }

                let dt = state
                    .last_tick
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f64())
                    .unwrap_or(1.0 / 60.0)
                    .clamp(0.001, 0.05);
                state.last_tick = Some(*now);

                let mut moving = false;

                // Edge auto-scroll when dragging near left/right edge of overflowing shelf
                if let Some(drag) = &mut state.drag {
                    if max_scroll > 0.0 {
                        let mut scroll_delta = 0.0_f32;
                        if drag.cursor_local_x < EDGE_SCROLL_ZONE {
                            let factor = (1.0 - (drag.cursor_local_x / EDGE_SCROLL_ZONE).clamp(0.0, 1.0))
                                .max(0.15);
                            scroll_delta = -EDGE_SCROLL_MAX_SPEED * factor * dt as f32;
                        } else if drag.cursor_local_x > bounds.width - EDGE_SCROLL_ZONE {
                            let dist = (bounds.width - drag.cursor_local_x).max(0.0);
                            let factor = (1.0 - (dist / EDGE_SCROLL_ZONE).clamp(0.0, 1.0)).max(0.15);
                            scroll_delta = EDGE_SCROLL_MAX_SPEED * factor * dt as f32;
                        }

                        if scroll_delta.abs() > 0.0 {
                            let next = (state.scroll_x + scroll_delta).clamp(0.0, max_scroll);
                            if (next - state.scroll_x).abs() > 0.01 {
                                state.scroll_x = next;
                                let offset_x = base_offset_x(bounds.width, count, state.scroll_x);
                                let field_x = drag.cursor_local_x - offset_x;
                                drag.last_field_x = field_x;
                                let max_field_x = rest_field_x(count.saturating_sub(1));
                                drag.drag_field_x =
                                    (field_x - CELL_SIZE * 0.5).clamp(SHELF_PAD, max_field_x);
                                let raw_idx = (field_x - SHELF_PAD) / CELL_STEP;
                                drag.to_index = (raw_idx + 0.1)
                                    .floor()
                                    .clamp(0.0, count.saturating_sub(1) as f32)
                                    as usize;
                                moving = true;
                            }
                        }
                    }

                    if state.tilt_damper.step(0.0, dt, 0.03) {
                        moving = true;
                    }
                } else if state.tilt_damper.step(0.0, dt, 0.03) {
                    moving = true;
                }

                let drag_pair = state.drag.map(|d| (d.from_index, d.to_index));
                for i in 0..count {
                    let target_slot = visual_slot_index(i, drag_pair);
                    let target_x = f64::from(rest_field_x(target_slot));
                    if state.slot_x_springs[i].step(target_x, dt, 0.08, 0.08) {
                        moving = true;
                    }

                    let target_scale =
                        if state.drag.is_none() && state.hovered_index == Some(i) {
                            1.08
                        } else {
                            1.0
                        };
                    if state.hover_scale_springs[i].step(target_scale, dt, 1e-3, 1e-3) {
                        moving = true;
                    }
                }

                if moving || state.drag.is_some() {
                    Some(Action::request_redraw())
                } else {
                    state.animating = false;
                    state.last_tick = None;
                    None
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let p = self.palette;
        let count = self.items.len();
        let mut base = Frame::new(renderer, bounds.size());
        let mut overlay = Frame::new(renderer, bounds.size());

        // Outer rounded dock-pill bar
        let bar_path = Path::rounded_rectangle(
            Point::ORIGIN,
            bounds.size(),
            Radius::from(14.0),
        );
        base.fill(&bar_path, p.surface_high);
        base.stroke(
            &bar_path,
            Stroke::default()
                .with_width(1.0)
                .with_color(p.outline_variant),
        );

        if count == 0 {
            base.fill_text(Text {
                content: "No pinned applications".to_string(),
                position: Point::new(bounds.width * 0.5, bounds.height * 0.5),
                max_width: (bounds.width - 24.0).max(40.0),
                color: p.text_muted,
                size: Pixels(12.5),
                line_height: text::LineHeight::default(),
                font: Font::DEFAULT,
                align_x: text::Alignment::Center,
                align_y: Vertical::Center,
                shaping: text::Shaping::Auto,
            });
            return vec![base.into_geometry()];
        }

        let offset_x = base_offset_x(bounds.width, count, state.scroll_x);
        let tile_y = (bounds.height - CELL_SIZE) * 0.5;
        let drag_pair = state.drag.map(|d| (d.from_index, d.to_index));

        for (i, item) in self.items.iter().enumerate() {
            let field_x = state
                .slot_x_springs
                .get(i)
                .map(|s| s.value() as f32)
                .unwrap_or_else(|| rest_field_x(visual_slot_index(i, drag_pair)));
            let tile_x = offset_x + field_x;

            // Skip tiles completely outside horizontal viewport
            if tile_x + CELL_SIZE < -12.0 || tile_x > bounds.width + 12.0 {
                continue;
            }

            let is_dragged_ghost = state.drag.is_some_and(|d| d.from_index == i);
            let is_hovered = state.drag.is_none() && state.hovered_index == Some(i);
            let display_num = slot_display_number(i, drag_pair);

            if is_dragged_ghost {
                draw_ghost_slot(&mut base, tile_x, tile_y, item, display_num, p);
            } else if is_hovered {
                let scale = state
                    .hover_scale_springs
                    .get(i)
                    .map(|s| s.value() as f32)
                    .unwrap_or(1.08);
                draw_regular_tile(
                    &mut overlay,
                    tile_x,
                    tile_y,
                    scale,
                    true,
                    item,
                    display_num,
                    p,
                );
                draw_unpin_button(&mut overlay, tile_x, tile_y, scale, state.hovered_unpin, p);
            } else {
                let scale = state
                    .hover_scale_springs
                    .get(i)
                    .map(|s| s.value() as f32)
                    .unwrap_or(1.0);
                draw_regular_tile(
                    &mut base,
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

        // Subtle horizontal scrollbar indicator when overflowing
        let cw = content_width(count);
        let max_scroll = (cw - bounds.width).max(0.0);
        if max_scroll > 0.0 && bounds.width > 40.0 {
            let track_x = 14.0;
            let track_w = bounds.width - 28.0;
            let track_y = bounds.height - 6.5;
            let track_path = Path::rounded_rectangle(
                Point::new(track_x, track_y),
                Size::new(track_w, 3.0),
                Radius::from(999.0),
            );
            base.fill(
                &track_path,
                Color {
                    a: 0.28,
                    ..p.outline_variant
                },
            );

            let thumb_w = ((bounds.width / cw) * track_w).clamp(24.0, track_w);
            let thumb_ratio = (state.scroll_x / max_scroll).clamp(0.0, 1.0);
            let thumb_x = track_x + thumb_ratio * (track_w - thumb_w);
            let thumb_path = Path::rounded_rectangle(
                Point::new(thumb_x, track_y),
                Size::new(thumb_w, 3.0),
                Radius::from(999.0),
            );
            base.fill(
                &thumb_path,
                Color {
                    a: 0.75,
                    ..p.outline
                },
            );
        }

        // Elevated floating drag proxy rendered last on overlay layer
        if let Some(drag) = state.drag
            && let Some(item) = self.items.get(drag.from_index)
        {
            let proxy_cx = offset_x + drag.drag_field_x + CELL_SIZE * 0.5;
            let proxy_cy = bounds.height * 0.5;
            let tilt_rad = (state.tilt_damper.value() as f32).to_radians();
            draw_floating_drag_proxy(
                &mut overlay,
                Point::new(proxy_cx, proxy_cy),
                tilt_rad,
                item,
                drag.to_index + 1,
                p,
            );
        }

        vec![base.into_geometry(), overlay.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.drag.is_some() {
            mouse::Interaction::Grabbing
        } else if state.hovered_index.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_regular_tile(
    frame: &mut Frame,
    tile_x: f32,
    tile_y: f32,
    scale: f32,
    hovered: bool,
    item: &PreviewIconItem,
    display_num: usize,
    p: Palette,
) {
    let cx = tile_x + CELL_SIZE * 0.5;
    let cy = tile_y + CELL_SIZE * 0.5;

    frame.with_save(|f| {
        f.translate(Vector::new(cx, cy));
        if (scale - 1.0).abs() > 1e-4 {
            f.scale(scale);
        }

        let half = CELL_SIZE * 0.5;
        let tile_path = Path::rounded_rectangle(
            Point::new(-half, -half),
            Size::new(CELL_SIZE, CELL_SIZE),
            Radius::from(12.0),
        );
        f.fill(
            &tile_path,
            if hovered {
                p.secondary_container
            } else {
                p.surface_highest
            },
        );
        f.stroke(
            &tile_path,
            Stroke::default()
                .with_width(if hovered { 1.5 } else { 1.0 })
                .with_color(if hovered {
                    p.primary
                } else {
                    p.outline_variant
                }),
        );

        let icon_half = ICON_SIZE * 0.5;
        let icon_rect = Rectangle::new(
            Point::new(-icon_half, -icon_half),
            Size::new(ICON_SIZE, ICON_SIZE),
        );
        draw_icon_or_monogram(f, icon_rect, item, p, 1.0);

        // Bottom-right position badge (17x17)
        let badge_r = 8.5;
        let badge_center = Point::new(half - badge_r + 2.0, half - badge_r + 2.0);
        f.fill(&Path::circle(badge_center, badge_r), p.primary);
        f.fill_text(Text {
            content: display_num.to_string(),
            position: badge_center,
            max_width: 24.0,
            color: p.on_primary,
            size: Pixels(9.5),
            line_height: text::LineHeight::default(),
            font: Font {
                weight: iced::font::Weight::Bold,
                ..Font::DEFAULT
            },
            align_x: text::Alignment::Center,
            align_y: Vertical::Center,
            shaping: text::Shaping::Auto,
        });
    });
}

fn draw_ghost_slot(
    frame: &mut Frame,
    tile_x: f32,
    tile_y: f32,
    item: &PreviewIconItem,
    display_num: usize,
    p: Palette,
) {
    let tile_path = Path::rounded_rectangle(
        Point::new(tile_x, tile_y),
        Size::new(CELL_SIZE, CELL_SIZE),
        Radius::from(12.0),
    );
    frame.fill(&tile_path, Color { a: 0.10, ..p.primary });
    frame.stroke(
        &tile_path,
        Stroke::default().with_width(2.0).with_color(p.primary),
    );

    let icon_offset = (CELL_SIZE - ICON_SIZE) * 0.5;
    let icon_rect = Rectangle::new(
        Point::new(tile_x + icon_offset, tile_y + icon_offset),
        Size::new(ICON_SIZE, ICON_SIZE),
    );
    draw_icon_or_monogram(frame, icon_rect, item, p, 0.35);

    let badge_r = 8.5;
    let badge_center = Point::new(
        tile_x + CELL_SIZE - badge_r + 2.0,
        tile_y + CELL_SIZE - badge_r + 2.0,
    );
    frame.fill(
        &Path::circle(badge_center, badge_r),
        Color { a: 0.60, ..p.primary },
    );
    frame.fill_text(Text {
        content: display_num.to_string(),
        position: badge_center,
        max_width: 24.0,
        color: Color {
            a: 0.85,
            ..p.on_primary
        },
        size: Pixels(9.5),
        line_height: text::LineHeight::default(),
        font: Font {
            weight: iced::font::Weight::Bold,
            ..Font::DEFAULT
        },
        align_x: text::Alignment::Center,
        align_y: Vertical::Center,
        shaping: text::Shaping::Auto,
    });
}

fn draw_unpin_button(
    frame: &mut Frame,
    tile_x: f32,
    tile_y: f32,
    tile_scale: f32,
    hovered_unpin: bool,
    p: Palette,
) {
    let center = unpin_center_for_tile(tile_x, tile_y, tile_scale);
    let r = if hovered_unpin {
        UNPIN_RADIUS * 1.12
    } else {
        UNPIN_RADIUS
    };
    let bg = if hovered_unpin {
        Color::from_rgb(1.0, 0.333, 0.333) // #FF5555
    } else {
        p.surface_highest
    };
    let border = if hovered_unpin {
        Color::from_rgb(1.0, 0.533, 0.533) // #FF8888
    } else {
        p.outline
    };
    let glyph_col = if hovered_unpin {
        Color::WHITE
    } else {
        p.text_secondary
    };

    let circle = Path::circle(center, r);
    frame.fill(&circle, bg);
    frame.stroke(&circle, Stroke::default().with_width(1.0).with_color(border));

    let arm = 3.2;
    frame.stroke(
        &Path::line(
            Point::new(center.x - arm, center.y - arm),
            Point::new(center.x + arm, center.y + arm),
        ),
        Stroke::default().with_width(1.6).with_color(glyph_col),
    );
    frame.stroke(
        &Path::line(
            Point::new(center.x + arm, center.y - arm),
            Point::new(center.x - arm, center.y + arm),
        ),
        Stroke::default().with_width(1.6).with_color(glyph_col),
    );
}

fn draw_floating_drag_proxy(
    frame: &mut Frame,
    center: Point,
    tilt_rad: f32,
    item: &PreviewIconItem,
    live_slot_num: usize,
    p: Palette,
) {
    frame.with_save(|f| {
        f.translate(Vector::new(center.x, center.y));
        f.rotate(Radians(tilt_rad));
        f.scale(1.22_f32);

        let half = CELL_SIZE * 0.5;

        // Soft drop shadow
        let shadow_path = Path::rounded_rectangle(
            Point::new(-half, -half + 4.0),
            Size::new(CELL_SIZE, CELL_SIZE),
            Radius::from(12.0),
        );
        f.fill(&shadow_path, Color::from_rgba(0.0, 0.0, 0.0, 0.28));

        let card_path = Path::rounded_rectangle(
            Point::new(-half, -half),
            Size::new(CELL_SIZE, CELL_SIZE),
            Radius::from(12.0),
        );
        f.fill(&card_path, p.primary_container);
        f.stroke(
            &card_path,
            Stroke::default().with_width(2.0).with_color(p.primary),
        );

        let icon_half = ICON_SIZE * 0.5;
        let icon_rect = Rectangle::new(
            Point::new(-icon_half, -icon_half),
            Size::new(ICON_SIZE, ICON_SIZE),
        );
        draw_icon_or_monogram(f, icon_rect, item, p, 1.0);

        // Live destination index badge (19x19)
        let badge_r = 9.5;
        let badge_center = Point::new(half - badge_r + 3.0, half - badge_r + 3.0);
        f.fill(&Path::circle(badge_center, badge_r), p.primary);
        f.fill_text(Text {
            content: live_slot_num.to_string(),
            position: badge_center,
            max_width: 28.0,
            color: p.on_primary,
            size: Pixels(10.0),
            line_height: text::LineHeight::default(),
            font: Font {
                weight: iced::font::Weight::Bold,
                ..Font::DEFAULT
            },
            align_x: text::Alignment::Center,
            align_y: Vertical::Center,
            shaping: text::Shaping::Auto,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_drag_slot_and_badge_numbers() {
        // Items [A(0), B(1), C(2), D(3)], dragging A(0) -> slot 2 (order becomes B, C, A, D)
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
        // Items [A(0), B(1), C(2), D(3)], dragging D(3) -> slot 1 (order becomes A, D, B, C)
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
}
