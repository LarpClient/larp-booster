//! Boosty: zmierzone FPS, ustawienia w grze do presetu i ustawienia Windows dla pliku gry.

use std::path::PathBuf;

use eframe::egui::{self, Ui, vec2};

use crate::system::{self, Change, GameOption};
use crate::theme::*;
use crate::{App, Page};

const PRESETS: [&str; 3] = ["Maks FPS", "Zbalansowany", "Ładna grafika"];

/// (ustawienie w grze, wartość dla każdego presetu)
const IN_GAME: [(&str, [&str; 3]); 9] = [
    ("Tryb wyświetlania", ["Pełny ekran", "Okno bez ramki", "Okno bez ramki"]),
    ("V-Sync", ["Wyłączony", "Wyłączony", "Włączony"]),
    ("Cienie", ["Niskie", "Średnie", "Wysokie"]),
    ("Tekstury", ["Średnie", "Wysokie", "Ultra"]),
    ("Antyaliasing", ["Wyłączony lub FXAA", "TAA", "TAA albo DLAA"]),
    ("Efekty i cząsteczki", ["Niskie", "Średnie", "Wysokie"]),
    ("Rozmycie ruchu", ["Wyłączone", "Wyłączone", "Według gustu"]),
    ("Okluzja otoczenia", ["Wyłączona", "Niska", "Wysoka"]),
    ("Skalowanie DLSS / FSR", ["Wydajność", "Zbalansowane", "Jakość"]),
];

const OPTIONS: [(GameOption, &str, &str); 4] = [
    (GameOption::StrongGpu, "Mocna karta graficzna", "Wymusza dla tej gry wydajniejszą kartę (ważne na laptopach)."),
    (GameOption::NoFullscreenOpt, "Bez optymalizacji pełnego ekranu", "Pomaga, gdy gra przycina albo dziwnie przełącza Alt+Tab."),
    (GameOption::DpiOverride, "Ostry obraz przy skalowaniu", "Windows nie rozciąga gry, gdy masz skalowanie 125% lub 150%."),
    (GameOption::HighPriority, "Wysoki priorytet procesora", "Gra dostaje pierwszeństwo przy każdym uruchomieniu."),
];

pub struct State {
    pub game: String,
    preset: usize,
    target: Option<Target>,
}

struct Target {
    game: String,
    files: Vec<PathBuf>,
    file: usize,
    on: [bool; 4],
}

impl Target {
    fn read(&mut self) {
        if let Some(exe) = self.files.get(self.file) {
            self.on = OPTIONS.map(|o| system::game_option_on(exe, o.0));
        }
    }
}

impl State {
    /// Po zmianach w systemie przełączniki czytają stan od nowa.
    pub fn refresh(&mut self) {
        if let Some(target) = &mut self.target {
            target.read();
        }
    }
}

impl Default for State {
    fn default() -> Self {
        State { game: String::new(), preset: 1, target: None }
    }
}

