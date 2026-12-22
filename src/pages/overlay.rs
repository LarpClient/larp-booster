//! Konfigurator nakładki w grze z podglądem na żywo.

use std::collections::VecDeque;
use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, Galley, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};

use crate::App;
use crate::store;
use crate::theme::*;

const FILE: &str = "overlay.json";

pub const NAMES: [&str; 10] = ["FPS", "CPU", "GPU", "RAM", "PING", "GODZ.", "1% LOW", "TEMP", "VRAM", "MOC"];

/// Kolejność na ekranie (numery w `NAMES`); nowe odczyty stoją obok tych, do których pasują.
pub const ORDER: [usize; 10] = [0, 6, 1, 2, 7, 8, 9, 3, 4, 5];

/// Nazwy przełączników, w tej samej kolejności co `ORDER`.
const SWITCHES: [&str; 10] =
    ["Licznik FPS", "1% low (płynność)", "Procesor", "Karta graficzna", "Temperatura karty", "Pamięć karty (VRAM)", "Pobór mocy karty", "Pamięć RAM", "Ping", "Zegar"];

pub const TEMPERATURE: usize = 7;

pub const GRAPHS: [&str; 5] = ["Brak", "FPS", "GPU", "CPU", "Temp."];

const SHAPES: [&str; 4] = ["Krzyżyk", "Kropka", "Kółko", "Krzyż + kropka"];

/// Odcinki (od, do) i kropka, w punktach dla rozmiaru 1.
impl State {
    pub fn arms(&self) -> Option<(f32, f32)> {
        matches!(self.shape, 0 | 3).then_some((4.0 * self.size, 11.0 * self.size))
    }

    pub fn dot(&self) -> Option<f32> {
        matches!(self.shape, 1 | 3).then_some(if self.shape == 1 { 3.0 * self.size } else { 1.5 * self.size })
    }

    pub fn ring(&self) -> Option<f32> {
        (self.shape == 2).then_some(8.0 * self.size)
    }
}

const COLORS: [(&str, Color32); 5] = [
    ("Złoty", GOLD_LIGHT),
    ("Biały", Color32::WHITE),
    ("Zielony", Color32::from_rgb(120, 255, 140)),
    ("Błękitny", Color32::from_rgb(110, 210, 255)),
    ("Różowy", Color32::from_rgb(255, 130, 200)),
];

const CORNERS: [&str; 4] = ["Lewy górny", "Prawy górny", "Lewy dolny", "Prawy dolny"];

#[derive(Clone, PartialEq)]
pub struct State {
    pub items: [bool; 10],
    /// wykres pod odczytami: numer w `GRAPHS`
    pub graph: usize,
    /// czerwona temperatura, gdy karta się grzeje (pokazuje się sama)
    pub alarm: bool,
    corner: usize,
    pub column: bool,
    pub scale: f32,
    pub opacity: f32,
    color: usize,
    pub crosshair: bool,
    /// kształt: krzyżyk, kropka, kółko, krzyżyk z kropką
    pub shape: usize,
    pub size: f32,
    /// czy nakładka w grze ma teraz działać
    pub running: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            items: [true, true, true, false, true, false, false, false, false, false],
            graph: 0,
            alarm: true,
            corner: 0,
            column: false,
            scale: 1.0,
            opacity: 0.7,
            color: 0,
            crosshair: true,
            shape: 0,
            size: 1.0,
            running: false,
        }
    }
}

impl State {
    /// Czy potrzebny jest licznik klatek (proces administratora).
    pub fn needs_frames(&self) -> bool {
        self.items[0] || self.items[6] || self.graph == 1
    }

