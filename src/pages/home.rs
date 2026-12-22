//! Ekran startowy: co się teraz dzieje z komputerem i skróty do najczęstszych rzeczy.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Mesh, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::live::{self, NetResult, Sample};
use crate::theme::*;
use crate::tweaks::TWEAKS;
use crate::{App, Page, fx, pages, picture, system};

const SERVERS: [(&str, [u8; 4]); 2] = [("Cloudflare", [1, 1, 1, 1]), ("Google", [8, 8, 8, 8])];

#[derive(Default)]
pub struct State {
    net: Vec<(&'static str, NetResult)>,
    testing: Option<Receiver<Vec<(&'static str, NetResult)>>>,
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let today = fx::today();
    if app.festive {
        ui.add_space(8.0);
        fx::lit_title(ui, "Wesołych Świąt");
        let mut line = today.greeting().to_string();
        if let Some(countdown) = today.countdown() {
            line = format!("{line} · {countdown}");
        }
        label(ui, &line, font(14.0), MUTED);
        ui.add_space(10.0);
    } else {
        heading(ui, today.greeting(), "Co się teraz dzieje z twoim komputerem.");
    }

    gauges(app, ui);
    ui.add_space(4.0);
    shortcuts(app, ui);
    recent(app, ui);
    network(app, ui);
    // wskaźniki żyją także bez ruszania myszką
    if !fx::minimized(ui.ctx()) {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
}

fn gauges(app: &App, ui: &mut Ui) {
    let mut history = app.monitor.history();
    // wskaźniki pokazują tylko ostatnią minutę
    history.drain(..history.len().saturating_sub(60));
    let now = history.last().copied().unwrap_or_default();
    let series = |pick: fn(&Sample) -> Option<f32>| history.iter().filter_map(pick).collect::<Vec<f32>>();
    let dash = || "—".to_string();
    let load = |v: f32| if v > 0.85 { WARN } else { GOLD };
    let percent = |v: Option<u32>| v.map_or_else(dash, |v| format!("{v}%"));
    let fraction = |v: Option<u32>| v.map_or(0.0, |v| v as f32 / 100.0);
    let gigabytes = |bytes: u64| bytes as f64 / 1_073_741_824.0;
    let ram = if now.ram_total > 0 { now.ram_used as f32 / now.ram_total as f32 } else { 0.0 };
    let ping = now.ping.map_or(0.0, |p| (p as f32 / 100.0).min(1.0));
    let ping_color = match now.ping {
        Some(p) if p < 40 => OK,
        Some(p) if p < 80 => GOLD,
        _ => WARN,
    };

    let gap = 12.0;
    let width = (ui.available_width() - 3.0 * gap) / 4.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let cores = app.pc.as_ref().map_or_else(String::new, |p| format!("{} wątków", p.threads));
        gauge(ui, width, "Procesor", percent(now.cpu), cores, fraction(now.cpu), load(fraction(now.cpu)), &series(|s| s.cpu.map(|v| v as f32 / 100.0)));
        let mut card_name = app.pc.as_ref().map_or_else(String::new, |p| p.gpu_short());
        if let Some(second) = now.gpu2 {
            card_name += &format!(" · druga {second}%");
        }
        gauge(ui, width, "Karta graficzna", percent(now.gpu), card_name, fraction(now.gpu), load(fraction(now.gpu)), &series(|s| s.gpu.map(|v| v as f32 / 100.0)));
        let used = if now.ram_total > 0 { format!("{:.1}", gigabytes(now.ram_used)).replace('.', ",") } else { dash() };
        let total = if now.ram_total > 0 { format!("GB z {:.0} GB", gigabytes(now.ram_total)) } else { String::new() };
        gauge(ui, width, "Pamięć RAM", used, total, ram, load(ram), &series(|s| (s.ram_total > 0).then(|| s.ram_used as f32 / s.ram_total as f32)));
        let value = now.ping.map_or_else(dash, |p| p.to_string());
        gauge(ui, width, "Ping", value, "ms do 1.1.1.1".into(), ping, ping_color, &series(|s| s.ping.map(|p| (p as f32 / 100.0).min(1.0))));
    });
}

/// Kafelek z pierścieniem, wartością w środku i wykresem z ostatniej minuty.
#[allow(clippy::too_many_arguments)]
fn gauge(ui: &mut Ui, width: f32, name: &str, value: String, detail: String, fraction: f32, color: Color32, series: &[f32]) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 178.0), Sense::hover());
    let t = ui.ctx().animate_bool(response.id, response.hovered());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let round = CornerRadius::same(16);
    p.rect(rect, round, CARD.lerp_to_gamma(CARD_HOVER, t), Stroke::new(1.0, LINE), StrokeKind::Inside);
    centered_text(&p, pos2(rect.center().x, rect.top() + 20.0), name, bold(13.0), MUTED);

    let center = pos2(rect.center().x, rect.top() + 76.0);
    let radius = 38.0;
    let shown = ui.ctx().animate_value_with_time(response.id.with("v"), fraction.clamp(0.0, 1.0), 0.6);
    // pierścień otwarty u dołu
    let (start, sweep) = (std::f32::consts::PI * 0.75, std::f32::consts::PI * 1.5);
    let arc = |part: f32| -> Vec<egui::Pos2> {
        (0..=48).map(|i| start + sweep * part * i as f32 / 48.0).map(|a| center + vec2(a.cos(), a.sin()) * radius).collect()
    };
    p.add(Shape::line(arc(1.0), Stroke::new(6.0, LINE)));
    if shown > 0.005 {
        let points = arc(shown);
        for end in [points[0], points[points.len() - 1]] {
            p.circle_filled(end, 3.0, color);
        }
        p.circle_filled(points[points.len() - 1], 7.0, color.gamma_multiply(0.2));
        p.add(Shape::line(points, Stroke::new(6.0, color)));
    }
    centered_text(&p, center - vec2(0.0, 2.0), &value, light(27.0), TEXT);
    let mut job = egui::text::LayoutJob::simple_singleline(detail, font(11.5), MUTED);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 20.0);
    let galley = p.layout_job(job);
    p.galley(pos2(rect.center().x - galley.size().x / 2.0, center.y + 30.0), galley, MUTED);

    // wykres z ostatniej minuty
    let area = egui::Rect::from_min_max(pos2(rect.left() + 14.0, rect.bottom() - 38.0), pos2(rect.right() - 14.0, rect.bottom() - 10.0));
    p.line_segment([area.left_bottom(), area.right_bottom()], Stroke::new(1.0, LINE));
    if series.len() < 2 {
        return;
    }
    let step = area.width() / 59.0;
    let first = area.right() - step * (series.len() - 1) as f32;
    let line: Vec<egui::Pos2> =
        series.iter().enumerate().map(|(i, v)| pos2(first + step * i as f32, area.bottom() - v.clamp(0.0, 1.0) * area.height())).collect();
    let mut fill = Mesh::default();
    for (i, point) in line.iter().enumerate() {
        fill.colored_vertex(*point, color.gamma_multiply(0.22));
        fill.colored_vertex(pos2(point.x, area.bottom()), Color32::TRANSPARENT);
        if i > 0 {
            let n = i as u32 * 2;
            fill.add_triangle(n - 2, n - 1, n);
            fill.add_triangle(n - 1, n, n + 1);
        }
    }
    p.add(fill);
    p.add(Shape::line(line, Stroke::new(1.4, color)));
}

