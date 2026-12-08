//! Icons, drawn rather than shipped: each is laid out on a 16-unit grid and
//! scales to whatever rectangle it is given.

use eframe::egui::{
    pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
};

use crate::model::Icon;

/// Colours an icon may use.
#[derive(Clone, Copy)]
pub struct Ink {
    /// Folder bodies and container glyphs.
    pub blue: Color32,
    pub blue_dark: Color32,
    pub paper: Color32,
    pub paper_edge: Color32,
    pub paper_line: Color32,
    pub green: Color32,
    pub purple: Color32,
    pub gray: Color32,
    /// Line glyphs: sidebar places, toolbar buttons.
    pub line: Color32,
}

impl Ink {
    /// Everything in one colour, for a row drawn on the selection highlight.
    pub fn flat(color: Color32) -> Ink {
        Ink {
            blue: color,
            blue_dark: color,
            paper: Color32::TRANSPARENT,
            paper_edge: color,
            paper_line: color,
            green: color,
            purple: color,
            gray: color,
            line: color,
        }
    }
}

struct Grid<'a> {
    painter: &'a Painter,
    rect: Rect,
    unit: f32,
}

impl Grid<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + vec2(x * self.unit, y * self.unit)
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), vec2(w * self.unit, h * self.unit))
    }

    fn radius(&self, r: f32) -> CornerRadius {
        CornerRadius::same((r * self.unit).round().clamp(0.0, 255.0) as u8)
    }

    fn fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color32) {
        self.painter
            .rect_filled(self.rect(x, y, w, h), self.radius(r), color);
    }

    fn outline(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color32) {
        self.painter.rect_stroke(
            self.rect(x, y, w, h),
            self.radius(r),
            self.pen(color),
            StrokeKind::Inside,
        );
    }

    fn pen(&self, color: Color32) -> Stroke {
        Stroke::new((1.25 * self.unit).max(1.0), color)
    }

    fn line(&self, points: &[(f32, f32)], color: Color32) {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter.add(Shape::line(points, self.pen(color)));
    }

    fn ring(&self, x: f32, y: f32, r: f32, color: Color32) {
        self.painter
            .circle_stroke(self.at(x, y), r * self.unit, self.pen(color));
    }

    fn dot(&self, x: f32, y: f32, r: f32, color: Color32) {
        self.painter
            .circle_filled(self.at(x, y), r * self.unit, color);
    }

    fn folder(&self, body: Color32, tab: Color32) {
        self.fill(1.0, 2.5, 6.5, 4.0, 1.2, tab);
        self.fill(1.0, 4.2, 14.0, 9.6, 1.6, body);
    }

    fn page(&self, ink: &Ink) {
        let (x, y, w, h, fold) = (3.0, 1.0, 10.0, 14.0, 3.4);
        let outline = vec![
            self.at(x, y),
            self.at(x + w - fold, y),
            self.at(x + w, y + fold),
            self.at(x + w, y + h),
            self.at(x, y + h),
        ];
        self.painter.add(Shape::convex_polygon(
            outline,
            ink.paper,
            Stroke::new(self.unit.max(1.0), ink.paper_edge),
        ));
        self.painter.add(Shape::line(
            vec![
                self.at(x + w - fold, y),
                self.at(x + w - fold, y + fold),
                self.at(x + w, y + fold),
            ],
            Stroke::new(self.unit.max(1.0), ink.paper_edge),
        ));
    }
}

