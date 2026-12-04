//! Custom interactive 2D `Canvas` previews:
//! 1. Clickable 4-edge screen placement diagram (`PlacementCanvas`)
//! 2. Interactive Snappy magnification simulator powered by `snappy_core::math` (`SnappyPreviewCanvas`)
//! 3. Live mini-dock & context menu theme preview (`ThemePreviewCanvas`)

use iced::border::Radius;
use iced::mouse;
use iced::widget::canvas::{self, Event, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

use snappy_core::config::{Alignment, DockConfig, DockMode, LauncherPos, Position};
use snappy_core::math::{CurveParams, MagnificationLayout, curve_weight};

use crate::theme::{Palette, to_iced_color};

// ── 1. Screen Edge Placement Preview ───────────────────────────────────────────

/// Interactive 4-edge monitor diagram; clicking Top/Bottom/Left/Right selects `Position`.
pub struct PlacementCanvas<Message> {
    pub palette: Palette,
    pub position: Position,
    pub alignment: Alignment,
    pub full_width: bool,
    pub on_select: fn(Position) -> Message,
}

#[derive(Default)]
pub struct PlacementState {
    hovered_edge: Option<Position>,
}

impl<Message> PlacementCanvas<Message> {
    fn edge_zones(bounds: Rectangle) -> [(Position, Rectangle); 4] {
        let pad = 12.0;
        let w = (bounds.width - pad * 2.0).max(40.0);
        let h = (bounds.height - pad * 2.0).max(40.0);
        let t = 22.0;
        [
            (Position::Top, Rectangle::new(Point::new(pad + t, pad), Size::new(w - t * 2.0, t))),
            (Position::Bottom, Rectangle::new(Point::new(pad + t, pad + h - t), Size::new(w - t * 2.0, t))),
            (Position::Left, Rectangle::new(Point::new(pad, pad + t), Size::new(t, h - t * 2.0))),
            (Position::Right, Rectangle::new(Point::new(pad + w - t, pad + t), Size::new(t, h - t * 2.0))),
        ]
    }
}

impl<Message> canvas::Program<Message> for PlacementCanvas<Message> {
    type State = PlacementState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let local = cursor.position_in(bounds);
        let hovered = local.and_then(|pt| {
            Self::edge_zones(bounds)
                .into_iter()
                .find(|(_, rect)| rect.contains(pt))
                .map(|(pos, _)| pos)
        });

        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.hovered_edge != hovered {
                    state.hovered_edge = hovered;
                    return Some(canvas::Action::request_redraw());
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                if state.hovered_edge.is_some() {
                    state.hovered_edge = None;
                    return Some(canvas::Action::request_redraw());
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = hovered {
                    return Some(canvas::Action::publish((self.on_select)(pos)).and_capture());
                }
            }
            _ => {}
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.hovered_edge.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let pad = 12.0;
        let screen = Rectangle::new(
            Point::new(pad, pad),
            Size::new((bounds.width - pad * 2.0).max(40.0), (bounds.height - pad * 2.0).max(40.0)),
        );

        let screen_path = Path::rounded_rectangle(
            screen.position(),
            screen.size(),
            Radius::from(10.0),
        );
        frame.fill(&screen_path, self.palette.surface_high);
        frame.stroke(
            &screen_path,
            Stroke::default().with_color(self.palette.outline_variant).with_width(1.2),
        );

        // Subtle wallpaper grid accent inside screen frame.
        let inner = Path::rounded_rectangle(
            Point::new(screen.x + 8.0, screen.y + 8.0),
            Size::new((screen.width - 16.0).max(10.0), (screen.height - 16.0).max(10.0)),
            Radius::from(6.0),
        );
        frame.fill(
            &inner,
            Color {
                a: 0.45,
                ..self.palette.bg
            },
        );

        // Draw subtle hover hints for edge hit zones.
        for (pos, zone) in Self::edge_zones(bounds) {
            if state.hovered_edge == Some(pos) && pos != self.position {
                let p = Path::rounded_rectangle(zone.position(), zone.size(), Radius::from(5.0));
                frame.fill(
                    &p,
                    Color {
                        a: 0.16,
                        ..self.palette.primary
                    },
                );
            }
        }

        // Compute simulated dock pill geometry inside screen frame.
        let inset = 6.0;
        let thickness = 11.0;
        let length_frac = if self.full_width { 0.94 } else { 0.46 };

        let dock_rect = match self.position {
            Position::Bottom | Position::Top => {
                let w = (screen.width - inset * 2.0) * length_frac;
                let x = match self.alignment {
                    Alignment::Start => screen.x + inset,
                    Alignment::Center => screen.x + (screen.width - w) * 0.5,
                    Alignment::End => screen.x + screen.width - inset - w,
                };
                let y = if self.position == Position::Bottom {
                    screen.y + screen.height - inset - thickness
                } else {
                    screen.y + inset
                };
                Rectangle::new(Point::new(x, y), Size::new(w, thickness))
            }
            Position::Left | Position::Right => {
                let h = (screen.height - inset * 2.0) * length_frac;
                let y = match self.alignment {
                    Alignment::Start => screen.y + inset,
                    Alignment::Center => screen.y + (screen.height - h) * 0.5,
                    Alignment::End => screen.y + screen.height - inset - h,
                };
                let x = if self.position == Position::Left {
                    screen.x + inset
                } else {
                    screen.x + screen.width - inset - thickness
                };
                Rectangle::new(Point::new(x, y), Size::new(thickness, h))
            }
        };

        let dock_path = Path::rounded_rectangle(
            dock_rect.position(),
            dock_rect.size(),
            Radius::from(if self.full_width { 3.0 } else { 5.5 }),
        );
        frame.fill(&dock_path, self.palette.primary);

        // Mini dot markers on the simulated dock pill.
        for step in [-1.0_f32, 0.0, 1.0] {
            let center = if self.position.is_horizontal() {
                Point::new(dock_rect.center_x() + step * 11.0, dock_rect.center_y())
            } else {
                Point::new(dock_rect.center_x(), dock_rect.center_y() + step * 10.0)
            };
            frame.fill(&Path::circle(center, 2.1), self.palette.on_primary);
        }

        frame.fill_text(Text {
            content: "Click an edge to anchor".to_string(),
            position: Point::new(screen.center_x(), screen.center_y() - 6.0),
            color: self.palette.text_muted,
            size: iced::Pixels(11.0),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}

// ── 2. Interactive Snappy Magnification Simulator ──────────────────────────────

/// Live hover-interactive dock preview driven directly by `snappy_core::math`.
pub struct SnappyPreviewCanvas<'a> {
    pub palette: Palette,
    pub cfg: &'a DockConfig,
}

#[derive(Default)]
pub struct SnappyPreviewState {
    hover_x: Option<f32>,
}

const PREVIEW_TILE_COLORS: [Color; 7] = [
    Color::from_rgb(0.45, 0.67, 0.98),
    Color::from_rgb(0.95, 0.54, 0.66),
    Color::from_rgb(0.65, 0.89, 0.63),
    Color::from_rgb(0.98, 0.78, 0.48),
    Color::from_rgb(0.80, 0.65, 0.97),
    Color::from_rgb(0.54, 0.86, 0.92),
    Color::from_rgb(0.95, 0.62, 0.45),
];

impl<Message> canvas::Program<Message> for SnappyPreviewCanvas<'_> {
    type State = SnappyPreviewState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let next = cursor.position_in(bounds).map(|p| p.x);
                if state.hover_x != next {
                    state.hover_x = next;
                    return Some(canvas::Action::request_redraw());
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) if state.hover_x.is_some() => {
                state.hover_x = None;
                return Some(canvas::Action::request_redraw());
            }
            _ => {}
        }
        None
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.hover_x.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let bg_path = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), Radius::from(12.0));
        frame.fill(&bg_path, self.palette.surface_high);
        frame.stroke(
            &bg_path,
            Stroke::default().with_color(self.palette.outline_variant).with_width(1.0),
        );

        let count = PREVIEW_TILE_COLORS.len();
        let base_extent = 32.0_f64;
        let spacing = (self.cfg.icon_spacing as f64) * 0.85;
        let mag = if self.cfg.mode == DockMode::Snappy {
            self.cfg.magnification.clamp(0.0, 2.0) * 0.72
        } else {
            0.0
        };
        let params = CurveParams {
            curve: self.cfg.curve,
            cell_extent: base_extent,
            spacing,
            magnification: mag,
            spread: self.cfg.spread,
            rise_spacing: self.cfg.rise_spacing,
        };

        let resting_w = count as f64 * base_extent + (count - 1) as f64 * spacing;
        let start_x = (f64::from(bounds.width) - resting_w) * 0.5;
        let pointer_axis_px = state.hover_x.map(|hx| f64::from(hx) - start_x);

        let mut layout = MagnificationLayout::with_capacity(count);
        layout.compute(count, pointer_axis_px, &params, Alignment::Center, false);

        // Compute animated pill bounds enclosing displaced items.
        let mut min_x = f64::MAX;
        let mut max_x = f64::MIN;
        for i in 0..count {
            let cx = start_x + layout.centers[i];
            let half = base_extent * layout.scales[i] * 0.5;
            min_x = min_x.min(cx - half);
            max_x = max_x.max(cx + half);
        }
        let pill_pad = 10.0_f32;
        let pill_h = 46.0_f32;
        let base_bottom = bounds.height - 16.0;
        let pill_x = (min_x as f32 - pill_pad).max(12.0);
        let pill_w = ((max_x - min_x) as f32 + pill_pad * 2.0).min(bounds.width - 24.0);

        let pill = Path::rounded_rectangle(
            Point::new(pill_x, base_bottom - pill_h),
            Size::new(pill_w, pill_h),
            Radius::from(14.0),
        );
        frame.fill(&pill, self.palette.surface);
        frame.stroke(
            &pill,
            Stroke::default().with_color(self.palette.outline_variant).with_width(1.0),
        );

        // Draw tiles sorted by scale so magnified center tile sits cleanly in front.
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|&a, &b| layout.scales[a].total_cmp(&layout.scales[b]));

        let resting_cy = (base_bottom - pill_h * 0.5) as f64;
        for idx in order {
            let s = layout.scales[idx];
            let lift = (s - 1.0) * base_extent * 0.82;
            let size = (base_extent * s) as f32;
            let cx = (start_x + layout.centers[idx]) as f32;
            let cy = (resting_cy - lift) as f32;
            let tile = Path::rounded_rectangle(
                Point::new(cx - size * 0.5, cy - size * 0.5),
                Size::new(size, size),
                Radius::from(size * 0.26),
            );
            frame.fill(&tile, PREVIEW_TILE_COLORS[idx]);
            frame.stroke(
                &tile,
                Stroke::default()
                    .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.25))
                    .with_width(1.0),
            );
        }

        // Draw miniature curve profile trace at top-right.
        let gx = bounds.width - 108.0;
        let gy = 14.0;
        let gw = 92.0;
        let gh = 26.0;
        let curve_path = Path::new(|builder| {
            let steps = 28;
            for step in 0..=steps {
                let u = step as f64 / steps as f64;
                let factor = curve_weight(self.cfg.curve, (u - 0.5) * 2.0);
                let px = gx + (u as f32) * gw;
                let py = gy + gh - (factor as f32) * (gh - 4.0);
                if step == 0 {
                    builder.move_to(Point::new(px, py));
                } else {
                    builder.line_to(Point::new(px, py));
                }
            }
        });
        frame.stroke(
            &curve_path,
            Stroke::default().with_color(self.palette.primary).with_width(2.0),
        );

        let hint = if state.hover_x.is_some() {
            format!("{:?} • {:.2}x peak", self.cfg.curve, 1.0 + mag)
        } else if self.cfg.mode == DockMode::Snappy {
            "Hover across tiles to test curve & springs".to_string()
        } else {
            "Static mode (switch to Snappy to test magnification)".to_string()
        };
        frame.fill_text(Text {
            content: hint,
            position: Point::new(14.0, 14.0),
            color: self.palette.text_muted,
            size: iced::Pixels(11.5),
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}

// ── 3. Live Dock + Context Menu Theme Preview ─────────────────────────────────

/// Miniature live preview of `[Theme]` applied to both the dock pill and right-click context menu.
pub struct ThemePreviewCanvas<'a> {
    pub palette: Palette,
    pub cfg: &'a DockConfig,
}