    /// Co pokazać: wybrane odczyty, a przy alarmie także temperaturę.
    pub fn shown(&self, hot: bool) -> impl Iterator<Item = usize> + '_ {
        ORDER.into_iter().filter(move |&i| self.items[i] || (i == TEMPERATURE && hot && self.alarm))
    }

    pub fn load() -> State {
        State::try_load().unwrap_or_default()
    }

    /// `None`, gdy pliku nie ma albo nie da się go przeczytać: nakładka zostaje wtedy przy tym, co miała.
    pub fn try_load() -> Option<State> {
        let mut s = State::default();
        let json = store::read(FILE)?;
        for (i, item) in s.items.iter_mut().enumerate() {
            *item = json["items"][i].as_bool().unwrap_or(*item);
        }
        let number = |name: &str, default: f64| json[name].as_f64().unwrap_or(default);
        s.corner = (number("corner", 0.0) as usize).min(3);
        s.color = (number("color", 0.0) as usize).min(COLORS.len() - 1);
        s.scale = (number("scale", 1.0) as f32).clamp(0.7, 1.6);
        s.opacity = (number("opacity", 0.7) as f32).clamp(0.0, 1.0);
        s.column = json["column"].as_bool().unwrap_or(s.column);
        s.crosshair = json["crosshair"].as_bool().unwrap_or(s.crosshair);
        s.shape = (number("shape", 0.0) as usize).min(SHAPES.len() - 1);
        s.size = (number("size", 1.0) as f32).clamp(0.5, 2.5);
        s.running = json["running"].as_bool().unwrap_or(false);
        s.graph = (number("graph", 0.0) as usize).min(GRAPHS.len() - 1);
        s.alarm = json["alarm"].as_bool().unwrap_or(s.alarm);
        Some(s)
    }

    pub fn save(&self) {
        let json = serde_json::json!({
            "items": self.items, "corner": self.corner, "column": self.column, "scale": self.scale,
            "opacity": self.opacity, "color": self.color, "crosshair": self.crosshair, "running": self.running,
            "shape": self.shape, "size": self.size, "graph": self.graph, "alarm": self.alarm,
        });
        store::write(FILE, &json.to_string());
    }

    pub fn ink(&self) -> Color32 {
        COLORS[self.color].1
    }

    pub fn top(&self) -> bool {
        self.corner < 2
    }

    pub fn left(&self) -> bool {
        self.corner % 2 == 0
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Overlay", "Ustaw nakładkę i włącz ją nad grą. Zmiany widać od razu.");
    let before = app.overlay.clone();
    let mut start = false;
    let state = &mut app.overlay;

    ui.horizontal(|ui| {
        if state.running {
            if ghost_button(ui, "Wyłącz overlay").clicked() {
                state.running = false;
            }
            badge(ui, "Działa", OK);
            if state.needs_frames() {
                if crate::live::fps_helper_running() {
                    badge(ui, "FPS liczy", OK);
                } else {
                    badge(ui, "FPS nie liczy", WARN);
                    if gold_button(ui, "Uruchom licznik FPS").clicked() {
                        crate::live::start_fps_helper();
                    }
                }
                // status zmienia się poza aplikacją (okienko administratora)
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
        } else if gold_button(ui, "Włącz overlay w grze").clicked() {
            state.running = true;
            start = true;
        }
    });
    label(
        ui,
        "Skrót Ctrl+Shift+O chowa i pokazuje nakładkę. Widać ją w grach w trybie okna bez ramki (i w większości pełnoekranowych). Temperatura i pobór mocy działają na kartach NVIDIA. Ping mierzy drogę do 1.1.1.1, nie do serwera gry.",
        font(12.5),
        MUTED,
    );
    ui.add_space(6.0);
    preview(state, ui);
    ui.add_space(16.0);

    let gap = 40.0;
    let width = (ui.available_width() - gap) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.vertical(|ui| {
            ui.set_width(width);
            for (i, name) in ORDER.into_iter().zip(SWITCHES) {
                row(ui, name, &mut state.items[i]);
            }
            row(ui, "Celownik", &mut state.crosshair);
            row(ui, "Alarm temperatury", &mut state.alarm);
        });
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            label(ui, "Róg ekranu", font(12.5), MUTED);
            segmented(ui, "corner", &CORNERS, &mut state.corner);
            label(ui, "Wykres z ostatniej minuty", font(12.5), MUTED);
            segmented(ui, "graph", &GRAPHS, &mut state.graph);
            label(ui, "Układ", font(12.5), MUTED);
            let mut layout = state.column as usize;
            if segmented(ui, "layout", &["W rzędzie", "W kolumnie"], &mut layout) {
                state.column = layout == 1;
            }
            label(ui, "Kolor", font(12.5), MUTED);
            ui.horizontal(|ui| {
                for (i, (name, color)) in COLORS.iter().enumerate() {
                    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                    ui.painter().circle_filled(rect.center(), 9.0, *color);
                    if state.color == i {
                        ui.painter().circle_stroke(rect.center(), 12.5, Stroke::new(1.5, GOLD));
                    }
                    if response.on_hover_text(*name).clicked() {
                        state.color = i;
                    }
                }
            });
            label(ui, "Celownik", font(12.5), MUTED);
            segmented(ui, "shape", &SHAPES, &mut state.shape);
            ui.spacing_mut().slider_width = width - 130.0;
            ui.add(egui::Slider::new(&mut state.size, 0.5..=2.5).text("Celownik: wielkość").show_value(false));
            ui.add(egui::Slider::new(&mut state.scale, 0.7..=1.6).text("Rozmiar").show_value(false));
            ui.add(egui::Slider::new(&mut state.opacity, 0.0..=1.0).text("Tło").show_value(false));
        });
    });

    if *state != before {
        state.save();
    }
    // licznik potrzebny od teraz przy działającej już nakładce
    if state.running && state.needs_frames() && !before.needs_frames() {
        crate::live::start_fps_helper();
    }
    if start {
        app.set_overlay(true);
    }
}

