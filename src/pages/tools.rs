//! Narzędzia: sprzątanie, naprawa Windowsa, szybszy DNS, wyłącznik czasowy i testy sprzętu.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Sense, Ui, ViewportCommand, vec2};

use crate::system::{self, Change};
use crate::theme::*;
use crate::tools::{self, Cleanup, MouseMeter};
use crate::{App, fx};

/// (nazwa, mediana w ms, numer w `tools::DNS`)
type DnsResult = Vec<(String, Option<f32>, Option<usize>)>;

/// Kolory testu pikseli, po kolei po kliknięciu.
const SCREENS: [Color32; 5] = [Color32::RED, Color32::GREEN, Color32::BLUE, Color32::WHITE, Color32::BLACK];

/// Do wyboru w wyłączniku czasowym, w minutach.
const TIMES: [(&str, u64); 5] = [("15 min", 15), ("30 min", 30), ("1 godz.", 60), ("2 godz.", 120), ("3 godz.", 180)];

/// Naprawa: (nazwa, opis, polecenie, czy ma skutek uboczny).
const REPAIRS: [(&str, &str, &str, bool); 4] = [
    (
        "Sprawdź pliki systemowe",
        "SFC porównuje pliki Windowsa z oryginałami i podmienia uszkodzone. Kilka-kilkanaście minut. Pierwsze, co warto zrobić przy dziwnych błędach.",
        "sfc /scannow",
        false,
    ),
    (
        "Napraw obraz Windowsa",
        "DISM pobiera zdrowe pliki z Windows Update, gdy SFC nie daje rady. Potem uruchom SFC jeszcze raz.",
        "DISM /Online /Cleanup-Image /RestoreHealth",
        false,
    ),
    (
        "Sprawdź dysk C:",
        "Szuka błędów w systemie plików bez restartu i bez zmian.",
        "chkdsk C: /scan",
        false,
    ),
    (
        "Zresetuj ustawienia sieci",
        "Winsock i TCP/IP od zera. Pomaga na „jest Wi-Fi, a nie ma internetu”. Po resecie uruchom komputer ponownie; ręcznie wpisany adres IP trzeba będzie podać jeszcze raz.",
        "netsh winsock reset & netsh int ip reset",
        true,
    ),
];

#[derive(Default)]
pub struct State {
    cleanup: Vec<Cleanup>,
    selected: Vec<bool>,
    scanning: Option<Receiver<Vec<Cleanup>>>,
    scanned: bool,
    /// coś posprzątano: po zakończeniu zmierzyć od nowa
    rescan: bool,
    confirm_clean: bool,
    /// rozmiar pliku hibernacji, czytany po każdej zmianie
    hibernation: Option<Option<u64>>,
    confirm_repair: Option<usize>,
    dns: DnsResult,
    dns_changed: bool,
    dns_testing: Option<Receiver<DnsResult>>,
    time: usize,
    /// (kiedy wyłączyć, odwołanie)
    timer: Option<(Instant, Arc<AtomicBool>)>,
    meter: Option<MouseMeter>,
    /// numer koloru w teście pikseli
    pixels: Option<usize>,
}

impl State {
    pub fn counting_down(&self) -> bool {
        self.timer.is_some()
    }

    pub fn testing_pixels(&self) -> bool {
        self.pixels.is_some()
    }

    /// Wyjście z zakładki: myszka przestaje być mierzona, a pytania „na pewno?” znikają.
    pub fn leave(&mut self) {
        self.meter = None;
        self.confirm_clean = false;
        self.confirm_repair = None;
    }

    /// Zapomina odczyty, które mogły się zmienić (po każdej zmianie w systemie).
    pub fn changed(&mut self) {
        self.hibernation = None;
        self.dns_changed = tools::dns_changed();
        if self.rescan {
            (self.rescan, self.scanned) = (false, false);
        }
    }
}

fn size(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64).replace('.', ",")
    } else {
        format!("{} MB", bytes >> 20)
    }
}

/// Test martwych pikseli na całym ekranie: kliknięcie zmienia kolor, Esc kończy.
pub fn pixel_test(app: &mut App, ui: &mut Ui) {
    let Some(screen) = app.tools.pixels else { return };
    let rect = ui.ctx().content_rect();
    let response = ui.interact(rect, ui.scope_id().with("pixels"), Sense::click());
    ui.painter().rect_filled(rect, 0.0, SCREENS[screen]);
    if screen == 0 {
        let ink = Color32::from_white_alpha(230);
        centered_text(ui.painter(), rect.center(), "Kliknij, żeby zmienić kolor · Esc kończy", light(24.0), ink);
        centered_text(ui.painter(), rect.center() + vec2(0.0, 34.0), "Szukaj kropek, które nie zmieniają koloru razem z resztą.", font(14.0), ink);
    }
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if escape || (response.clicked() && screen + 1 == SCREENS.len()) {
        app.tools.pixels = None;
        ui.ctx().send_viewport_cmd(ViewportCommand::Fullscreen(false));
    } else if response.clicked() {
        app.tools.pixels = Some(screen + 1);
    }
}

