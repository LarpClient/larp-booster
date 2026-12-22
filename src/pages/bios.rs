//! BIOS: co jest na płycie, co warto tam ustawić i gdzie tego szukać.

use eframe::egui::{self, Color32, Sense, Ui};

use crate::App;
use crate::firmware::{self, Firmware, Risk, Setting, State as Check};
use crate::system::{self, Change};
use crate::theme::*;

#[derive(Default)]
pub struct State {
    open: Option<&'static str>,
    confirm_restart: bool,
}

fn mark(check: Check) -> (&'static str, Color32) {
    match check {
        Check::Good => ("W porządku", OK),
        Check::Fix => ("Warto poprawić", WARN),
        Check::Check => ("Zajrzyj", GOLD),
        Check::Info => ("Informacja", MUTED),
    }
}

fn risk(risk: Risk) -> (&'static str, Color32) {
    match risk {
        Risk::Safe => ("Bezpieczne", OK),
        Risk::Careful => ("Ostrożnie", WARN),
        Risk::Leave => ("Nie ruszaj bez potrzeby", Color32::from_rgb(226, 100, 92)),
    }
}

/// Wiersz „nazwa: wartość” w karcie.
fn fact(ui: &mut Ui, name: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.allocate_ui(egui::vec2(150.0, 18.0), |ui| {
            ui.set_width(150.0);
            label(ui, name, font(13.0), MUTED);
        });
        label(ui, value, font(13.5), TEXT);
    });
}