fn row(ui: &mut Ui, name: &str, on: &mut bool) {
    ui.horizontal(|ui| {
        label(ui, name, font(14.0), TEXT);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            toggle(ui, on);
        });
    });
    hairline(ui);
}

/// Gotowy do narysowania panel z odczytami; wspólny dla podglądu i gry.
pub struct Panel {
    cells: Vec<(Arc<Galley>, Arc<Galley>)>,
    pub size: Vec2,
}

/// Wysokość paska z wykresem w punktach dla rozmiaru 1.
pub const GRAPH_HEIGHT: f32 = 34.0;
pub const GRAPH_WIDTH: f32 = 170.0;

/// Górna granica wykresu dla danego rodzaju.
pub fn graph_top(graph: usize, values: &VecDeque<f32>) -> f32 {
    match graph {
        1 => values.iter().copied().fold(60.0, f32::max) * 1.1,
        _ => 100.0,
    }
}

pub fn panel(p: &egui::Painter, state: &State, values: &[String; 10]) -> Option<Panel> {
    let (ink, k) = (state.ink(), state.scale);
    let cells: Vec<_> = state
        .shown(false)
        .map(|i| {
            let name = p.layout_no_wrap(NAMES[i].to_string(), bold(10.5 * k), ink.gamma_multiply(0.65));
            (name, p.layout_no_wrap(values[i].clone(), bold(15.0 * k), ink))
        })
        .collect();
    if cells.is_empty() && state.graph == 0 {
        return None;
    }
    let widths = cells.iter().map(|(n, v)| n.size().x + 6.0 * k + v.size().x);
    let line = 20.0 * k;
    let mut size = if state.column {
        vec2(widths.fold(0.0, f32::max), line * cells.len() as f32)
    } else {
        vec2(widths.sum::<f32>() + 16.0 * k * cells.len().saturating_sub(1) as f32, line * cells.len().min(1) as f32)
    } + vec2(20.0 * k, 12.0 * k);
    if state.graph > 0 {
        size = vec2(size.x.max(GRAPH_WIDTH * k + 20.0 * k), size.y + GRAPH_HEIGHT * k);
    }
    Some(Panel { cells, size })
}