fn section(ui: &mut Ui, title: &str, about: &str) {
    ui.add_space(12.0);
    label(ui, title, light(24.0), TEXT);
    ui.add_space(-6.0);
    label(ui, about, font(12.5), MUTED);
}

fn cleanup(app: &mut App, ui: &mut Ui) {
    let state = &mut app.tools;
    if !state.scanned && state.scanning.is_none() {
        let (tx, rx) = channel();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let _ = tx.send(tools::scan_cleanup());
            ctx.request_repaint();
        });
        state.scanning = Some(rx);
        state.scanned = true;
    }
    if let Some(found) = state.scanning.as_ref().and_then(|rx| rx.try_recv().ok()) {
        state.selected = found.iter().map(|c| c.default).collect();
        state.cleanup = found;
        state.scanning = None;
    }

    section(ui, "Sprzątanie", "Najpierw mierzę, potem kasuję tylko to, co zaznaczysz. Skasowanych plików nie da się odzyskać.");
    if state.cleanup.is_empty() {
        ui.horizontal(|ui| {
            ui.spinner();
            label(ui, "Liczę, ile tego jest…", font(13.0), MUTED);
        });
        return;
    }
    let busy = app.is_busy();
    let state = &mut app.tools;
    for (i, item) in state.cleanup.iter().enumerate() {
        let on = state.selected[i];
        let selected = &mut state.selected;
        row_card(ui, item.name, on, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 150.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    label(ui, item.name, bold(14.0), TEXT);
                    label(ui, item.what, font(12.5), MUTED);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    toggle(ui, &mut selected[i]);
                    ui.add_space(8.0);
                    label(ui, &size(item.bytes), bold(13.5), if item.bytes > 0 { GOLD_LIGHT } else { MUTED });
                });
            });
        });
    }
    let chosen: Vec<usize> = (0..state.cleanup.len()).filter(|&i| state.selected[i]).collect();
    let total: u64 = chosen.iter().map(|&i| state.cleanup[i].bytes).sum();
    // w koszu bywają rzeczy, których ktoś jeszcze potrzebuje
    let bin = chosen.iter().any(|&i| state.cleanup[i].name == "Kosz" && state.cleanup[i].bytes > 0);
    let mut changes = Vec::new();
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!busy && !chosen.is_empty(), |ui| {
            let text = match (state.confirm_clean, bin) {
                (false, _) => format!("Posprzątaj zaznaczone ({})", size(total)),
                (true, true) => "Na pewno? Kosz przepadnie na dobre".into(),
                (true, false) => "Na pewno? Kliknij jeszcze raz".into(),
            };
            if gold_button(ui, &text).clicked() {
                if state.confirm_clean {
                    changes = chosen.iter().map(|&i| (state.cleanup[i].change)()).collect();
                    state.rescan = true;
                }
                state.confirm_clean = !state.confirm_clean;
            }
            if state.confirm_clean && ghost_button(ui, "Anuluj").clicked() {
                state.confirm_clean = false;
            }
        });
        if ghost_button(ui, "Zmierz ponownie").clicked() {
            state.scanned = false;
        }
    });
    if !changes.is_empty() {
        app.run(ui.ctx(), changes);
    }
}

fn hibernation(app: &mut App, ui: &mut Ui) {
    let current = *app.tools.hibernation.get_or_insert_with(tools::hibernation_bytes);
    let busy = app.is_busy();
    section(ui, "Hibernacja", "Plik hibernacji potrafi zajmować kilkanaście GB. Jeśli tylko usypiasz albo wyłączasz komputer, nie jest potrzebny.");
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            match current {
                Some(bytes) => label(ui, &format!("Włączona, plik zajmuje {}", size(bytes)), bold(14.0), TEXT),
                None => label(ui, "Wyłączona, nie zajmuje miejsca", bold(14.0), TEXT),
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    let on = current.is_some();
                    let text = match current {
                        Some(bytes) => format!("Wyłącz i zwolnij {}", size(bytes)),
                        None => "Włącz z powrotem".into(),
                    };
                    if ghost_button(ui, &text).clicked() {
                        app.run(ui.ctx(), vec![Change::Hibernate(!on)]);
                    }
                });
            });
        });
        label(ui, "Wyłączenie wyłącza też „szybkie uruchamianie” (start z zimna bywa o kilka sekund dłuższy). Na laptopie zostaw włączoną: ratuje pracę, gdy padnie bateria.", font(12.0), MUTED);
    });
}