fn bar(ui: &mut Ui, fraction: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let shown = ui.ctx().animate_value_with_time(response.id, fraction, 0.6);
    ui.painter().rect_filled(rect, CornerRadius::same(3), LINE);
    let done = egui::Rect::from_min_size(rect.min, vec2(rect.width() * shown, rect.height()));
    ui.painter().rect_filled(done, CornerRadius::same(3), GOLD);
}

/// Dwie karty: tweaki oraz nakładka z profilami obrazu.
fn shortcuts(app: &mut App, ui: &mut Ui) {
    let gap = 12.0;
    let width = (ui.available_width() - gap) / 2.0;
    let waiting = app.pc.as_ref().map_or(0, |pc| {
        crate::hardware::recommend(pc).tweaks.iter().filter(|t| !app.tweaks.is_on(t.0) && !app.tweaks.is_missing(t.0)).count()
    });
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.vertical(|ui| {
            ui.set_width(width);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(146.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                label(ui, "Tweaki", bold(15.0), TEXT);
                if app.tweaks.loaded() {
                    let on = app.tweaks.count_on();
                    ui.horizontal(|ui| {
                        label(ui, &on.to_string(), light(34.0), GOLD_LIGHT);
                        label(ui, &format!("z {} włączonych", TWEAKS.len()), font(13.0), MUTED);
                    });
                    bar(ui, on as f32 / TWEAKS.len() as f32);
                } else {
                    label(ui, "Czytam ustawienia…", font(13.0), MUTED);
                }
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    if waiting > 0 && gold_button(ui, &format!("Zalecane dla ciebie ({waiting})")).clicked() {
                        app.go(Page::Pc);
                    }
                    if ghost_button(ui, "Przejrzyj wszystkie").clicked() {
                        app.go(Page::Tweaks);
                    }
                });
            });
        });
        ui.vertical(|ui| {
            ui.set_width(width);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_min_height(146.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal(|ui| {
                    label(ui, "Nakładka w grze", bold(15.0), TEXT);
                    if app.overlay.running {
                        badge(ui, "Działa", OK);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut on = app.overlay.running;
                        if toggle(ui, &mut on).changed() {
                            app.set_overlay(on);
                        }
                    });
                });
                label(ui, "Kolory ekranu", font(12.5), MUTED);
                let names: Vec<&str> = picture::PRESETS.iter().map(|p| p.0).collect();
                let mut current = app.picture.preset_index().unwrap_or(usize::MAX);
                if segmented(ui, "home-picture", &names, &mut current) {
                    app.picture.preset(current);
                    app.apply_picture();
                }
                let needs_overlay = app.picture.extra > 1.001 || (app.picture.only_games && app.picture.active);
                if needs_overlay && !app.overlay.running {
                    label(ui, "Żeby te kolory zadziałały w pełni, włącz nakładkę.", font(12.0), WARN);
                }
            });
        });
    });
}