fn duration(seconds: u32) -> String {
    if seconds < 60 { format!("{seconds} s") } else { format!("{} min", seconds / 60) }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Boosty", "Twoje prawdziwe FPS, ustawienia do gry i przełączniki Windowsa dla niej.");

    if app.games.is_empty() {
        label(ui, "Nie wykryto jeszcze żadnej gry.", font(14.0), MUTED);
        if ghost_button(ui, "Przejdź do gier").clicked() {
            app.go(Page::Games);
        }
        return;
    }
    app.busy_now = app.is_busy();
    let state = &mut app.boost;
    if !app.games.iter().any(|g| g.name == state.game) {
        state.game = app.games[0].name.clone();
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().button_padding = vec2(14.0, 9.0);
        egui::ComboBox::from_id_salt("game").width(280.0).selected_text(state.game.clone()).show_ui(ui, |ui| {
            for game in &app.games {
                ui.selectable_value(&mut state.game, game.name.clone(), &game.name);
            }
        });
    });
    let Some(game) = app.games.iter().find(|g| g.name == state.game) else { return };
    ui.add_space(8.0);

    let measured = app.history.for_folder(&game.path);
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        label(ui, "Zmierzone FPS", bold(15.0), TEXT);
        if measured.is_empty() {
            label(
                ui,
                "Jeszcze nic. Włącz overlay z licznikiem FPS i pograj na pełnym ekranie; wyniki pojawią się tutaj.",
                font(13.0),
                MUTED,
            );
        }
        for result in &measured {
            ui.horizontal(|ui| {
                label(ui, &result.average.to_string(), light(48.0), GOLD_LIGHT);
                ui.vertical(|ui| {
                    ui.add_space(20.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    label(ui, &format!("średnio FPS w {}", result.resolution), bold(13.0), TEXT);
                    let detail = format!("w słabszych momentach {} · mierzone {}", result.low, duration(result.seconds));
                    label(ui, &detail, font(12.5), MUTED);
                });
            });
        }
    });

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        label(ui, "Ustaw w grze", light(24.0), TEXT);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            segmented(ui, "preset", &PRESETS, &mut state.preset);
        });
    });
    let guide = app.pc.as_ref().and_then(|pc| crate::guides::guide(&game.name, pc, state.preset));
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(guide) = &guide {
        label(ui, &format!("Ustawienia przygotowane pod {}.", game.name), font(13.0), OK);
        rows.extend(guide.rows.iter().cloned());
    } else {
        if let Some(pc) = &app.pc {
            rows.push(("Rozdzielczość", format!("{} × {} (natywna twojego monitora)", pc.width, pc.height)));
            rows.push(("Limit FPS", if state.preset == 0 { "Bez limitu".into() } else { format!("{}", pc.max_hz.saturating_sub(3)) }));
        }
        rows.extend(IN_GAME.iter().map(|(name, values)| (*name, values[state.preset].to_string())));
    }
    for (name, value) in rows {
        ui.horizontal(|ui| {
            label(ui, name, font(13.5), MUTED);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                label(ui, &value, bold(13.5), TEXT);
            });
        });
        hairline(ui);
    }
    if let Some(guide) = guide {
        if let Some(launch) = guide.launch {
            ui.horizontal(|ui| {
                ui.set_min_height(36.0);
                label(ui, "Opcje uruchamiania", font(13.5), MUTED);
                label(ui, &launch, bold(13.5), GOLD_LIGHT);
                if ghost_button(ui, "Kopiuj").clicked() {
                    ui.ctx().copy_text(launch.clone());
                    app.toasts.ok("Skopiowane. Wklej w opcjach uruchamiania gry.");
                }
            });
        }
        for note in guide.notes {
            label(ui, &note, font(12.5), MUTED);
        }
    }
    label(ui, "Tych opcji nie zmieniam w grze za ciebie. Nazwy mogą się różnić po aktualizacjach gry.", font(12.5), MUTED);

    ui.add_space(14.0);
    label(ui, "Ustawienia Windows dla tej gry", light(24.0), TEXT);
    if state.target.as_ref().is_none_or(|t| t.game != game.name) {
        let mut target = Target { game: game.name.clone(), files: crate::games::executables(&game.name, &game.path, game.launch.as_ref().filter(|_| game.source == "Dodane").map(|f| f.to_lowercase()).as_deref().or(app.history.main_exe(&game.path))), file: 0, on: [false; 4] };
        target.read();
        state.target = Some(target);
    }
    let launch = game.launch.clone();
    let root = game.path.clone();
    let busy = app.busy_now;
    let mut changes = Vec::new();
    let Some(target) = state.target.as_mut() else { return };

    if target.files.is_empty() {
        label(ui, "Nie znalazłem pliku .exe tej gry.", font(13.0), MUTED);
    } else {
        let short = |p: &PathBuf| p.strip_prefix(&root).unwrap_or(p).display().to_string();
        ui.horizontal(|ui| {
            label(ui, "Plik gry", font(13.0), MUTED);
            let before = target.file;
            egui::ComboBox::from_id_salt("exe").width(420.0).selected_text(short(&target.files[target.file])).show_ui(ui, |ui| {
                for (i, file) in target.files.iter().enumerate() {
                    ui.selectable_value(&mut target.file, i, short(file));
                }
            });
            if before != target.file {
                target.read();
            }
        });
        for (i, (option, name, about)) in OPTIONS.iter().enumerate() {
            row_card(ui, name, target.on[i], |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        label(ui, name, bold(14.0), TEXT);
                        label(ui, about, font(12.5), MUTED);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            let mut on = target.on[i];
                            if toggle(ui, &mut on).changed() {
                                changes.push(Change::Game(target.files[target.file].clone(), *option, on));
                            }
                        });
                    });
                });
            });
        }
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if let Some(url) = launch
            && gold_button(ui, "Uruchom grę").clicked()
        {
            system::open(&url);
        }
        if ghost_button(ui, "Otwórz folder gry").clicked() {
            system::open(&root.display().to_string());
        }
    });
    if !changes.is_empty() {
        app.run(ui.ctx(), changes);
    }
}
