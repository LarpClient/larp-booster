//! Świąteczny wystrój: śnieg, lampki, choinka i ciepła poświata. Wszystko to sama grafika
//! i rusza się tylko, gdy okno jest aktywne, żeby nie zabierać mocy grze.

use std::f32::consts::{PI, TAU};

use eframe::egui::{self, Color32, CornerRadius, Id, LayerId, Mesh, Order, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::store;
use crate::theme::{GOLD, GOLD_LIGHT, light};

const BULBS: [Color32; 4] =
    [Color32::from_rgb(255, 201, 92), Color32::from_rgb(236, 88, 84), Color32::from_rgb(106, 204, 128), Color32::from_rgb(112, 172, 255)];
const WIRE: Color32 = Color32::from_rgb(52, 92, 62);

pub struct Today {
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
}

pub fn today() -> Today {
    let t = unsafe { GetLocalTime() };
    Today { year: t.wYear, month: t.wMonth, day: t.wDay, hour: t.wHour }
}

impl Today {
    pub fn year(&self) -> u32 {
        u32::from(self.year)
    }

    pub fn month(&self) -> u32 {
        u32::from(self.month)
    }

    pub fn date(&self) -> String {
        format!("{:02}.{:02}.{}", self.day, self.month, self.year)
    }

    /// Od grudnia do Trzech Króli wystrój jest domyślnie włączony.
    pub fn season(&self) -> bool {
        self.month == 12 || (self.month == 1 && self.day <= 6)
    }

    pub fn greeting(&self) -> &'static str {
        match self.hour {
            5..=17 => "Dzień dobry",
            18..=22 => "Dobry wieczór",
            _ => "Nocne granie",
        }
    }

    pub fn countdown(&self) -> Option<String> {
        let text = match (self.month, self.day) {
            (12, d) if d < 23 => return Some(format!("do Wigilii {} dni", 24 - d)),
            (12, 23) => "Wigilia już jutro",
            (12, 24) => "dziś Wigilia",
            (12, 25 | 26) => "miłych świąt",
            (12, _) => "zaraz Nowy Rok",
            (1, 1) => "szczęśliwego Nowego Roku",
            _ => return None,
        };
        Some(text.into())
    }
}

/// Powtarzalna „losowa” liczba 0..1, dzięki której płatki nie potrzebują stanu.
fn noise(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B1) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x % 10_000) as f32 / 10_000.0
}

pub fn snow(ctx: &egui::Context) {
    let time = ctx.input(|i| i.time);
    let rect = ctx.content_rect();
    let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("snow")));
    for i in 0..90 {
        // im bliżej, tym większy, jaśniejszy i szybszy
        let near = noise(i, 1) * noise(i, 6).sqrt();
        let fall = (f64::from(noise(i, 4) * rect.height()) + time * f64::from(14.0 + near * 30.0))
            .rem_euclid(f64::from(rect.height() + 10.0)) as f32;
        let sway = ((time as f32) * (0.3 + noise(i, 2) * 0.6) + noise(i, 3) * TAU).sin() * (5.0 + 16.0 * near);
        let at = pos2(rect.left() + noise(i, 5) * rect.width() + sway, rect.top() + fall - 5.0);
        let radius = 0.8 + near * 1.8;
        if near > 0.6 {
            p.circle_filled(at, radius * 2.2, Color32::from_white_alpha(10));
        }
        p.circle_filled(at, radius, Color32::from_white_alpha(30 + (near * 80.0) as u8));
    }
}

fn bulb(p: &Painter, at: Pos2, i: usize, time: f64) {
    let color = BULBS[i % BULBS.len()];
    // łagodne migotanie, bez błyskania
    let glow = 0.65 + 0.35 * ((time as f32) * 1.6 + i as f32 * 1.9).sin();
    p.circle_filled(at, 8.0, color.gamma_multiply(0.07 * glow));
    p.circle_filled(at, 5.0, color.gamma_multiply(0.18 * glow));
    p.circle_filled(at, 2.8, color.gamma_multiply(0.55 + 0.45 * glow));
    p.circle_filled(at - vec2(0.8, 0.8), 0.8, Color32::from_white_alpha((150.0 * glow) as u8));
}

/// Girlanda pod górnym paskiem.
pub fn garland(p: &Painter, left: f32, right: f32, y: f32, time: f64) {
    let swag = 150.0;
    let height = |x: f32| y + 9.0 * (((x - left) % swag) / swag * PI).sin();
    let points: Vec<Pos2> =
        (0..).map(|i| left + i as f32 * 6.0).take_while(|x| *x <= right).map(|x| pos2(x, height(x))).collect();
    p.add(Shape::line(points, Stroke::new(1.0, WIRE)));
    for (i, x) in (0..).map(|i| left + 18.0 + i as f32 * 37.5).take_while(|x| *x < right).enumerate() {
        p.line_segment([pos2(x, height(x)), pos2(x, height(x) + 3.0)], Stroke::new(2.0, WIRE));
        bulb(p, pos2(x, height(x) + 5.0), i, time);
    }
}