fn repairs(app: &mut App, ui: &mut Ui) {
    section(ui, "Naprawa Windowsa", "Oficjalne narzędzia Microsoftu. Otworzą się w oknie administratora, gdzie widać postęp i wynik.");
    let state = &mut app.tools;
    for (i, (name, about, command, careful)) in REPAIRS.into_iter().enumerate() {
        row_card(ui, name, false, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 190.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        label(ui, name, bold(14.0), TEXT);
                        if careful {
                            badge(ui, "Przeczytaj najpierw", WARN);
                        } else {
                            badge(ui, "Bezpieczne", OK);
                        }
                    });
                    label(ui, about, font(12.5), MUTED);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let asking = careful && state.confirm_repair == Some(i);
                    if ghost_button(ui, if asking { "Na pewno?" } else { "Uruchom" }).on_hover_text(command).clicked() {
                        if careful && !asking {
                            state.confirm_repair = Some(i);
                        } else {
                            state.confirm_repair = None;
                            system::admin_console(command);
                        }
                    }
                });
            });
        });
    }
    ui.horizontal(|ui| {
        if ghost_button(ui, "Uruchom ponownie pasek zadań i pulpit").on_hover_text("Gdy pasek albo menu Start się zawiesi. Okna folderów się zamkną, reszta programów zostaje.").clicked() {
            tools::restart_explorer();
            app.toasts.ok("Uruchamiam Eksploratora od nowa.");
        }
    });
}

fn dns(app: &mut App, ui: &mut Ui) {
    let busy = app.is_busy();
    let state = &mut app.tools;
    if let Some(results) = state.dns_testing.as_ref().and_then(|rx| rx.try_recv().ok()) {
        state.dns = results;
        state.dns_testing = None;
    }
    section(ui, "Szybszy DNS", "DNS zamienia adresy stron na numery. Szybszy sprawia, że strony i sklepy otwierają się sprawniej. Na ping w grze nie wpływa.");
    let mut change = None;
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            if state.dns_testing.is_some() {
                ui.spinner();
                label(ui, "Mierzę odpowiedzi serwerów…", font(13.0), MUTED);
            } else if gold_button(ui, "Zmierz DNS").clicked() {
                let (tx, rx) = channel();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let _ = tx.send(tools::dns_test());
                    ctx.request_repaint();
                });
                state.dns_testing = Some(rx);
                state.dns_changed = tools::dns_changed();
            }
            if ghost_button(ui, "Wyczyść pamięć DNS").on_hover_text("Gdy jedna strona nie chce się otworzyć.").clicked() {
                change = Some(Change::FlushDns);
            }
            if state.dns_changed && ui.add_enabled_ui(!busy, |ui| ghost_button(ui, "Przywróć poprzedni DNS")).inner.clicked() {
                change = Some(Change::Dns(None));
            }
        });
        for (name, time, index) in &state.dns {
            hairline(ui);
            ui.horizontal(|ui| {
                label(ui, name, bold(13.5), TEXT);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(i) = index.filter(|_| !name.ends_with("(teraz)"))
                        && ui.add_enabled_ui(!busy && time.is_some(), |ui| ghost_button(ui, "Ustaw")).inner.clicked()
                    {
                        change = Some(Change::Dns(Some(i)));
                    }
                    let text = time.map_or_else(|| "nie odpowiada".to_string(), |t| format!("{t:.0} ms"));
                    label(ui, &text, font(13.5), MUTED);
                });
            });
        }
    });
    if let Some(change) = change {
        app.run(ui.ctx(), vec![change]);
    }
}

