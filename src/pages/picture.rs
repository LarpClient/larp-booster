//! Zakładka Obraz.

use eframe::egui::{self, Ui};

use crate::App;
use crate::picture::{Nvidia, PRESETS};
use crate::theme::*;

fn slider(ui: &mut Ui, name: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, shown: String) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.allocate_ui(egui::vec2(190.0, 20.0), |ui| {
            ui.set_width(190.0);
            label(ui, name, font(14.0), TEXT);
        });
        ui.spacing_mut().slider_width = (ui.available_width() - 80.0).max(120.0);
        changed = ui.add(egui::Slider::new(value, range).show_value(false)).changed();
        label(ui, &shown, bold(13.0), GOLD_LIGHT);
    });
    hairline(ui);
    changed
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Obraz", "Żywsze kolory i lepiej widoczne cienie, ponad to, co daje monitor. Działa na cały ekran główny.");
    let nvidia = app.nvidia;
    let settings = &mut app.picture;
    let before = settings.clone();

    let mut start_overlay = false;
    ui.horizontal(|ui| {
        for (i, preset) in PRESETS.iter().enumerate() {
            let clicked = if i == 0 { ghost_button(ui, preset.0) } else { gold_button(ui, preset.0) };
            if clicked.clicked() {
                settings.preset(i);
            }
        }
    });
    ui.add_space(8.0);

    let mut touched = false;
    if nvidia {
        let mut level = settings.vibrance as f32;
        let percent = format!("{:.0}%", 50.0 + level * 50.0 / 63.0);
        if slider(ui, "Soczystość kolorów", &mut level, 0.0..=63.0, percent) {
            settings.vibrance = level.round() as i32;
            touched = true;
        }
    } else {
        label(ui, "Soczystość: suwak działa na kartach NVIDIA. Na AMD i Intelu ustawisz ją w panelu sterownika.", font(13.0), WARN);
    }
    let text = format!("+{:.0}%", (settings.extra - 1.0) * 100.0);
    touched |= slider(ui, "Ekstra nasycenie", &mut settings.extra, 1.0..=1.6, text);
    label(ui, "Ekstra nasycenie działa ponad 100% ze sterownika i potrzebuje włączonego overlaya. Może dodać odrobinę opóźnienia.", font(12.5), MUTED);
    if settings.extra > 1.001 && !app.overlay.running && gold_button(ui, "Włącz overlay, żeby zadziałało").clicked() {
        start_overlay = true;
    }
    let text = format!("{:+.0}%", (settings.contrast - 1.0) * 100.0);
    touched |= slider(ui, "Kontrast", &mut settings.contrast, 0.85..=1.2, text);
    let text = format!("{:+.0}%", settings.brightness * 100.0);
    touched |= slider(ui, "Jasność", &mut settings.brightness, -0.1..=0.1, text);
    let text = format!("{:.2}", settings.gamma);
    touched |= slider(ui, "Gamma (jaśniejsze cienie)", &mut settings.gamma, 0.8..=1.4, text);
    let text = format!("{:.0}%", settings.warmth * 100.0);
    touched |= slider(ui, "Ciepłe światło", &mut settings.warmth, 0.0..=1.0, text);
    if touched {
        settings.active = true;
    }

    ui.horizontal(|ui| {
        toggle(ui, &mut settings.only_games);
        label(ui, "Tylko w grach na pełnym ekranie (działa, gdy overlay jest włączony)", font(13.5), TEXT);
    });
    label(
        ui,
        "„Normalny” przywraca obraz sprzed zmian. Po restarcie komputera otwórz aplikację albo zostaw włączony overlay. Na zrzutach i streamie tych zmian zwykle nie widać.",
        font(12.5),
        MUTED,
    );

    let changed = *settings != before;
    if changed {
        app.apply_picture();
    }
    if let Some(error) = &app.picture_error {
        label(ui, error, font(13.0), WARN);
    }
    if start_overlay {
        app.set_overlay(true);
    }
}

pub fn has_nvidia() -> bool {
    Nvidia::open().is_some_and(|n| n.level().is_some())
}