/// Lista do przepisania albo sfotografowania, zanim wejdzie się do BIOS-u.
fn checklist(fw: &Firmware, settings: &[Setting]) -> String {
    let mut text = format!("Larp Booster, BIOS: {} {}\nDo BIOS-u: {} zaraz po włączeniu\n", fw.maker, fw.board, fw.key());
    for s in settings.iter().filter(|s| matches!(s.state, Check::Fix | Check::Check)) {
        text += &format!("\n[ ] {} ({})\n    Gdzie: {}\n    Uwaga: {}\n", s.name, s.status, s.path, s.warning);
    }
    text
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "BIOS", "Co masz na płycie i co warto tam ustawić. Z Windowsa tego nie zmienię, więc pokazuję, gdzie kliknąć.");
    let (Some(fw), Some(pc)) = (app.firmware.clone(), app.pc.clone()) else {
        ui.spinner();
        return;
    };
    let mut settings = firmware::settings(&fw, &pc, app.bar1_mb);
    // test komputera widział, czy procesor przyspiesza
    if let Some((peak, base)) = app.test.clock()
        && let Some(turbo) = settings.iter_mut().find(|s| s.id == "turbo")
    {
        let works = peak * 100 > base * 103;
        turbo.state = if works { Check::Good } else { Check::Fix };
        let ghz = decimal(peak as f32 / 1000.0);
        turbo.status = if works { format!("W teście przyspieszył do {ghz} GHz") } else { format!("W teście nie wyszedł ponad {ghz} GHz") };
    }
    let busy = app.is_busy();

    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        fact(ui, "Płyta", &format!("{} {}", fw.maker, fw.board));
        let version = match fw.date {
            Some((year, month, day)) => format!("{} z {day:02}.{month:02}.{year}", fw.bios),
            None => fw.bios.clone(),
        };
        fact(ui, "BIOS", &version);
        let yes = |on: bool| if on { "włączony" } else { "wyłączony" };
        fact(ui, "Rozruch", &format!("{}, Secure Boot {}", if fw.uefi { "UEFI" } else { "Legacy (CSM)" }, yes(fw.secure_boot)));
        fact(ui, "TPM", match fw.tpm { Some(2) => "2.0", Some(_) => "1.2", None => "brak albo wyłączony" });
        for (i, m) in fw.modules.iter().enumerate() {
            let speed = if m.configured > 0 { format!("{} MT/s", m.configured) } else { "?".into() };
            let ddr = if m.ddr > 0 { format!("DDR{}", m.ddr) } else { String::new() };
            fact(ui, &format!("Kość {}", i + 1), &format!("{} GB {ddr}, {speed}  ·  {}  ·  {}", m.gb, m.part, m.slot));
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if fw.uefi {
                ui.add_enabled_ui(!busy, |ui| {
                    let confirm = app.bios.confirm_restart;
                    let text = if confirm { "Na pewno? Zapisz pracę i kliknij jeszcze raz" } else { "Uruchom ponownie do BIOS-u" };
                    if gold_button(ui, text).clicked() {
                        if confirm {
                            app.run(ui.ctx(), vec![Change::FirmwareRestart]);
                        }
                        app.bios.confirm_restart = !confirm;
                    }
                    if confirm && ghost_button(ui, "Anuluj").clicked() {
                        app.bios.confirm_restart = false;
                    }
                });
            }
            if ghost_button(ui, "Skopiuj listę na telefon").clicked() {
                ui.ctx().copy_text(checklist(&fw, &settings));
                app.toasts.ok("Lista skopiowana. Wklej ją sobie do notatek albo na czat.");
            }
            if ghost_button(ui, "Strona producenta płyty").clicked() {
                system::open(fw.support_page());
            }
        });
        label(ui, &format!("Ręcznie: naciskaj {} zaraz po włączeniu komputera.", fw.key()), font(12.5), MUTED);
    });

    ui.add_space(12.0);
    let count = |check: Check| settings.iter().filter(|s| s.state == check).count();
    label(ui, "Co sprawdzić", light(24.0), TEXT);
    label(
        ui,
        &format!("{} w porządku, {} do poprawienia, {} do obejrzenia w BIOS-ie", count(Check::Good), count(Check::Fix), count(Check::Check)),
        font(12.5),
        MUTED,
    );

    // najpierw to, co wymaga uwagi
    let mut ordered: Vec<&Setting> = settings.iter().collect();
    ordered.sort_by_key(|s| match s.state {
        Check::Fix => 0,
        Check::Check => 1,
        Check::Good => 2,
        Check::Info => 3,
    });
    for setting in ordered {
        let open = app.bios.open == Some(setting.id);
        row_card(ui, setting.id, setting.state == Check::Fix, |ui| {
            let head = ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    label(ui, setting.name, bold(14.5), if open { GOLD_LIGHT } else { TEXT });
                    ui.add_space(4.0);
                    let (text, color) = mark(setting.state);
                    badge(ui, text, color);
                    let (text, color) = risk(setting.risk);
                    badge(ui, text, color);
                });
                label(ui, &setting.status, font(12.5), MUTED);
            });
            let click = ui.interact(head.response.rect, ui.scope_id().with(setting.id), Sense::click());
            if click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                app.bios.open = if open { None } else { Some(setting.id) };
            }
            if open {
                ui.add_space(8.0);
                hairline(ui);
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                for (title, body) in [("Co daje", setting.gain.as_str()), ("Gdzie szukać", setting.path.as_str()), ("Uwaga", setting.warning)] {
                    label(ui, title, bold(12.0), GOLD);
                    label(ui, body, font(13.0), TEXT);
                    ui.add_space(4.0);
                }
            }
        });
    }

    ui.add_space(12.0);
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        label(ui, "Gdy po zmianie komputer nie chce wystartować", bold(15.0), TEXT);
        for step in [
            "1. Poczekaj chwilę i włącz jeszcze raz. Większość płyt po trzech nieudanych startach sama wraca do ustawień domyślnych.",
            "2. Wejdź do BIOS-u i wczytaj domyślne („Load Optimized Defaults”; na MSI klawisz F6), potem zapisz (F10).",
            "3. Wyłącz komputer z prądu i wyjmij na minutę płaską baterię z płyty (albo użyj zworki Clear CMOS).",
        ] {
            label(ui, step, font(13.0), MUTED);
        }
    });
    label(ui, "Zmieniaj jedną rzecz naraz i sprawdzaj, czy działa. Nazwy menu różnią się między wersjami BIOS-u.", font(12.5), MUTED);
}
