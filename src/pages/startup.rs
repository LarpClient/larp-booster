//! Autostart: co rusza razem z Windowsem.

use eframe::egui::{self, Ui};

use crate::App;
use crate::system::Change;
use crate::theme::*;

pub fn show(app: &mut App, ui: &mut Ui) {
    let on = app.startup.iter().filter(|e| e.enabled).count();
    let total = app.startup.len();
    heading(ui, "Autostart", &format!("{on} z {total} programów rusza razem z Windowsem. Wyłączony program zostaje zainstalowany."));
    let busy = app.is_busy();
    let mut changes = Vec::new();
    for entry in &app.startup {
        row_card(ui, &format!("{}|{}", entry.source.code(), entry.name), entry.enabled, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 60.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        label(ui, entry.title(), bold(14.0), if entry.enabled { TEXT } else { MUTED });
                        if entry.source.admin() {
                            badge(ui, "Admin", MUTED);
                        }
                    });
                    ui.add(egui::Label::new(egui::RichText::new(&entry.command).font(font(12.0)).color(MUTED)).truncate())
                        .on_hover_text(&entry.command);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut on = entry.enabled;
                    ui.add_enabled_ui(!busy, |ui| {
                        if toggle(ui, &mut on).changed() {
                            changes.push(Change::Startup(entry.source, entry.name.clone(), on));
                        }
                    });
                });
            });
        });
    }
    label(ui, "Nie wiesz, co to jest? Zostaw włączone. Antywirusa i sterowników lepiej nie ruszać.", font(12.5), MUTED);
    if !changes.is_empty() {
        app.run(ui.ctx(), changes);
    }
}