pub fn draw(painter: &Painter, icon: Icon, rect: Rect, ink: &Ink) {
    let side = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), vec2(side, side));
    let g = Grid {
        painter,
        rect,
        unit: side / 16.0,
    };
    match icon {
        Icon::Folder => g.folder(ink.blue, ink.blue_dark),
        Icon::Link => {
            g.folder(ink.blue, ink.blue_dark);
            // The alias arrow.
            let white = if ink.paper == Color32::TRANSPARENT {
                ink.paper_edge
            } else {
                Color32::WHITE
            };
            g.line(&[(5.0, 11.5), (10.5, 7.0)], white);
            g.line(&[(7.2, 6.8), (10.6, 6.8), (10.6, 10.2)], white);
        }
        Icon::List => {
            for row in 0..3 {
                let y = 3.0 + row as f32 * 4.0;
                g.dot(2.6, y + 1.0, 1.1, ink.blue_dark);
                g.fill(5.2, y, 9.6, 2.0, 1.0, ink.blue);
            }
        }
        Icon::Map => {
            for row in 0..3 {
                let y = 2.6 + row as f32 * 4.0;
                g.fill(1.2, y, 4.6, 2.8, 0.9, ink.blue_dark);
                g.fill(7.0, y, 7.8, 2.8, 0.9, ink.blue);
            }
        }
        Icon::Set => {
            for (x, y) in [(1.8, 1.8), (8.6, 1.8), (1.8, 8.6), (8.6, 8.6)] {
                g.fill(x, y, 5.6, 5.6, 1.4, ink.blue);
            }
        }
        Icon::Doc => {
            g.page(ink);
        }
        Icon::Text => {
            g.page(ink);
            for (i, width) in [5.4, 6.0, 3.8].into_iter().enumerate() {
                let y = 6.6 + i as f32 * 2.3;
                g.line(&[(5.0, y), (5.0 + width, y)], ink.paper_line);
            }
        }
        Icon::App | Icon::AppOff => {
            let color = if icon == Icon::App {
                ink.purple
            } else {
                ink.gray
            };
            g.fill(1.5, 1.5, 13.0, 13.0, 3.4, color);
            let mark = if ink.paper == Color32::TRANSPARENT {
                Color32::TRANSPARENT
            } else {
                Color32::WHITE
            };
            g.dot(8.0, 8.0, 2.6, mark);
        }
        Icon::Pulse => {
            g.line(
                &[
                    (1.0, 9.0),
                    (4.2, 9.0),
                    (6.0, 3.6),
                    (8.6, 13.0),
                    (10.6, 7.0),
                    (11.8, 9.0),
                    (15.0, 9.0),
                ],
                ink.green,
            );
        }
        Icon::Event => g.dot(8.0, 8.0, 3.0, ink.green),
        Icon::Query => {
            g.fill(1.0, 2.0, 14.0, 12.0, 2.4, ink.gray);
            let mark = if ink.paper == Color32::TRANSPARENT {
                Color32::TRANSPARENT
            } else {
                Color32::WHITE
            };
            g.line(&[(4.0, 5.6), (6.6, 8.0), (4.0, 10.4)], mark);
            g.line(&[(8.2, 10.6), (11.8, 10.6)], mark);
        }
        Icon::Apps => {
            for (x, y) in [(2.0, 2.0), (9.0, 2.0), (2.0, 9.0), (9.0, 9.0)] {
                g.outline(x, y, 5.0, 5.0, 1.4, ink.line);
            }
        }
        Icon::Threads => {
            g.line(&[(4.0, 2.0), (4.0, 14.0)], ink.line);
            g.line(&[(4.0, 6.0), (8.0, 6.0), (11.0, 3.4)], ink.line);
            g.line(&[(4.0, 11.0), (8.0, 11.0), (11.0, 13.4)], ink.line);
            g.dot(12.0, 3.0, 1.5, ink.line);
            g.dot(12.0, 13.6, 1.5, ink.line);
        }
        Icon::Network => {
            g.line(&[(8.0, 3.6), (3.4, 12.0)], ink.line);
            g.line(&[(8.0, 3.6), (12.6, 12.0)], ink.line);
            g.line(&[(3.4, 12.0), (12.6, 12.0)], ink.line);
            for (x, y) in [(8.0, 3.6), (3.4, 12.0), (12.6, 12.0)] {
                g.dot(x, y, 2.1, ink.line);
            }
        }
        Icon::Clock => {
            g.ring(8.0, 8.0, 6.2, ink.line);
            g.line(&[(8.0, 4.4), (8.0, 8.0), (10.6, 9.6)], ink.line);
        }
        Icon::Disk => {
            g.outline(1.5, 4.0, 13.0, 8.5, 2.0, ink.line);
            g.line(&[(1.8, 9.2), (14.2, 9.2)], ink.line);
            g.dot(11.6, 10.8, 0.9, ink.line);
        }
        Icon::Globe => {
            g.ring(8.0, 8.0, 6.2, ink.line);
            g.line(&[(1.8, 8.0), (14.2, 8.0)], ink.line);
            let arc = |bulge: f32| -> Vec<(f32, f32)> {
                (0..=12)
                    .map(|i| {
                        let t = i as f32 / 12.0;
                        let y = 1.8 + t * 12.4;
                        let x = 8.0 + bulge * (std::f32::consts::PI * t).sin();
                        (x, y)
                    })
                    .collect()
            };
            g.line(&arc(-3.2), ink.line);
            g.line(&arc(3.2), ink.line);
        }
    }
}

/// Glyphs for toolbar buttons and row furniture.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Back,
    Forward,
    Chevron,
    Down,
    /// Leads out of the program, to a browser.
    Out,
    Refresh,
    Inspector,
    Search,
    Clear,
    /// A speech bubble: the assistant.
    Chat,
    /// Sliders: settings.
    Settings,
    /// A pencil over a sheet: start a new conversation.
    Compose,
    /// An arrow pointing up: send.
    Send,
    Stop,
}

