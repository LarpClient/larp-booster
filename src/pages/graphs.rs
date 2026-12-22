//! Wykresy na żywo i nagranie z grania z wnioskami, co ogranicza FPS.

use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Mesh, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::live::{self, HISTORY, Report, Sample};
use crate::theme::*;
use crate::{App, fx};

#[derive(Default)]
pub struct State {
    report: Option<Report>,
    /// nagranie było za krótkie, żeby coś z niego wyczytać
    too_short: bool,
}

struct Chart {
    name: &'static str,
    unit: &'static str,
    color: Color32,
    /// górna granica wykresu; rośnie, gdy wartości ją przekraczają
    top: f32,
    values: Vec<Option<f32>>,
}

fn charts(history: &[Sample]) -> Vec<Chart> {
    let series = |pick: &dyn Fn(&Sample) -> Option<f32>| history.iter().map(pick).collect::<Vec<_>>();
    let gigabytes = |bytes: u64| (bytes > 0).then(|| bytes as f32 / 1_073_741_824.0);
    let total = |pick: fn(&Sample) -> u64| history.last().and_then(|s| gigabytes(pick(s)));
    let number = |v: Option<u32>| v.map(|v| v as f32);
    let blue = Color32::from_rgb(112, 172, 255);
    let red = Color32::from_rgb(236, 110, 96);
    let mut charts = vec![
        Chart { name: "Procesor", unit: "%", color: GOLD, top: 100.0, values: series(&|s| number(s.cpu)) },
        Chart { name: "Karta graficzna", unit: "%", color: OK, top: 100.0, values: series(&|s| number(s.gpu)) },
        Chart { name: "Najbardziej zajęty wątek", unit: "%", color: GOLD_LIGHT, top: 100.0, values: series(&|s| number(s.thread)) },
        Chart { name: "Temperatura karty", unit: "°C", color: red, top: 100.0, values: series(&|s| number(s.temperature)) },
        Chart { name: "Taktowanie procesora", unit: " MHz", color: blue, top: 5000.0, values: series(&|s| number(s.cpu_mhz)) },
        Chart { name: "Pobór mocy karty", unit: " W", color: WARN, top: 100.0, values: series(&|s| number(s.power_w)) },
        Chart { name: "Taktowanie karty", unit: " MHz", color: blue, top: 2000.0, values: series(&|s| number(s.gpu_mhz)) },
        Chart { name: "Wentylator karty", unit: "%", color: MUTED, top: 100.0, values: series(&|s| number(s.fan)) },
        Chart { name: "Pamięć RAM", unit: " GB", color: blue, top: total(|s| s.ram_total).unwrap_or(16.0), values: series(&|s| gigabytes(s.ram_used)) },
        Chart { name: "Pamięć karty (VRAM)", unit: " GB", color: OK, top: total(|s| s.vram_total).unwrap_or(4.0), values: series(&|s| gigabytes(s.vram_used)) },
        Chart { name: "Ping do 1.1.1.1", unit: " ms", color: GOLD, top: 60.0, values: series(&|s| number(s.ping)) },
    ];
    if history.last().is_some_and(|s| s.gpu2.is_some()) {
        charts.insert(2, Chart { name: "Druga karta", unit: "%", color: OK, top: 100.0, values: series(&|s| number(s.gpu2)) });
        charts.insert(5, Chart { name: "Temperatura drugiej karty", unit: "°C", color: red, top: 100.0, values: series(&|s| number(s.temperature2)) });
    }
    charts
}

fn show_value(value: f32, unit: &str) -> String {
    if unit == " GB" { format!("{value:.1}{unit}").replace('.', ",") } else { format!("{value:.0}{unit}") }
}

