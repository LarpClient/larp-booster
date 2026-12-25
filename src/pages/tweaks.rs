//! Tweaki Windowsa: przełączniki pokazują prawdziwy stan systemu.

use std::collections::{HashMap, HashSet};

use eframe::egui::{self, Sense, Ui};

use crate::App;
use crate::system::Change;
use crate::theme::*;
use crate::tweaks::{FPS_TIERS, GROUPS, PROFILES, Risk, TWEAKS, Tweak, asks_powercfg, available, caveat, changed_by_us, fps, is_on};

#[derive(Default)]
pub struct State {
    on: HashMap<&'static str, bool>,
    /// tweaki, które mają kopię do przywrócenia
    pub changed: HashSet<&'static str>,
    /// tego w tym Windowsie nie ma
    missing: HashSet<&'static str>,
    group: usize,
    /// 0: wszystkie, dalej kolejne progi zysku FPS
    tier: usize,
    search: String,
    only_safe: bool,
    only_on: bool,
    open: Option<&'static str>,
}

/// Stan tweaków odczytany z systemu.
pub struct Snapshot {
    on: HashMap<&'static str, bool>,
    changed: HashSet<&'static str>,
    missing: HashSet<&'static str>,
}

/// Odczyt z systemu (wolny, bo pyta też powercfg), robiony w tle.
pub fn read_system() -> Snapshot {
    // każde pytanie o zasilanie to osobny proces powercfg, więc pytamy o wszystkie naraz
    let on = std::thread::scope(|scope| {
        let (slow, fast): (Vec<_>, Vec<_>) = TWEAKS.iter().partition(|t| asks_powercfg(t));
        let jobs: Vec<_> = slow.into_iter().map(|t| (t.id, scope.spawn(move || is_on(t)))).collect();
        let mut on: HashMap<&'static str, bool> = fast.into_iter().map(|t| (t.id, is_on(t))).collect();
        on.extend(jobs.into_iter().map(|(id, job)| (id, job.join().unwrap_or(false))));
        on
    });
    Snapshot {
        on,
        changed: TWEAKS.iter().filter(|t| changed_by_us(t)).map(|t| t.id).collect(),
        missing: TWEAKS.iter().filter(|t| !available(t)).map(|t| t.id).collect(),
    }
}

impl State {
    pub fn is_on(&self, id: &str) -> bool {
        self.on.get(id).copied().unwrap_or(false)
    }

    pub fn is_missing(&self, id: &str) -> bool {
        self.missing.contains(id)
    }

    pub fn count_on(&self) -> usize {
        self.on.values().filter(|on| **on).count()
    }

    pub fn update(&mut self, fresh: Snapshot) {
        (self.on, self.changed, self.missing) = (fresh.on, fresh.changed, fresh.missing);
    }