pub fn draw(p: &egui::Painter, at: Pos2, state: &State, panel: Panel) {
    let (ink, k) = (state.ink(), state.scale);
    let line = 20.0 * k;
    p.rect_filled(Rect::from_min_size(at, panel.size), CornerRadius::same(8), Color32::from_black_alpha((state.opacity * 230.0) as u8));
    let mut cursor = at + vec2(10.0 * k, 6.0 * k);
    for (name, value) in panel.cells {
        let middle = cursor.y + line / 2.0;
        let value_x = cursor.x + name.size().x + 6.0 * k;
        let width = name.size().x + 6.0 * k + value.size().x;
        p.galley(pos2(cursor.x, middle - name.size().y / 2.0), name, ink);
        p.galley(pos2(value_x, middle - value.size().y / 2.0), value, ink);
        if state.column {
            cursor.y += line;
        } else {
            cursor.x += width + 16.0 * k;
        }
    }
}

pub fn crosshair(p: &egui::Painter, c: Pos2, state: &State) {
    let color = state.ink();
    if let Some((from, to)) = state.arms() {
        for d in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
            p.line_segment([c + d * from, c + d * to], Stroke::new(2.0, color));
        }
    }
    if let Some(radius) = state.dot() {
        p.circle_filled(c, radius, color);
    }
    if let Some(radius) = state.ring() {
        p.circle_stroke(c, radius, Stroke::new(2.0, color));
    }
}

/// Udawany ekran gry: niebo, góry i nakładka na wierzchu.
fn preview(state: &State, ui: &mut Ui) {
    let width = ui.available_width();
    let height = (width * 9.0 / 16.0).min(340.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, CornerRadius::same(16), Color32::from_rgb(14, 15, 20));
    let at = |x: f32, y: f32| pos2(rect.left() + x * rect.width(), rect.top() + y * rect.height());
    p.circle_filled(at(0.72, 0.34), height * 0.09, Color32::from_rgb(212, 175, 96));
    for (color, points) in [
        (Color32::from_rgb(23, 23, 29), [(0.0, 0.72), (0.22, 0.38), (0.5, 0.72)]),
        (Color32::from_rgb(20, 20, 25), [(0.3, 0.74), (0.6, 0.45), (0.95, 0.74)]),
        (Color32::from_rgb(17, 17, 22), [(0.68, 0.74), (0.88, 0.52), (1.08, 0.74)]),
    ] {
        p.add(egui::Shape::convex_polygon(points.map(|(x, y)| at(x, y)).to_vec(), color, Stroke::NONE));
    }
    p.rect_filled(Rect::from_min_max(at(0.0, 0.72), rect.max), CornerRadius { nw: 0, ne: 0, sw: 16, se: 16 }, Color32::from_rgb(12, 12, 14));

    if state.crosshair {
        crosshair(&p, rect.center(), state);
    }
    // przykładowe wartości; prawdziwe pokazuje nakładka w grze
    let sample = ["144", "38%", "71%", "9,4 GB", "24 ms", "21:37", "102", "64°C", "4,2 GB", "128 W"].map(String::from);
    if let Some(panel) = panel(&p, state, &sample) {
        let size = panel.size;
        let x = if state.left() { rect.left() + 14.0 } else { rect.right() - 14.0 - size.x };
        let y = if state.top() { rect.top() + 14.0 } else { rect.bottom() - 14.0 - size.y };
        draw(&p, pos2(x, y), state, panel);
        if state.graph > 0 {
            let k = state.scale;
            let area = Rect::from_min_max(pos2(x + 10.0 * k, y + size.y - GRAPH_HEIGHT * k), pos2(x + size.x - 10.0 * k, y + size.y - 6.0 * k));
            let points: Vec<Pos2> = (0..60)
                .map(|i| {
                    let value = 0.55 + 0.2 * (i as f32 / 5.0).sin() + 0.08 * (i as f32 / 1.7).sin();
                    pos2(area.left() + area.width() * i as f32 / 59.0, area.bottom() - value * area.height())
                })
                .collect();
            p.add(egui::Shape::line(points, Stroke::new(1.5, state.ink())));
        }
    }
}