/// Cztery ostatnio grane gry ze Steama; kliknięcie uruchamia.
fn recent(app: &mut App, ui: &mut Ui) {
    let mut played: Vec<usize> = (0..app.games.len()).filter(|&i| app.games[i].played > 0 && app.games[i].launch.is_some()).collect();
    played.sort_by_key(|&i| std::cmp::Reverse(app.games[i].played));
    played.truncate(4);
    if played.is_empty() {
        return;
    }
    ui.add_space(10.0);
    label(ui, "Ostatnio grane", light(24.0), TEXT);
    let gap = 12.0;
    let width = (ui.available_width() - 3.0 * gap) / 4.0;
    let mut start = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for i in played {
            let game = &app.games[i];
            let texture = pages::library::texture(ui, &mut app.library, game);
            if pages::library::tile(ui, game, texture, width, 1.0, "Graj").clicked() {
                start = game.launch.clone().map(|url| (url, game.name.clone()));
            }
        }
    });
    if let Some((url, name)) = start {
        system::open(&url);
        app.toasts.ok(format!("Uruchamiam: {name}"));
    }
}

fn verdict(results: &[(&str, NetResult)]) -> (&'static str, Color32) {
    let worst = |pick: fn(&NetResult) -> f32| results.iter().map(|r| pick(&r.1)).fold(0.0, f32::max);
    if results.iter().any(|r| r.1.received == 0) {
        ("Brak odpowiedzi. Sprawdź, czy masz internet (albo czy zapora nie blokuje pingów).", WARN)
    } else if worst(|r| r.loss()) > 0.0 {
        ("Łącze gubi pakiety. Spróbuj kabla zamiast Wi-Fi i wyłącz pobieranie w tle.", WARN)
    } else if worst(|r| r.jitter) > 12.0 {
        ("Ping skacze. Zwykle to Wi-Fi albo ktoś w domu coś pobiera.", WARN)
    } else if worst(|r| r.average) > 60.0 {
        ("Łącze jest stabilne, ale ping wysoki.", GOLD)
    } else {
        ("Łącze wygląda bardzo dobrze.", OK)
    }
}

fn network(app: &mut App, ui: &mut Ui) {
    let state = &mut app.home;
    if let Some(results) = state.testing.as_ref().and_then(|rx| rx.try_recv().ok()) {
        state.net = results;
        state.testing = None;
    }
    ui.add_space(10.0);
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                label(ui, "Test łącza", bold(15.0), TEXT);
                label(ui, "20 pingów do Cloudflare i Google. To nie serwer gry, ale pokazuje, czy łącze jest stabilne.", font(12.5), MUTED);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if state.testing.is_some() {
                    ui.spinner();
                } else if ghost_button(ui, "Sprawdź łącze").clicked() {
                    let (tx, rx) = channel();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(SERVERS.iter().map(|(name, ip)| (*name, live::net_test(*ip))).collect());
                        ctx.request_repaint();
                    });
                    state.testing = Some(rx);
                }
            });
        });
        if state.net.is_empty() {
            return;
        }
        ui.add_space(4.0);
        for (name, r) in &state.net {
            ui.horizontal(|ui| {
                label(ui, name, bold(13.5), TEXT);
                let text = if r.received == 0 {
                    "brak odpowiedzi".to_string()
                } else {
                    format!("średnio {:.0} ms · skoki {:.0} ms · najgorzej {} ms · zgubione {:.0}%", r.average, r.jitter, r.worst, r.loss())
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    label(ui, &text, font(13.0), MUTED);
                });
            });
            hairline(ui);
        }
        let (text, color) = verdict(&state.net);
        label(ui, text, bold(13.5), color);
    });
}
