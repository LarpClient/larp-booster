//! Dymki z powiadomieniami na dole okna: wjeżdżają, chwilę stoją i znikają.

use std::time::Duration;

use eframe::egui::{self, CornerRadius, Id, LayerId, Order, Shape, Stroke, StrokeKind, pos2, vec2};

use crate::fx;
use crate::theme::*;

struct Toast {
    text: String,
    warn: bool,
    born: Option<f64>,
}

impl Toast {
    fn life(&self) -> f64 {
        if self.warn { 9.0 } else { 4.0 }
    }
}

#[derive(Default)]
pub struct Toasts(Vec<Toast>);

impl Toasts {
    pub fn ok(&mut self, text: impl Into<String>) {
        self.push(text.into(), false);
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.push(text.into(), true);
    }

    fn push(&mut self, text: String, warn: bool) {
        // to samo jeszcze raz tylko odświeża dymek
        self.0.retain(|t| t.text != text);
        self.0.push(Toast { text, warn, born: None });
        if self.0.len() > 4 {
            self.0.remove(0);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, busy: bool) {
        let now = ctx.input(|i| i.time);
        for toast in &mut self.0 {
            toast.born.get_or_insert(now);
        }
        self.0.retain(|t| now - t.born.unwrap_or(now) < t.life());

        let screen = ctx.content_rect();
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("toasts")));
        let mut bottom = screen.bottom() - 22.0;
        let mut moving = busy;
        let mut next: Option<f64> = None;

        let pill = |text: &str, edge: egui::Color32, alpha: f32, slide: f32, bottom: f32| {
            let mut p = painter.clone();
            p.multiply_opacity(alpha);
            let galley = p.layout(text.into(), font(13.5), TEXT, 460.0);
            let size = galley.size() + vec2(58.0, 22.0);
            let rect = egui::Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, bottom - size.y + slide), size);
            let round = CornerRadius::same(14);
            let shadow = egui::Shadow { offset: [0, 6], blur: 22, spread: 0, color: egui::Color32::from_black_alpha(140) };
            p.add(shadow.as_shape(rect, round));
            p.rect(rect, round, CARD_HOVER, Stroke::new(1.0, edge.gamma_multiply(0.55)), StrokeKind::Inside);
            p.galley(pos2(rect.left() + 42.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
            (p, pos2(rect.left() + 22.0, rect.center().y), size.y)
        };

        if busy {
            let (p, icon, height) = pill("Pracuję…", GOLD, 1.0, 0.0, bottom);
            let turn = now as f32 * 5.0;
            let arc = (0..=20).map(|i| {
                let a = turn + i as f32 * 0.22;
                icon + vec2(a.cos(), a.sin()) * 7.0
            });
            p.add(Shape::line(arc.collect(), Stroke::new(2.0, GOLD)));
            bottom -= height + 8.0;
        }
        for toast in self.0.iter().rev() {
            let age = now - toast.born.unwrap_or(now);
            let left = toast.life() - age;
            let alpha = (age / 0.2).min(left / 0.35).clamp(0.0, 1.0) as f32;
            let slide = (1.0 - fx::ease(age as f32 / 0.3)) * 18.0;
            let color = if toast.warn { WARN } else { OK };
            let (p, icon, height) = pill(&toast.text, color, alpha, slide, bottom);
            p.circle_filled(icon, 9.0, color.gamma_multiply(0.18));
            let stroke = Stroke::new(1.8, color);
            if toast.warn {
                p.line_segment([icon + vec2(0.0, -4.5), icon + vec2(0.0, 1.0)], stroke);
                p.circle_filled(icon + vec2(0.0, 4.0), 1.2, color);
            } else {
                p.add(Shape::line(vec![icon + vec2(-4.0, 0.0), icon + vec2(-1.2, 3.0), icon + vec2(4.2, -3.2)], stroke));
            }
            bottom -= height + 8.0;
            if age < 0.35 || left < 0.4 {
                moving = true;
            } else {
                next = Some(next.map_or(left - 0.35, |n: f64| n.min(left - 0.35)));
            }
        }
        if moving {
            ctx.request_repaint();
        } else if let Some(wait) = next {
            ctx.request_repaint_after(Duration::from_secs_f64(wait.max(0.0)));
        }
    }
}