    pub fn loaded(&self) -> bool {
        !self.on.is_empty()
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    heading(ui, "Tweaki", "Zmiany działają od razu. Kliknij nazwę, żeby zobaczyć, co tweak robi. Przed zmianą zapisuję kopię.");
    if !app.tweaks.loaded() {
        ui.spinner();
        return;
    }
    let busy = app.is_busy();
    let mut changes = Vec::new();

    card().inner_margin(egui::Margin::symmetric(18, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            badge(ui, "Bezpieczne", OK);
            label(ui, "niczego nie psuje, ten sam przełącznik cofa zmianę", font(12.5), MUTED);
        });
        ui.horizontal(|ui| {
            badge(ui, "Przeczytaj najpierw", WARN);
            label(ui, "też da się cofnąć, ale ma skutek uboczny opisany pod nazwą", font(12.5), MUTED);
        });
        ui.horizontal(|ui| {
            toggle(ui, &mut app.tweaks.only_safe);
            label(ui, "Tylko bezpieczne", font(13.0), TEXT);
            ui.add_space(14.0);
            toggle(ui, &mut app.tweaks.only_on);
            label(ui, "Tylko włączone", font(13.0), TEXT);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled_ui(!busy, |ui| ghost_button(ui, "Zrób punkt przywracania")).inner.clicked() {
                    changes.push(Change::RestorePoint);
                }
            });
        });
    });
    ui.add_space(6.0);

    let mut tiers = vec!["Wszystkie"];
    tiers.extend(FPS_TIERS.iter().map(|f| f.label()));
    segmented(ui, "tier", &tiers, &mut app.tweaks.tier);
    label(ui, "Podział to ocena, nie pomiar. Ile dało u ciebie, sprawdzisz licznikiem FPS z zakładki Overlay przed i po.", font(12.5), MUTED);

    let mut options = vec!["Każda kategoria"];
    options.extend(GROUPS);
    segmented(ui, "group", &options, &mut app.tweaks.group);
    ui.horizontal(|ui| {
        label(ui, "Profile", font(13.0), MUTED);
        for (name, ids) in PROFILES {
            let missing: Vec<&'static str> = ids.iter().copied().filter(|id| !app.tweaks.is_on(id) && !app.tweaks.is_missing(id)).collect();
            ui.add_enabled_ui(!busy && !missing.is_empty(), |ui| {
                let text = if missing.is_empty() { format!("{name} ✓") } else { format!("{name} (+{})", missing.len()) };
                let about: Vec<&str> = missing.iter().filter_map(|id| crate::tweaks::find(id)).map(|t| t.name).collect();
                if ghost_button(ui, &text).on_hover_text(format!("Włączy:\n{}", about.join("\n"))).clicked() {
                    changes.extend(missing.iter().map(|id| Change::Tweak(id, true)));
                }
            });
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.tweaks.search)
                    .hint_text("Szukaj tweaka…")
                    .desired_width(180.0)
                    .margin(egui::Margin::symmetric(14, 9)),
            );
        });
    });
    ui.add_space(6.0);

    let state = &mut app.tweaks;
    let needle = state.search.to_lowercase();
    let shown: Vec<_> = TWEAKS
        .iter()
        .filter(|t| state.group == 0 || GROUPS[state.group - 1] == t.group)
        .filter(|t| state.tier == 0 || FPS_TIERS[state.tier - 1] == fps(t.id))
        .filter(|t| !state.only_safe || t.risk == Risk::Safe)
        .filter(|t| !state.only_on || state.is_on(t.id))
        .filter(|t| needle.is_empty() || format!("{} {}", t.name, t.short).to_lowercase().contains(&needle))
        .collect();
    let n = shown.len();
    let active = shown.iter().filter(|t| state.is_on(t.id)).count();
    label(ui, &format!("{n} {} na liście, włączonych: {active}", plural(n, "tweak", "tweaki", "tweaków")), font(12.5), MUTED);
    if shown.is_empty() {
        label(ui, "Nic nie pasuje. Zmień filtr albo szukaną frazę.", font(14.0), MUTED);
    }
    // najpierw to, co daje najwięcej, z nagłówkiem nad każdym progiem
    let mut ordered: Vec<&Tweak> = shown;
    ordered.sort_by_key(|t| FPS_TIERS.iter().position(|f| *f == fps(t.id)));
    let mut section = None;
    for tweak in ordered {
        let tier = fps(tweak.id);
        if section != Some(tier) {
            section = Some(tier);
            ui.add_space(8.0);
            label(ui, tier.label(), bold(17.0), GOLD_LIGHT);
            label(ui, tier.about(), font(12.5), MUTED);
        }
        let open = state.open == Some(tweak.id);
        let is_on = state.is_on(tweak.id);
        let gone = state.is_missing(tweak.id);
        row_card(ui, tweak.id, is_on, |ui| {
            ui.horizontal(|ui| {
                let text = ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 60.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        label(ui, tweak.name, bold(14.5), if gone { MUTED } else if open { GOLD_LIGHT } else { TEXT });
                        ui.add_space(4.0);
                        match tweak.risk {
                            Risk::Safe => badge(ui, "Bezpieczne", OK),
                            Risk::Careful => badge(ui, "Przeczytaj najpierw", WARN),
                        }
                        if tweak.admin {
                            badge(ui, "Admin", MUTED);
                        }
                        if tweak.restart {
                            badge(ui, "Po restarcie", MUTED);
                        }
                    });
                    label(ui, tweak.short, font(12.5), MUTED);
                    if gone {
                        label(ui, "Niedostępne: tej usługi nie ma w twoim Windowsie.", font(12.0), MUTED);
                    } else if let Some(caveat) = caveat(tweak.id) {
                        label(ui, &format!("Uwaga: {caveat}"), font(12.0), WARN.gamma_multiply(0.85));
                    }
                });
                let click = ui.interact(text.response.rect, ui.scope_id().with(tweak.id), Sense::click());
                if click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    state.open = if open { None } else { Some(tweak.id) };
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut on = is_on;
                    ui.add_enabled_ui(!busy && !gone, |ui| {
                        if toggle(ui, &mut on).changed() {
                            changes.push(Change::Tweak(tweak.id, on));
                        }
                    });
                });
            });
            if open {
                ui.add_space(8.0);
                hairline(ui);
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                let undo = if tweak.restart {
                    "Ten sam przełącznik przywraca poprzednią wartość; działa po restarcie lub ponownym zalogowaniu."
                } else {
                    "Ten sam przełącznik przywraca poprzednią wartość."
                };
                for (title, body) in [("Co robi", tweak.what), ("Co daje", tweak.gain), ("Jak cofnąć", undo)] {
                    label(ui, title, bold(12.0), GOLD);
                    label(ui, body, font(13.0), TEXT);
                    ui.add_space(4.0);
                }
            }
        });
    }

    if !changes.is_empty() {
        app.run(ui.ctx(), changes);
    }
}
