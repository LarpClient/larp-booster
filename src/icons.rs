//! Małe ikony do bocznego menu, rysowane kreskami (bez plików i czcionek z ikonami).

use std::f32::consts::{PI, TAU};

use eframe::egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use crate::Page;

/// Ikona strony, ok. 16 × 16 punktów ze środkiem w `c`.
pub fn draw(p: &Painter, c: Pos2, page: Page, color: Color32) {
    let s = Stroke::new(1.3, color);
    let at = |x: f32, y: f32| c + vec2(x, y);
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(points.iter().map(|&(x, y)| at(x, y)).collect(), s));
    };
    let closed = |points: &[(f32, f32)]| {
        p.add(Shape::closed_line(points.iter().map(|&(x, y)| at(x, y)).collect(), s));
    };
    let frame = |x: f32, y: f32, w: f32, h: f32, round: u8| {
        p.rect_stroke(Rect::from_min_size(at(x, y), vec2(w, h)), CornerRadius::same(round), s, StrokeKind::Middle);
    };
    let arc = |center: (f32, f32), radius: f32, from: f32, to: f32| {
        let points = (0..=20).map(|i| from + (to - from) * i as f32 / 20.0).map(|a| at(center.0 + radius * a.cos(), center.1 + radius * a.sin()));
        p.add(Shape::line(points.collect(), s));
    };
    match page {
        Page::Home => {
            line(&[(-7.5, -0.5), (0.0, -7.0), (7.5, -0.5)]);
            line(&[(-5.5, -1.5), (-5.5, 7.0), (5.5, 7.0), (5.5, -1.5)]);
        }
        Page::Games => {
            frame(-8.0, -4.5, 16.0, 10.0, 5);
            line(&[(-5.5, 0.5), (-2.5, 0.5)]);
            line(&[(-4.0, -1.0), (-4.0, 2.0)]);
            p.circle_filled(at(3.0, 1.5), 1.1, color);
            p.circle_filled(at(5.0, -0.8), 1.1, color);
        }
        Page::Boost => closed(&[(1.5, -8.0), (-5.0, 1.0), (-0.5, 1.0), (-1.5, 8.0), (5.0, -1.0), (0.5, -1.0)]),
        Page::Overlay => {
            frame(-8.0, -6.0, 16.0, 12.0, 2);
            p.rect_filled(Rect::from_min_size(at(-5.5, -3.5), vec2(6.0, 4.0)), CornerRadius::same(1), color);
        }
        Page::Picture => {
            p.circle_stroke(c, 7.0, s);
            let half: Vec<Pos2> = (0..=16).map(|i| -PI / 2.0 + PI * i as f32 / 16.0).map(|a| at(7.0 * a.cos(), 7.0 * a.sin())).collect();
            p.add(Shape::convex_polygon(half, color, Stroke::NONE));
        }
        Page::Pc => {
            frame(-8.0, -7.0, 16.0, 11.0, 2);
            line(&[(0.0, 4.0), (0.0, 7.0)]);
            line(&[(-4.0, 7.0), (4.0, 7.0)]);
        }
        Page::Test => {
            // prędkościomierz
            arc((0.0, 1.5), 7.5, PI * 0.85, PI * 2.15);
            line(&[(0.0, 1.5), (3.5, -2.5)]);
            p.circle_filled(at(0.0, 1.5), 1.4, color);
        }
        Page::Graphs => {
            line(&[(-7.5, -7.0), (-7.5, 7.0), (7.5, 7.0)]);
            line(&[(-4.5, 3.0), (-1.5, -2.0), (2.0, 1.0), (7.0, -5.0)]);
        }
        Page::Bios => {
            frame(-4.5, -4.5, 9.0, 9.0, 1);
            for offset in [-2.0, 2.0] {
                line(&[(offset, -7.5), (offset, -4.5)]);
                line(&[(offset, 4.5), (offset, 7.5)]);
                line(&[(-7.5, offset), (-4.5, offset)]);
                line(&[(4.5, offset), (7.5, offset)]);
            }
        }
        Page::Tweaks => {
            for (y, knob) in [(-5.0, 3.0), (0.0, -3.0), (5.0, 1.0)] {
                line(&[(-7.5, y), (knob - 2.0, y)]);
                line(&[(knob + 2.0, y), (7.5, y)]);
                p.circle_stroke(at(knob, y), 2.0, s);
            }
        }
        Page::Startup => {
            arc((0.0, 0.5), 7.0, -PI / 2.0 + 0.7, -PI / 2.0 + TAU - 0.7);
            line(&[(0.0, -8.0), (0.0, -1.0)]);
        }
        Page::Tools => {
            // skrzynka z narzędziami
            frame(-8.0, -3.0, 16.0, 10.0, 2);
            line(&[(-3.5, -3.0), (-3.5, -6.5), (3.5, -6.5), (3.5, -3.0)]);
            line(&[(-8.0, 1.0), (8.0, 1.0)]);
        }
    }
}