/// Duży napis owinięty sznurem lampek: połowa zwojów idzie za literami, połowa przed.
pub fn lit_title(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.into(), light(44.0), GOLD_LIGHT);
    let size = galley.size() + vec2(28.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let time = ui.ctx().input(|i| i.time);
    let p = ui.painter();
    let (amp, wave) = (galley.size().y / 2.0 + 3.0, 66.0);
    let point = |x: f32| pos2(x, rect.center().y + amp * ((x - rect.left()) / wave * TAU).sin());
    let wire = |front: bool| {
        let mut x = rect.left() + 4.0;
        while x < rect.right() - 4.0 {
            if (((x + 2.0 - rect.left()) / wave * TAU).cos() > 0.0) == front {
                let color = if front { Color32::from_rgb(74, 128, 90) } else { WIRE.gamma_multiply(0.45) };
                p.line_segment([point(x), point(x + 4.0)], Stroke::new(1.3, color));
            }
            x += 4.0;
        }
    };
    wire(false);
    p.galley(rect.center() - galley.size() / 2.0, galley, GOLD_LIGHT);
    wire(true);
    // żarówki na szczytach i dołkach, czyli poza literami
    for (i, x) in (0..).map(|i| rect.left() + wave / 4.0 + i as f32 * wave / 2.0).take_while(|x| *x < rect.right() - 2.0).enumerate() {
        bulb(p, point(x), i + 1, time);
    }
}

/// Czapka Mikołaja na logo.
pub fn santa_hat(p: &Painter, top: Pos2) {
    let red = Color32::from_rgb(208, 52, 52);
    let at = |x: f32, y: f32| top + vec2(x, y);
    p.add(Shape::convex_polygon(vec![at(-7.0, 2.0), at(1.0, -10.0), at(7.0, 2.0)], red, Stroke::NONE));
    p.add(Shape::convex_polygon(vec![at(1.0, -10.0), at(10.0, -5.0), at(3.0, -5.0)], red, Stroke::NONE));
    p.circle_filled(at(10.5, -4.5), 2.6, Color32::WHITE);
    p.rect_filled(Rect::from_center_size(at(0.0, 2.5), vec2(18.0, 4.0)), CornerRadius::same(2), Color32::WHITE);
}

/// Zaspa na dole i mała choinka w rogu (gdy jest na nią miejsce obok treści).
pub fn ground(p: &Painter, rect: Rect, side: f32, time: f64) {
    let mut mesh = Mesh::default();
    let color = Color32::from_white_alpha(14);
    let steps = (rect.width() / 12.0).ceil() as u32;
    for i in 0..=steps {
        let x = rect.left() + (i as f32 * 12.0).min(rect.width());
        let height = 9.0 + 5.0 * (x * 0.013).sin() + 3.0 * (x * 0.041).sin();
        mesh.colored_vertex(pos2(x, rect.bottom() - height), color);
        mesh.colored_vertex(pos2(x, rect.bottom()), color);
        if i > 0 {
            let n = i * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1);
        }
    }
    p.add(mesh);
    if side < 70.0 {
        return;
    }
    let base = pos2(rect.right() - side / 2.0, rect.bottom() - 14.0);
    let at = |x: f32, y: f32| base + vec2(x, y);
    p.rect_filled(Rect::from_center_size(at(0.0, 2.0), vec2(6.0, 9.0)), CornerRadius::same(1), Color32::from_rgb(82, 55, 38));
    for (y, w, h) in [(0.0, 24.0, 24.0), (-14.0, 19.0, 22.0), (-27.0, 14.0, 20.0)] {
        p.add(Shape::convex_polygon(vec![at(-w, y), at(0.0, y - h), at(w, y)], Color32::from_rgb(28, 68, 46), Stroke::NONE));
    }
    for (i, (x, y)) in [(-13.0, -4.0), (9.0, -9.0), (-5.0, -20.0), (7.0, -25.0), (-3.0, -36.0), (16.0, -2.0)].into_iter().enumerate() {
        bulb(p, at(x, y), i, time);
    }
    let star: Vec<Pos2> = (0..10)
        .map(|i| {
            let angle = i as f32 * PI / 5.0 - PI / 2.0;
            let r = if i % 2 == 0 { 7.0 } else { 3.0 };
            at(r * angle.cos(), -51.0 + r * angle.sin())
        })
        .collect();
    p.circle_filled(at(0.0, -51.0), 11.0, GOLD.gamma_multiply(0.15));
    for i in 0..10 {
        p.add(Shape::convex_polygon(vec![at(0.0, -51.0), star[i], star[(i + 1) % 10]], GOLD_LIGHT, Stroke::NONE));
    }
}

/// Ciepła poświata od góry, jak od lampki.
pub fn warm_glow(p: &Painter, rect: Rect) {
    let mut mesh = Mesh::default();
    let top = Color32::from_rgba_unmultiplied(255, 170, 90, 16);
    let height = 300.0;
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_top() + vec2(0.0, height), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_top() + vec2(0.0, height), Color32::TRANSPARENT);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(mesh);
}

/// Płatek śniegu na przycisku włączającym wystrój.
pub fn flake(p: &Painter, c: Pos2, color: Color32) {
    let s = Stroke::new(1.2, color);
    for i in 0..6 {
        let a = i as f32 * PI / 3.0;
        let d = vec2(a.cos(), a.sin());
        p.line_segment([c, c + d * 7.0], s);
        for turn in [-0.8f32, 0.8] {
            let b = a + turn;
            p.line_segment([c + d * 4.0, c + d * 4.0 + vec2(b.cos(), b.sin()) * 2.6], s);
        }
    }
}

pub fn minimized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().minimized.unwrap_or(false))
}

/// Czy okno jest na wierzchu (tylko wtedy animujemy).
pub fn animating(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().focused.unwrap_or(true)) && !minimized(ctx)
}

pub fn load_festive() -> bool {
    store::read("ui.json").and_then(|j| j["festive"].as_bool()).unwrap_or_else(|| today().season())
}

pub fn save_festive(on: bool) {
    store::write("ui.json", &serde_json::json!({ "festive": on }).to_string());
}

/// Łagodne hamowanie animacji (0..1).
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}