fn timer(app: &mut App, ui: &mut Ui) {
    let state = &mut app.tools;
    section(ui, "Wyłącznik czasowy", "Na noc z pobieraniem gry. Aplikacja musi zostać włączona (może być zminimalizowana).");
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        match &state.timer {
            Some((when, cancel)) => {
                let left = when.saturating_duration_since(Instant::now()).as_secs();
                let done = left == 0;
                let text = if done {
                    "Czas minął. Jeśli Windows dalej działa, któryś program czeka na zapisanie pracy.".to_string()
                } else {
                    format!("Komputer wyłączy się za {}:{:02}:{:02}", left / 3600, left / 60 % 60, left % 60)
                };
                label(ui, &text, if done { font(14.0) } else { light(24.0) }, GOLD_LIGHT);
                if ui.horizontal(|ui| ghost_button(ui, if done { "OK" } else { "Anuluj" }).clicked()).inner {
                    cancel.store(true, Ordering::Relaxed);
                    state.timer = None;
                    if !done {
                        app.toasts.ok("Wyłączanie anulowane.");
                    }
                }
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
            None => {
                let names: Vec<&str> = TIMES.iter().map(|t| t.0).collect();
                segmented(ui, "timer", &names, &mut state.time);
                if ui.horizontal(|ui| gold_button(ui, "Wyłącz komputer po tym czasie").clicked()).inner {
                    let wait = Duration::from_secs(TIMES[state.time.min(TIMES.len() - 1)].1 * 60);
                    let cancel = Arc::new(AtomicBool::new(false));
                    let stop = cancel.clone();
                    std::thread::spawn(move || {
                        let end = Instant::now() + wait;
                        while Instant::now() < end {
                            std::thread::sleep(Duration::from_secs(1));
                            if stop.load(Ordering::Relaxed) {
                                return;
                            }
                        }
                        system::shut_down();
                    });
                    state.timer = Some((Instant::now() + wait, cancel));
                }
                label(ui, "Wyłączam po dobroci: program z niezapisaną pracą zatrzyma zamykanie, więc nic nie przepadnie.", font(12.0), MUTED);
            }
        }
    });
}

fn hardware_tests(app: &mut App, ui: &mut Ui) {
    let state = &mut app.tools;
    section(ui, "Sprawdź myszkę i ekran", "Dwa szybkie testy, które wyłapują typowe rzeczy po kupnie sprzętu.");
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        label(ui, "Ile razy na sekundę zgłasza się myszka", bold(14.0), TEXT);
        match &state.meter {
            Some(meter) => {
                let (now, best) = (meter.current.load(Ordering::Relaxed), meter.best.load(Ordering::Relaxed));
                label(ui, &format!("Teraz {now} Hz · najwyżej {best} Hz"), light(30.0), GOLD_LIGHT);
                label(ui, "Ruszaj myszką szybko w kółko przez kilka sekund.", font(12.5), MUTED);
                if best >= 400 {
                    label(ui, "Myszka raportuje często, jest w porządku.", font(13.0), OK);
                } else if best >= 100 {
                    label(ui, "Około 125 Hz to zwykła mysz biurowa albo tryb oszczędny. Myszki dla graczy mają w swoim programie ustawienie 500 lub 1000 Hz.", font(13.0), WARN);
                }
                if ui.horizontal(|ui| ghost_button(ui, "Zakończ").clicked()).inner {
                    state.meter = None;
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            None => {
                if ui.horizontal(|ui| ghost_button(ui, "Sprawdź myszkę").clicked()).inner {
                    state.meter = Some(MouseMeter::start());
                }
            }
        }
        hairline(ui);
        label(ui, "Martwe i świecące piksele", bold(14.0), TEXT);
        label(ui, "Cały ekran na czerwono, zielono, niebiesko, biało i czarno. Klikaj, żeby zmieniać.", font(12.5), MUTED);
        if ui.horizontal(|ui| ghost_button(ui, "Pokaż pełny ekran").clicked()).inner {
            state.pixels = Some(0);
            ui.ctx().send_viewport_cmd(ViewportCommand::Fullscreen(true));
        }
    });
}

fn shortcuts(ui: &mut Ui) {
    section(ui, "Skróty do ustawień Windowsa", "Miejsca, do których trudno trafić z pamięci.");
    ui.horizontal_wrapped(|ui| {
        for (text, target) in [
            ("Autostart", "ms-settings:startupapps"),
            ("Ustawienia grafiki", "ms-settings:display-advancedgraphics"),
            ("Ekran i Hz", "ms-settings:display-advanced"),
            ("Dźwięk", "ms-settings:sound"),
            ("Mysz", "ms-settings:mousetouchpad"),
            ("Odinstaluj programy", "ms-settings:appsfeatures"),
            ("Menedżer urządzeń", "devmgmt.msc"),
            ("Aktualizacje", "ms-settings:windowsupdate"),
            ("Czujnik pamięci", "ms-settings:storagesense"),
        ] {
            if ghost_button(ui, text).clicked() {
                system::open(target);
            }
        }
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Narzędzia", "Porządki, naprawy i drobiazgi, które naprawdę się przydają.");
    cleanup(app, ui);
    hibernation(app, ui);
    repairs(app, ui);
    dns(app, ui);
    timer(app, ui);
    hardware_tests(app, ui);
    shortcuts(ui);
    if fx::minimized(ui.ctx()) {
        app.tools.meter = None;
    }
}