pub fn glyph(painter: &Painter, glyph: Glyph, rect: Rect, color: Color32) {
    let side = rect.width().min(rect.height());
    let rect = Rect::from_center_size(rect.center(), vec2(side, side));
    let g = Grid {
        painter,
        rect,
        unit: side / 16.0,
    };
    let pen = Stroke::new((1.5 * g.unit).max(1.2), color);
    let line = |points: &[(f32, f32)]| {
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| g.at(x, y)).collect();
        painter.add(Shape::line(points, pen));
    };
    match glyph {
        Glyph::Back => line(&[(10.0, 3.0), (5.0, 8.0), (10.0, 13.0)]),
        Glyph::Forward | Glyph::Chevron => line(&[(6.0, 3.0), (11.0, 8.0), (6.0, 13.0)]),
        Glyph::Down => line(&[(3.0, 6.0), (8.0, 11.0), (13.0, 6.0)]),
        Glyph::Out => {
            line(&[(4.5, 11.5), (11.5, 4.5)]);
            line(&[(6.0, 4.5), (11.5, 4.5), (11.5, 10.0)]);
        }
        Glyph::Refresh => {
            // A clockwise arc from the right round to the top, and a head
            // whose base straddles the arc's end and whose tip is on the
            // circle further round, so it lies along the arc.
            let center = g.at(8.0, 8.6);
            let spot = |degrees: f32, radius: f32| {
                let angle = degrees.to_radians();
                center + vec2(angle.cos(), angle.sin()) * radius * g.unit
            };
            let (from, to, radius) = (15.0, 275.0, 5.0);
            let points: Vec<Pos2> = (0..=26)
                .map(|i| spot(from + (to - from) * i as f32 / 26.0, radius))
                .collect();
            painter.add(Shape::line(points, pen));
            painter.add(Shape::convex_polygon(
                vec![
                    spot(to, radius + 2.7),
                    spot(to + 42.0, radius),
                    spot(to, radius - 2.7),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Glyph::Inspector => {
            painter.rect_stroke(
                g.rect(1.5, 3.0, 13.0, 10.0),
                g.radius(2.2),
                pen,
                StrokeKind::Inside,
            );
            line(&[(10.2, 3.4), (10.2, 12.6)]);
        }
        Glyph::Search => {
            painter.circle_stroke(g.at(7.0, 7.0), 4.2 * g.unit, pen);
            line(&[(10.2, 10.2), (13.6, 13.6)]);
        }
        Glyph::Clear => {
            painter.circle_filled(g.at(8.0, 8.0), 6.0 * g.unit, color);
            let cross = Stroke::new((1.3 * g.unit).max(1.0), Color32::WHITE);
            painter.line_segment([g.at(5.8, 5.8), g.at(10.2, 10.2)], cross);
            painter.line_segment([g.at(10.2, 5.8), g.at(5.8, 10.2)], cross);
        }
        Glyph::Chat => {
            // One outline, so the tail opens out of the bubble.
            let (left, top, right, bottom, round) = (2.0, 2.6, 14.0, 10.8, 2.6);
            let corners = [
                (left + round, top + round),
                (right - round, top + round),
                (right - round, bottom - round),
                (left + round, bottom - round),
            ];
            let mut points = Vec::new();
            for (turn, (x, y)) in corners.into_iter().enumerate() {
                if turn == 3 {
                    points.extend([g.at(8.6, bottom), g.at(5.4, 13.6), g.at(5.4, bottom)]);
                }
                for step in 0..=6 {
                    let angle = (180.0 + 90.0 * turn as f32 + 15.0 * step as f32).to_radians();
                    points.push(g.at(x + round * angle.cos(), y + round * angle.sin()));
                }
            }
            painter.add(Shape::closed_line(points, pen));
        }
        Glyph::Settings => {
            for (y, knob) in [(4.0, 10.5), (8.0, 5.5), (12.0, 9.5)] {
                line(&[(2.0, y), (14.0, y)]);
                painter.circle_filled(g.at(knob, y), 2.1 * g.unit, color);
            }
        }
        Glyph::Compose => {
            line(&[
                (8.0, 3.5),
                (3.0, 3.5),
                (3.0, 13.0),
                (12.5, 13.0),
                (12.5, 8.0),
            ]);
            line(&[(13.6, 2.4), (7.4, 8.6)]);
        }
        Glyph::Send => {
            line(&[(8.0, 12.8), (8.0, 3.6)]);
            line(&[(4.0, 7.4), (8.0, 3.4), (12.0, 7.4)]);
        }
        Glyph::Stop => {
            painter.rect_filled(g.rect(4.0, 4.0, 8.0, 8.0), g.radius(1.6), color);
        }
    }
}

/// The ship glyph on the connect sheet: a disk with a sail.
pub fn emblem(painter: &Painter, rect: Rect, color: Color32) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) / 2.0;
    painter.circle_filled(center, radius, color);
    let unit = radius / 8.0;
    let at = |x: f32, y: f32| pos2(center.x + x * unit, center.y + y * unit);
    let white = Color32::WHITE;
    painter.add(Shape::convex_polygon(
        vec![at(-0.6, -4.6), at(-0.6, 1.4), at(-4.2, 1.4)],
        white,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![at(0.6, -3.4), at(3.8, 1.4), at(0.6, 1.4)],
        white,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![at(-4.6, 2.6), at(4.6, 2.6), at(3.0, 4.6), at(-3.0, 4.6)],
        white,
        Stroke::NONE,
    ));
}
