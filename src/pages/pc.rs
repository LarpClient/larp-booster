//! Mój PC: podzespoły i optymalizacja dobrana pod nie.

use eframe::egui::{self, Ui};

use crate::system::{self, Change};
use crate::theme::*;
use crate::{App, tweaks};

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Mój PC", "Skan sprzętu i ustawienia dobrane pod niego. Wszystko da się cofnąć.");
    let Some(pc) = app.pc.clone() else {
        ui.spinner();
        return;
    };
    let plan = crate::hardware::recommend(&pc);

    let mut gpu = pc.gpu_label();
    if pc.two_cards() {
        gpu += if pc.sli { "\nSLI: włączone" } else { "\nSLI: wyłączone" };
    }
    let disks = pc
        .disks
        .iter()
        .map(|d| {
            let volumes = d.volumes.iter().map(|(letter, free)| format!("{letter}: {free} GB wolne")).collect::<Vec<_>>().join(", ");
            format!("{} · {} · {} GB\n{}", d.name, d.kind(), d.size_gb, if volumes.is_empty() { "bez litery".into() } else { volumes })
        })
        .collect::<Vec<_>>()
        .join("\n");
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        for (name, value) in [
            ("Procesor", format!("{}\n{} rdzeni, {} wątków", pc.cpu, pc.cores, pc.threads)),
            ("Karta graficzna", gpu),
            ("Pamięć RAM", format!("{} GB", pc.ram_gb)),
            ("Monitor", format!("{} × {}, {} Hz (maks. {} Hz)", pc.width, pc.height, pc.hz, pc.max_hz)),
            ("Dyski", disks),
            ("Płyta główna", pc.board.clone()),
            ("System", format!("{}, {}", pc.windows, if pc.laptop { "laptop" } else { "komputer stacjonarny" })),
        ] {
            ui.horizontal(|ui| {
                ui.allocate_ui(egui::vec2(150.0, 18.0), |ui| {
                    ui.set_width(150.0);
                    label(ui, name, font(13.0), MUTED);
                });
                label(ui, &value, font(13.5), TEXT);
            });
        }
    });

    ui.add_space(14.0);
    label(ui, "Optymalizacja pod twój komputer", light(24.0), TEXT);
    let missing: Vec<&'static str> = plan.tweaks.iter().map(|t| t.0).filter(|id| !app.tweaks.is_on(id) && !app.tweaks.is_missing(id)).collect();
    let busy = app.is_busy();
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!busy && !missing.is_empty(), |ui| {
            let text = if missing.is_empty() { "Wszystko ustawione".to_string() } else { format!("Zastosuj zalecane ({})", missing.len()) };
            if gold_button(ui, &text).clicked() {
                app.run(ui.ctx(), missing.iter().map(|id| Change::Tweak(id, true)).collect());
            }
        });
        ui.add_enabled_ui(!busy && !app.tweaks.changed.is_empty(), |ui| {
            if ghost_button(ui, "Cofnij moje zmiany").clicked() {
                let undo = app.tweaks.changed.iter().map(|id| Change::Tweak(id, false)).collect();
                app.run(ui.ctx(), undo);
            }
        });
        ui.add_enabled_ui(!busy, |ui| {
            if ghost_button(ui, "Punkt przywracania").clicked() {
                app.run(ui.ctx(), vec![Change::RestorePoint]);
            }
        });
    });
    label(ui, "Przed pierwszym razem warto zrobić punkt przywracania.", font(12.5), MUTED);
    ui.add_space(8.0);

    for (id, why) in &plan.tweaks {
        let Some(tweak) = tweaks::find(id) else { continue };
        ui.horizontal(|ui| {
            label(ui, tweak.name, bold(13.5), TEXT);
            label(ui, why, font(12.5), MUTED);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.tweaks.is_on(id) {
                    badge(ui, "Włączone", OK);
                } else {
                    badge(ui, if tweak.admin { "Czeka (admin)" } else { "Czeka" }, GOLD);
                }
            });
        });
        hairline(ui);
    }

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        label(ui, "Co teraz zjada RAM", light(24.0), TEXT);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ghost_button(ui, "Odśwież").clicked() {
                app.programs = crate::processes::heavy();
            }
        });
    });
    label(ui, "„Zamknij” działa jak krzyżyk w oknie: program może zapytać o zapis albo schować się do zasobnika.", font(12.5), MUTED);
    let mut closed = None;
    for program in &app.programs {
        ui.horizontal(|ui| {
            label(ui, &program.name, bold(13.5), TEXT);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(ui, "Zamknij").clicked() {
                    closed = Some(program.name.clone());
                }
                label(ui, &format!("{} MB", program.mb), font(13.0), MUTED);
            });
        });
        hairline(ui);
    }
    if let Some(name) = closed {
        crate::processes::close(&name);
        app.toasts.ok(format!("Poprosiłem {} o zamknięcie.", name.trim_end_matches(".exe")));
        app.programs.retain(|p| p.name != name);
    }

    ui.add_space(14.0);
    label(ui, "Do zrobienia ręcznie", light(24.0), TEXT);
    for tip in &plan.tips {
        label(ui, tip, font(13.5), TEXT);
        hairline(ui);
    }
    if ghost_button(ui, "Ustawienia ekranu").clicked() {
        system::open("ms-settings:display-advanced");
    }
}