fn draw(ui: &mut Ui, width: f32, chart: &Chart) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 156.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect(rect, CornerRadius::same(16), CARD, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let known: Vec<f32> = chart.values.iter().copied().flatten().collect();
    p.text(rect.left_top() + vec2(16.0, 12.0), egui::Align2::LEFT_TOP, chart.name, bold(13.0), MUTED);
    let Some(current) = chart.values.last().copied().flatten() else {
        centered_text(&p, rect.center() + vec2(0.0, 8.0), "Ten komputer tego nie pokazuje", font(12.5), MUTED);
        return;
    };
    let highest = known.iter().copied().fold(0.0, f32::max);
    p.text(rect.right_top() + vec2(-16.0, 9.0), egui::Align2::RIGHT_TOP, show_value(current, chart.unit), light(22.0), TEXT);
    p.text(rect.left_top() + vec2(16.0, 30.0), egui::Align2::LEFT_TOP, format!("najwyżej {}", show_value(highest, chart.unit)), font(11.0), MUTED);

    let area = egui::Rect::from_min_max(rect.left_top() + vec2(14.0, 52.0), rect.right_bottom() - vec2(14.0, 12.0));
    for part in [0.0, 0.5, 1.0] {
        let y = area.bottom() - part * area.height();
        p.line_segment([pos2(area.left(), y), pos2(area.right(), y)], Stroke::new(1.0, LINE));
    }
    let top = chart.top.max(highest * 1.05).max(1.0);
    // na początku minuta, potem oś rozciąga się aż do pełnej historii
    let step = area.width() / (chart.values.len().clamp(60, HISTORY) - 1) as f32;
    let first = area.right() - step * chart.values.len().saturating_sub(1) as f32;
    let at = |i: usize, v: f32| pos2(first + step * i as f32, area.bottom() - (v / top).clamp(0.0, 1.0) * area.height());
    let line: Vec<egui::Pos2> = chart.values.iter().enumerate().filter_map(|(i, v)| v.map(|v| at(i, v))).collect();
    if line.len() > 1 {
        let mut fill = Mesh::default();
        for (i, point) in line.iter().enumerate() {
            fill.colored_vertex(*point, chart.color.gamma_multiply(0.2));
            fill.colored_vertex(pos2(point.x, area.bottom()), Color32::TRANSPARENT);
            if i > 0 {
                let n = i as u32 * 2;
                fill.add_triangle(n - 2, n - 1, n);
                fill.add_triangle(n - 1, n, n + 1);
            }
        }
        p.add(fill);
        p.add(Shape::line(line, Stroke::new(1.4, chart.color)));
    }
    // odczyt pod myszką
    if let Some(pointer) = response.hover_pos().filter(|pos| area.expand(6.0).contains(*pos)) {
        let i = ((pointer.x - first) / step).round().max(0.0) as usize;
        if let Some(Some(value)) = chart.values.get(i) {
            let point = at(i, *value);
            p.line_segment([pos2(point.x, area.top()), pos2(point.x, area.bottom())], Stroke::new(1.0, MUTED));
            p.circle_filled(point, 3.5, chart.color);
            let ago = chart.values.len() - 1 - i;
            response.on_hover_text_at_pointer(format!("{ago} s temu: {}", show_value(*value, chart.unit)));
        }
    }
}

fn minutes(seconds: usize) -> String {
    if seconds < 60 { format!("{seconds} s") } else { format!("{} min {} s", seconds / 60, seconds % 60) }
}

fn recorder(app: &mut App, ui: &mut Ui) {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        label(ui, "Co ogranicza twoje FPS?", bold(15.0), TEXT);
        match app.monitor.recorded() {
            Some(seconds) => {
                label(ui, &format!("Nagrywam: {}. Zminimalizuj aplikację, pograj kilka minut i wróć.", minutes(seconds)), font(13.0), GOLD_LIGHT);
                ui.horizontal(|ui| {
                    if gold_button(ui, "Zakończ i pokaż wnioski").clicked() {
                        let samples = app.monitor.stop();
                        app.graphs.report = live::analyze(&samples);
                        app.graphs.too_short = app.graphs.report.is_none();
                    }
                });
            }
            None => {
                label(ui, "Włącz nagrywanie, zagraj parę minut na pełnym ekranie i wróć. Powiem, czy hamuje karta, procesor, czy coś innego.", font(12.5), MUTED);
                ui.horizontal(|ui| {
                    if gold_button(ui, "Nagraj granie").clicked() {
                        app.monitor.record();
                        app.graphs.report = None;
                        app.graphs.too_short = false;
                    }
                });
            }
        }
        if app.graphs.too_short {
            label(ui, "Za krótko. Nagraj przynajmniej kilkanaście sekund.", font(13.0), WARN);
        }
        let Some(report) = &app.graphs.report else { return };
        ui.add_space(2.0);
        hairline(ui);
        label(ui, report.verdict, light(22.0), GOLD_LIGHT);
        let heat = report.hottest.map_or_else(String::new, |t| format!(", karta do {t}°C"));
        label(
            ui,
            &format!("Średnio: karta {}%, procesor {}%, najbardziej zajęty wątek {}%{heat}.", report.gpu, report.cpu, report.thread),
            font(13.0),
            TEXT,
        );
        for advice in &report.advice {
            label(ui, &format!("•  {advice}"), font(13.0), TEXT);
        }
        let note = if report.in_game >= 30 {
            format!("Nagrane {}, z czego {} w grze na pełnym ekranie.", minutes(report.seconds), minutes(report.in_game))
        } else {
            format!("Nagrane {}. Gra na pełnym ekranie była za krótko, więc liczę całość: traktuj to z przymrużeniem oka.", minutes(report.seconds))
        };
        label(ui, &note, font(12.0), MUTED);
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Wykresy", "Co robi komputer, sekunda po sekundzie, do 5 minut wstecz. Najedź na wykres, żeby odczytać wartość.");
    recorder(app, ui);
    ui.add_space(6.0);
    let history = app.monitor.history();
    let gap = 12.0;
    let width = (ui.available_width() - gap) / 2.0;
    for row in charts(&history).chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for chart in row {
                draw(ui, width, chart);
            }
        });
        ui.add_space(2.0);
    }
    label(
        ui,
        "Temperatura i pobór mocy są z kart NVIDIA. Temperatury procesora Windows nie udostępnia bez dodatkowego sterownika, więc jej nie zmyślam.",
        font(12.0),
        MUTED,
    );
    if !fx::minimized(ui.ctx()) {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
}
