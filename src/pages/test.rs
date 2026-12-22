//! Test komputera: pomiar, przegląd ustawień i przyciski, które od razu naprawiają to, co się da.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, CornerRadius, Sense, Ui, vec2};

use crate::disks;
use crate::bench::{self, Results, Scores};
use crate::system::{self, Change};
use crate::theme::*;
use crate::tweaks::{self, Risk};
use crate::{App, Page, firmware, fx, hardware};

#[derive(Default)]
pub struct State {
    running: Option<Receiver<Message>>,
    step: &'static str,
    results: Option<Results>,
    /// wynik poprzedniego testu, do porównania
    previous: Option<Scores>,
    /// po zmianie odświeżania: (kiedy cofnąć, poprzednie Hz, nowe Hz)
    revert: Option<(f64, u32, u32)>,
    /// uruchom test od razu po otwarciu (do zrzutów okna)
    pub auto: bool,
}

impl State {
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.auto
    }

    /// (najwyższe taktowanie procesora w teście, bazowe), jeśli test już był.
    pub fn clock(&self) -> Option<(u32, u32)> {
        self.results.as_ref().map(|r| (r.scores.peak_mhz, r.scores.base_mhz)).filter(|c| c.0 > 0 && c.1 > 0)
    }
}

enum Message {
    Step(&'static str),
    Done(Results),
}

#[derive(Clone, Copy, PartialEq, PartialOrd, Eq, Ord)]
enum Level {
    Warn,
    Info,
    Ok,
}

#[derive(Clone)]
enum Fix {
    Tweak(&'static str),
    Go(Page),
    Open(&'static str),
    Refresh(u32),
    Drives,
}

struct Finding {
    level: Level,
    title: String,
    detail: String,
    fix: Option<(String, Fix)>,
}

fn finding(level: Level, title: impl Into<String>, detail: impl Into<String>) -> Finding {
    Finding { level, title: title.into(), detail: detail.into(), fix: None }
}

impl Finding {
    fn with(mut self, button: impl Into<String>, fix: Fix) -> Finding {
        self.fix = Some((button.into(), fix));
        self
    }
}

fn driver_page(gpu: &str) -> &'static str {
    let name = gpu.to_uppercase();
    if name.contains("NVIDIA") {
        "https://www.nvidia.com/pl-pl/drivers/"
    } else if name.contains("AMD") || name.contains("RADEON") {
        "https://www.amd.com/pl/support/download/drivers.html"
    } else {
        "https://www.intel.com/content/www/us/en/support/detect.html"
    }
}

fn findings(app: &App, r: &Results) -> Vec<Finding> {
    let mut list = Vec::new();
    let Some(pc) = &app.pc else { return list };
    let on = |id: &str| app.tweaks.is_on(id);

    if pc.hz > 0 && pc.max_hz > pc.hz + 1 {
        list.push(
            finding(Level::Warn, format!("Monitor działa w {} Hz, a potrafi {} Hz", pc.hz, pc.max_hz), "Największy darmowy zysk płynności. Po zmianie masz 15 sekund na potwierdzenie.")
                .with(format!("Ustaw {} Hz", pc.max_hz), Fix::Refresh(pc.max_hz)),
        );
    } else if pc.hz > 0 {
        list.push(finding(Level::Ok, format!("Monitor w pełnym odświeżaniu ({} Hz)", pc.hz), "Nic do zmiany."));
    }

    if let Some(fw) = &app.firmware {
        for setting in firmware::settings(fw, pc, app.bar1_mb) {
            if !matches!(setting.id, "xmp" | "channels" | "rebar" | "secureboot" | "tpm") {
                continue;
            }
            let level = match setting.state {
                firmware::State::Fix => Level::Warn,
                firmware::State::Good => Level::Ok,
                _ => continue,
            };
            let mut item = finding(level, format!("{}: {}", setting.name, setting.status), setting.gain.clone());
            if level == Level::Warn {
                item = item.with("Pokaż, gdzie to jest", Fix::Go(Page::Bios));
            }
            list.push(item);
        }
    }

    let s = &r.scores;
    if s.peak_mhz > 0 && s.base_mhz > 0 {
        let ghz = |mhz: u32| format!("{} GHz", decimal(mhz as f32 / 1000.0));
        if s.peak_mhz * 100 > s.base_mhz * 103 {
            list.push(finding(Level::Ok, format!("Procesor przyspiesza do {}", ghz(s.peak_mhz)), format!("Bazowo ma {}, więc Turbo działa.", ghz(s.base_mhz))));
        } else {
            list.push(
                finding(Level::Warn, "Procesor nie przyspiesza ponad bazowe taktowanie", format!("Pod obciążeniem miał {}. Sprawdź Turbo w BIOS-ie, plan zasilania i temperatury.", ghz(s.peak_mhz)))
                    .with("Zobacz w BIOS", Fix::Go(Page::Bios)),
            );
        }
    }
    if s.single > 0 && pc.cores > 1 {
        let ratio = s.multi as f32 / s.single as f32;
        if ratio >= pc.cores as f32 * 0.7 {
            list.push(finding(Level::Ok, "Wszystkie rdzenie pracują jak trzeba", format!("Razem dają {}× tyle co jeden.", decimal(ratio))));
        } else {
            list.push(
                finding(Level::Warn, "Rdzenie razem dają mniej, niż powinny", format!("{}× jednego przy {} rdzeniach. Zwykle to temperatura albo coś mocno pracuje w tle.", decimal(ratio), pc.cores))
                    .with("Zobacz wykresy", Fix::Go(Page::Graphs)),
            );
        }
    }

    if let Some(t) = r.temperature {
        if t > 65 {
            list.push(
                finding(Level::Warn, format!("Karta ma {t}°C bez obciążenia"), "Na pulpicie powinno być niżej. Kurz, słaby przewiew albo program, który jej używa.")
                    .with("Zobacz wykresy", Fix::Go(Page::Graphs)),
            );
        } else {
            list.push(finding(Level::Ok, format!("Karta chłodna ({t}°C przed testem)"), "Temperatura w spoczynku jest w porządku."));
        }
    }
    if let Some((version, (year, month))) = &r.driver {
        let today = fx::today();
        let months = (today.year() * 12 + today.month()).saturating_sub(year * 12 + month);
        let gpu = pc.gpus.first().map_or("", |g| g.0.as_str());
        if months > 6 {
            list.push(
                finding(Level::Warn, format!("Sterownik karty ma {months} miesięcy"), format!("Wersja {version}. Nowsze poprawiają wydajność w nowych grach."))
                    .with("Strona ze sterownikami", Fix::Open(driver_page(gpu))),
            );
        } else {
            list.push(finding(Level::Ok, format!("Sterownik karty świeży ({version})"), "Nie ma potrzeby nic robić."));
        }
    }

    if pc.disk_total_gb > 0 && pc.disk_free_gb * 10 < pc.disk_total_gb {
        list.push(finding(Level::Warn, format!("Na C: zostało tylko {} GB", pc.disk_free_gb), "Pełny dysk spowalnia Windowsa i aktualizacje.").with("Posprzątaj", Fix::Go(Page::Tools)));
    } else if pc.disk_total_gb > 0 {
        list.push(finding(Level::Ok, format!("Miejsce na dysku jest ({} GB wolne)", pc.disk_free_gb), "Windows ma czym oddychać."));
    }
    if s.read > 0 {
        if s.read < 250 {
            list.push(finding(Level::Warn, format!("Dysk systemowy jest wolny ({} MB/s)", s.read), "To zwykle talerzowy HDD. Przesiadka na SSD to największe przyspieszenie, jakie można kupić."));
        } else {
            let kind = if s.read > 1200 { "szybki dysk NVMe" } else { "dysk SSD" };
            list.push(finding(Level::Ok, format!("Dysk systemowy: {kind}"), format!("Odczyt {} MB/s, zapis {} MB/s.", s.read, s.write)));
        }
    }

    if pc.two_cards() {
        list.push(if pc.sli {
            finding(
                Level::Info,
                "Dwie karty pracują w SLI",
                "Druga karta pomaga tylko w grach, które to obsługują, głównie starszych. NVIDIA od 2021 nie dodaje nowych profili SLI. Jeśli gra przycina albo migają tekstury, wyłącz SLI w Panelu sterowania NVIDIA.",
            )
        } else {
            finding(
                Level::Info,
                "Masz dwie karty, ale SLI jest wyłączone",
                "Włączysz je w Panelu sterowania NVIDIA → „Konfiguracja SLI, Surround, PhysX” (potrzebny mostek SLI). Pomaga tylko w grach, które to obsługują, głównie starszych.",
            )
        });
    }
    if let Some(system) = pc.disks.iter().find(|d| d.has('C')) {
        if system.hdd == Some(true) {
            list.push(finding(Level::Warn, "Windows stoi na dysku HDD", "To najbardziej spowalnia cały komputer. Przesiadka na SSD to największe przyspieszenie, jakie można kupić."));
        }
        if system.striped() {
            list.push(finding(Level::Info, "Dysk C: to RAID 0", "Jest szybki, ale awaria jednego z dysków kasuje wszystko. Ważne pliki trzymaj też gdzie indziej."));
        }
    }
    let spinning: Vec<String> = pc.disks.iter().filter(|d| d.hdd == Some(true) && !d.has('C')).map(|d| d.letters()).filter(|l| !l.is_empty()).collect();
    if !spinning.is_empty() {
        let slow: Vec<&str> = app.games.iter().filter(|g| disks::of(&pc.disks, &g.path).is_some_and(|d| d.hdd == Some(true))).map(|g| g.name.as_str()).collect();
        let detail = if slow.is_empty() {
            "Dobry na filmy i kopie. Gry trzymaj na SSD, bo z HDD długo się ładują. Co jakiś czas warto go zoptymalizować.".to_string()
        } else {
            let more = if slow.len() > 3 { format!(" i {} więcej", slow.len() - 3) } else { String::new() };
            format!("Leżą na nim gry: {}{more}. Przeniesienie na SSD skróci ładowanie (Steam: Właściwości → Zainstalowane pliki → Przenieś).", slow[..slow.len().min(3)].join(", "))
        };
        let level = if slow.is_empty() { Level::Info } else { Level::Warn };
        list.push(finding(level, format!("Masz dysk HDD ({})", spinning.join(", ")), detail).with("Optymalizuj dyski", Fix::Drives));
    }

    let net = r.net;
    if net.received == 0 {
        list.push(finding(Level::Info, "Sieć nie odpowiada na ping", "Brak internetu albo zapora blokuje pingi."));
    } else if net.loss() > 0.0 || net.jitter > 12.0 {
        list.push(finding(Level::Warn, "Łącze jest niestabilne", format!("Ping {:.0} ms, skoki {:.0} ms, zgubione {:.0}%. Kabel zamiast Wi-Fi zwykle pomaga.", net.average, net.jitter, net.loss())));
    } else {
        list.push(finding(Level::Ok, format!("Łącze stabilne ({:.0} ms)", net.average), "Bez zgubionych pakietów."));
    }

    if !on("game_mode") {
        list.push(finding(Level::Warn, "Tryb gry jest wyłączony", "Windows nie daje grze pierwszeństwa.").with("Włącz", Fix::Tweak("game_mode")));
    } else {
        list.push(finding(Level::Ok, "Tryb gry włączony", "Windows daje grze pierwszeństwo."));
    }
    for (id, title, detail) in [
        ("capture_off", "Xbox nagrywa w tle", "Zabiera trochę karty i dysku. Wyłącz, jeśli nie korzystasz z klipów."),
        ("mouse_accel", "Przyspieszenie myszy jest włączone", "Utrudnia celowanie: ten sam ruch ręką daje różny ruch kursora."),
    ] {
        if !on(id) {
            list.push(finding(Level::Info, title, detail).with("Wyłącz", Fix::Tweak(id)));
        }
    }
    let gpu_names = pc.gpus.iter().map(|g| g.0.to_uppercase()).collect::<Vec<_>>().join(" ");
    if ["RTX", "RX 6", "RX 7", "RX 9"].iter().any(|n| gpu_names.contains(n)) && !on("hags") {
        list.push(finding(Level::Info, "Sprzętowe planowanie GPU wyłączone", "Potrzebne do generowania klatek (DLSS 3 i podobne).").with("Włącz", Fix::Tweak("hags")));
    }
    if !pc.laptop && !pc.amd && !pc.hybrid && !on("high_perf") {
        list.push(finding(Level::Info, "Plan zasilania oszczędza prąd", "Na komputerze stacjonarnym wysoka wydajność daje równiejsze FPS.").with("Zmień", Fix::Tweak("high_perf")));
    }

    let starting = app.startup.iter().filter(|e| e.enabled).count();
    if starting > 8 {
        list.push(
            finding(Level::Info, format!("Z Windowsem rusza {starting} programów"), "Każdy wydłuża start i zajmuje pamięć.").with("Przejrzyj", Fix::Go(Page::Startup)),
        );
    }
    if let Some(program) = app.programs.first().filter(|p| p.mb > 1500) {
        list.push(
            finding(Level::Info, format!("{} bierze {} GB pamięci", program.name.trim_end_matches(".exe"), decimal(program.mb as f32 / 1024.0)), "Zamknij przed graniem, jeśli nie jest potrzebny.")
                .with("Pokaż programy", Fix::Go(Page::Pc)),
        );
    }
    if r.uptime_hours >= 72 {
        list.push(finding(Level::Info, format!("Komputer działa bez przerwy od {} dni", r.uptime_hours / 24), "„Uruchom ponownie” z menu Start czyści to, czego samo wyłączenie nie czyści."));
    }
    list.sort_by_key(|f| f.level);
    list
}

fn report(app: &App, r: &Results, list: &[Finding]) -> String {
    let mut text = String::from("Larp Booster: raport o komputerze\n");
    if let Some(pc) = &app.pc {
        let gpu = pc.gpu_label().replace('\n', ", ");
        let drives = pc.disks.iter().map(|d| format!("{} ({}, {} GB, {})", d.name, d.kind(), d.size_gb, d.letters())).collect::<Vec<_>>().join("; ");
        text += &format!(
            "\nProcesor: {} ({} rdzeni / {} wątków)\nKarta: {gpu}\nRAM: {} GB\nPłyta: {}\nMonitor: {} × {} @ {} Hz\nSystem: {}\nDyski: {drives}\n",
            pc.cpu, pc.cores, pc.threads, pc.ram_gb, pc.board, pc.width, pc.height, pc.hz, pc.windows
        );
    }
    let s = &r.scores;
    text += &format!(
        "\nProcesor: {} pkt (1 wątek), {} pkt (wszystkie)\nPamięć: {} GB/s\nDysk: odczyt {} MB/s, zapis {} MB/s\nPing: {:.0} ms\n",
        s.single, s.multi, decimal(s.memory), s.read, s.write, r.net.average
    );
    for f in list.iter().filter(|f| f.level != Level::Ok) {
        text += &format!("\n- {}: {}", f.title, f.detail);
    }
    text
}

fn start(app: &mut App, ctx: &egui::Context) {
    let (tx, rx) = channel();
    let repaint = ctx.clone();
    let free = app.pc.as_ref().map_or(0, |pc| pc.disk_free_gb);
    std::thread::spawn(move || {
        let results = bench::run(free, |step| {
            let _ = tx.send(Message::Step(step));
            repaint.request_repaint();
        });
        let _ = tx.send(Message::Done(results));
        repaint.request_repaint();
    });
    app.test.running = Some(rx);
    app.test.step = "Zaczynam…";
    app.programs = crate::processes::heavy();
}

/// Okno znika: niepotwierdzone odświeżanie wraca do starego.
pub fn leave(app: &mut App) {
    if app.test.revert.take().is_some() {
        hardware::restore_display();
    }
}

/// Wołane co klatkę na każdej zakładce: odbiera wyniki i pilnuje cofnięcia odświeżania.
pub fn tick(app: &mut App, ctx: &egui::Context) {
    loop {
        match app.test.running.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(Message::Step(step))) => app.test.step = step,
            Some(Ok(Message::Done(results))) => {
                app.test.previous = bench::history().pop().map(|h| h.1);
                if app.shot.is_none() {
                    let today = fx::today();
                    bench::remember(&today.date(), &results.scores);
                }
                app.test.results = Some(results);
                app.test.running = None;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                app.test.running = None;
                app.toasts.warn("Test się nie udał. Spróbuj jeszcze raz.");
            }
            _ => break,
        }
    }