impl<Message> canvas::Program<Message> for ThemePreviewCanvas<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let t = &self.cfg.theme;

        // Subtle wallpaper backdrop so semi-transparent dock backgrounds show clearly.
        let outer = Path::rounded_rectangle(Point::ORIGIN, bounds.size(), Radius::from(14.0));
        frame.fill(&outer, self.palette.surface_high);
        frame.stroke(
            &outer,
            Stroke::default().with_color(self.palette.outline_variant).with_width(1.0),
        );

        // Decorative subtle wallpaper orbs behind the dock pill.
        frame.fill(
            &Path::circle(Point::new(bounds.width * 0.24, bounds.height * 0.56), 54.0),
            Color {
                a: 0.22,
                ..to_iced_color(t.accent)
            },
        );
        frame.fill(
            &Path::circle(Point::new(bounds.width * 0.62, bounds.height * 0.34), 44.0),
            Color {
                a: 0.14,
                ..self.palette.primary
            },
        );

        // Mini Dock Pill at bottom-left/center.
        let pill_w = (bounds.width * 0.56).min(340.0);
        let pill_h = 56.0;
        let pill_x = 22.0;
        let pill_y = bounds.height - pill_h - 16.0;
        let radius = (t.radius as f32).min(pill_h * 0.5);

        let pill_path = Path::rounded_rectangle(
            Point::new(pill_x, pill_y),
            Size::new(pill_w, pill_h),
            Radius::from(radius),
        );
        frame.fill(&pill_path, to_iced_color(t.bg));
        if t.border_width > 0 {
            frame.stroke(
                &pill_path,
                Stroke::default()
                    .with_color(to_iced_color(t.border_color))
                    .with_width((t.border_width as f32).min(4.0)),
            );
        }

        // Render mini launcher + 4 app icons + running/active dots.
        let tile = 32.0;
        let step = 42.0;
        let start_x = pill_x + 14.0;
        let icon_y = pill_y + 9.0;

        for slot in 0..5 {
            let x = start_x + slot as f32 * step;
            let is_launcher = self.cfg.launcher_pos != LauncherPos::None && slot == 0;

            if is_launcher && self.cfg.launcher_hover_bg {
                let lbg = Path::rounded_rectangle(
                    Point::new(x - 3.0, icon_y - 3.0),
                    Size::new(tile + 6.0, tile + 6.0),
                    Radius::from(9.0),
                );
                frame.fill(&lbg, to_iced_color(t.launcher_hover_bg));
            } else if slot == 2 && self.cfg.icon_hover_bg {
                let hbg = Path::rounded_rectangle(
                    Point::new(x - 3.0, icon_y - 3.0),
                    Size::new(tile + 6.0, tile + 6.0),
                    Radius::from(9.0),
                );
                frame.fill(&hbg, to_iced_color(t.icon_hover_bg));
            }

            if is_launcher {
                // 9-dot grid
                for gx in 0..3 {
                    for gy in 0..3 {
                        let dot_p = Point::new(x + 7.0 + gx as f32 * 9.0, icon_y + 7.0 + gy as f32 * 9.0);
                        frame.fill(&Path::circle(dot_p, 2.0), to_iced_color(t.text_color));
                    }
                }
            } else {
                let color = PREVIEW_TILE_COLORS[slot % PREVIEW_TILE_COLORS.len()];
                let p = Path::rounded_rectangle(
                    Point::new(x + 2.0, icon_y + 2.0),
                    Size::new(tile - 4.0, tile - 4.0),
                    Radius::from(8.0),
                );
                frame.fill(&p, color);

                // Dots underneath.
                let dot_y = pill_y + pill_h - 6.5;
                if slot == 2 {
                    let pill_dot = Path::rounded_rectangle(
                        Point::new(x + tile * 0.5 - 7.0, dot_y - 2.0),
                        Size::new(14.0, 4.0),
                        Radius::from(2.0),
                    );
                    frame.fill(&pill_dot, to_iced_color(t.dot_active));
                } else if slot == 1 || slot == 3 {
                    frame.fill(
                        &Path::circle(Point::new(x + tile * 0.5, dot_y), 2.2),
                        to_iced_color(t.dot_running),
                    );
                }
            }
        }

        // Mini Context Menu preview on right side.
        let menu_w = 180.0;
        let menu_h = 112.0;
        let menu_x = bounds.width - menu_w - 20.0;
        let menu_y = (bounds.height - menu_h) * 0.5;
        let menu_path = Path::rounded_rectangle(
            Point::new(menu_x, menu_y),
            Size::new(menu_w, menu_h),
            Radius::from(12.0),
        );
        frame.fill(&menu_path, to_iced_color(t.menu_bg));
        frame.stroke(
            &menu_path,
            Stroke::default()
                .with_color(to_iced_color(t.menu_border))
                .with_width(1.0),
        );

        // Header + accent bar + hovered row + normal row.
        frame.fill_text(Text {
            content: "Firefox".to_string(),
            position: Point::new(menu_x + 12.0, menu_y + 10.0),
            color: to_iced_color(t.menu_text_color),
            size: iced::Pixels(12.0),
            ..Text::default()
        });
        frame.fill_rectangle(
            Point::new(menu_x + 10.0, menu_y + 30.0),
            Size::new(menu_w - 20.0, 1.0),
            to_iced_color(t.menu_separator),
        );

        let hover_row = Path::rounded_rectangle(
            Point::new(menu_x + 8.0, menu_y + 38.0),
            Size::new(menu_w - 16.0, 26.0),
            Radius::from(7.0),
        );
        frame.fill(&hover_row, to_iced_color(t.menu_hover_bg));
        frame.fill_rectangle(
            Point::new(menu_x + 11.0, menu_y + 44.0),
            Size::new(3.0, 14.0),
            to_iced_color(t.menu_accent),
        );
        frame.fill_text(Text {
            content: "Focus Window".to_string(),
            position: Point::new(menu_x + 20.0, menu_y + 43.0),
            color: to_iced_color(t.menu_text_color),
            size: iced::Pixels(11.5),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: "Unpin from Dock".to_string(),
            position: Point::new(menu_x + 20.0, menu_y + 74.0),
            color: to_iced_color(t.menu_text_color),
            size: iced::Pixels(11.5),
            ..Text::default()
        });

        vec![frame.into_geometry()]
    }
}