    let Some((until, previous, hz)) = app.test.revert else { return };
    let left = until - ctx.input(|i| i.time);
    let mut keep = None;
    if left <= 0.0 {
        keep = Some(false);
    }
    egui::Area::new(egui::Id::unique("refresh-confirm")).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).order(egui::Order::Foreground).show(ctx, |ui| {
        card().stroke(egui::Stroke::new(1.0, GOLD)).show(ui, |ui| {
            ui.set_width(380.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            label(ui, "Czy obraz wygląda dobrze?", light(24.0), TEXT);
            label(ui, &format!("Za {:.0} s wrócę do {previous} Hz, jeśli nie potwierdzisz.", left.max(0.0).ceil()), font(13.5), MUTED);
            ui.horizontal(|ui| {
                if gold_button(ui, "Zostaw").clicked() {
                    keep = Some(true);
                }
                if ghost_button(ui, "Cofnij").clicked() {
                    keep = Some(false);
                }
            });
        });
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(250));
    match keep {
        Some(true) => {
            app.test.revert = None;
            match hardware::set_refresh(hz, true) {
                Ok(_) => app.toasts.ok(format!("Zapisane: {hz} Hz.")),
                Err(e) => app.toasts.warn(e),
            }
        }
        Some(false) => {
            app.test.revert = None;
            hardware::restore_display();
            if let Some(pc) = app.pc.as_mut() {
                pc.hz = previous;
            }
            app.toasts.ok(format!("Wróciłem do {previous} Hz."));
        }
        None => {}
    }
}

fn tile(ui: &mut Ui, width: f32, name: &str, value: String, detail: String, change: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 112.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(16), CARD, egui::Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
    let middle = rect.center().x;
    centered_text(p, egui::pos2(middle, rect.top() + 20.0), name, bold(12.5), MUTED);
    centered_text(p, egui::pos2(middle, rect.top() + 55.0), &value, light(30.0), TEXT);
    centered_text(p, egui::pos2(middle, rect.top() + 82.0), &detail, font(11.5), MUTED);
    // różnice poniżej 3% to zwykły rozrzut pomiaru
    if let Some(change) = change.filter(|c| c.abs() >= 3.0) {
        let color = if change > 0.0 { OK } else { WARN };
        centered_text(p, egui::pos2(middle, rect.top() + 99.0), &format!("{change:+.0}% od ostatniego razu"), font(11.0), color);
    }
}

fn scores(ui: &mut Ui, s: &Scores, previous: Option<Scores>) {
    let change = |now: f32, before: Option<f32>| before.filter(|b| *b > 0.0).map(|b| (now / b - 1.0) * 100.0);
    let gap = 12.0;
    let width = (ui.available_width() - 3.0 * gap) / 4.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        tile(ui, width, "Jeden wątek", s.single.to_string(), "punkty procesora".into(), change(s.single as f32, previous.map(|p| p.single as f32)));
        tile(ui, width, "Wszystkie wątki", s.multi.to_string(), "punkty procesora".into(), change(s.multi as f32, previous.map(|p| p.multi as f32)));
        tile(ui, width, "Pamięć RAM", decimal(s.memory), "GB/s przy kopiowaniu".into(), change(s.memory, previous.map(|p| p.memory)));
        let disk = if s.read > 0 { s.read.to_string() } else { "—".into() };
        tile(ui, width, "Dysk", disk, format!("MB/s odczyt, {} zapis", s.write), change(s.read as f32, previous.map(|p| p.read as f32)));
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Test komputera", "Mierzę procesor, pamięć i dysk, a potem przeglądam ustawienia i mówię, co włączyć.");
    if app.test.auto && app.pc.is_some() && app.tweaks.loaded() {
        app.test.auto = false;
        start(app, ui.ctx());
    }
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            if app.test.running.is_some() {
                ui.spinner();
                label(ui, app.test.step, font(14.0), GOLD_LIGHT);
            } else {
                let ready = app.pc.is_some() && app.tweaks.loaded();
                let text = if app.test.results.is_some() { "Zrób test jeszcze raz" } else { "Zrób test" };
                if ui.add_enabled_ui(ready, |ui| gold_button(ui, text)).inner.clicked() {
                    start(app, ui.ctx());
                }
                label(ui, "Ok. 15 sekund. Zamknij gry i na chwilę zostaw komputer.", font(12.5), MUTED);
            }
        });
    });

    let Some(results) = app.test.results.clone() else {
        let past = bench::history();
        if let Some((date, s)) = past.last() {
            label(ui, &format!("Ostatni test {date}: {} / {} pkt, pamięć {} GB/s, dysk {} MB/s.", s.single, s.multi, decimal(s.memory), s.read), font(12.5), MUTED);
        }
        return;
    };
    ui.add_space(4.0);
    scores(ui, &results.scores, app.test.previous);
    label(ui, "Punkty porównuj tylko ze swoimi wcześniejszymi wynikami, np. przed i po zmianach.", font(12.0), MUTED);

    let list = findings(app, &results);
    let good = list.iter().filter(|f| f.level == Level::Ok).count();
    ui.add_space(8.0);
    label(ui, &format!("{good} z {} rzeczy w porządku", list.len()), light(24.0), TEXT);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), LINE);
    let part = good as f32 / list.len().max(1) as f32;
    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width() * part, 6.0)), CornerRadius::same(3), GOLD);

    let busy = app.is_busy();
    // poprawki, które są bezpieczne i niczego nie wymagają od użytkownika
    let safe: Vec<&'static str> = list
        .iter()
        .filter_map(|f| match f.fix {
            Some((_, Fix::Tweak(id))) => Some(id),
            _ => None,
        })
        .filter(|id| tweaks::find(id).is_some_and(|t| t.risk == Risk::Safe))
        .collect();
    let mut chosen = None;
    ui.horizontal(|ui| {
        if !safe.is_empty() && ui.add_enabled_ui(!busy, |ui| gold_button(ui, &format!("Napraw bezpieczne ({})", safe.len()))).inner.clicked() {
            app.run(ui.ctx(), safe.iter().map(|id| Change::Tweak(id, true)).collect());
        }
        if ghost_button(ui, "Skopiuj raport").on_hover_text("Specyfikacja i wyniki, np. do wysłania komuś, kto pomaga.").clicked() {
            ui.ctx().copy_text(report(app, &results, &list));
            app.toasts.ok("Raport skopiowany do schowka.");
        }
    });
    ui.add_space(4.0);
    for (i, f) in list.iter().enumerate() {
        let (text, color) = match f.level {
            Level::Warn => ("Popraw", WARN),
            Level::Info => ("Warto", GOLD),
            Level::Ok => ("OK", OK),
        };
        row_card(ui, &format!("finding{i}"), f.level == Level::Warn, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 210.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal_wrapped(|ui| {
                        badge(ui, text, color);
                        label(ui, &f.title, bold(14.0), TEXT);
                    });
                    label(ui, &f.detail, font(12.5), MUTED);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some((button, fix)) = &f.fix
                        && ui.add_enabled_ui(!busy, |ui| ghost_button(ui, button)).inner.clicked()
                    {
                        chosen = Some(fix.clone());
                    }
                });
            });
        });
    }

    match chosen {
        Some(Fix::Tweak(id)) => app.run(ui.ctx(), vec![Change::Tweak(id, true)]),
        Some(Fix::Go(page)) => app.go(page),
        Some(Fix::Open(target)) => system::open(target),
        Some(Fix::Drives) => system::optimize_drives(),
        // najpierw tymczasowo: gdy obraz zniknie, samo się cofnie
        Some(Fix::Refresh(hz)) => match hardware::set_refresh(hz, false) {
            Ok(previous) => {
                if let Some(pc) = app.pc.as_mut() {
                    pc.hz = hz;
                }
                app.test.revert = Some((ui.input(|i| i.time) + 15.0, previous, hz));
            }
            Err(e) => app.toasts.warn(e),
        },
        None => {}
    }
}
