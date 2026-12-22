//! Biblioteka wykrytych gier.

use std::collections::HashMap;

use eframe::egui::{self, CornerRadius, Sense, Stroke, StrokeKind, Ui, vec2};

use crate::fx;
use crate::theme::*;
use crate::{App, Page};

#[derive(Default)]
pub struct State {
    search: String,
    source: usize,
    /// 0: alfabetycznie, 1: ostatnio grane
    order: usize,
    covers: HashMap<String, egui::TextureHandle>,
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let n = app.games.len();
    let count = format!("{n} {} na tym komputerze", plural(n, "gra wykryta", "gry wykryte", "gier wykrytych"));
    heading(ui, "Biblioteka", &count);

    let mut sources: Vec<&'static str> = app.games.iter().map(|g| g.source).collect();
    sources.sort();
    sources.dedup();
    let mut options = vec!["Wszystkie"];
    options.extend(&sources);
    app.library.source = app.library.source.min(sources.len());

    ui.horizontal(|ui| {
        segmented(ui, "source", &options, &mut app.library.source);
        segmented(ui, "order", &["A–Z", "Ostatnio grane"], &mut app.library.order);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ghost_button(ui, "Odśwież").clicked() {
                app.scan(ui.ctx());
            }
            if gold_button(ui, "Dodaj grę").clicked()
                && let Some(file) = crate::system::pick_game()
            {
                crate::games::add(file);
                app.library.source = 0;
                app.library.search.clear();
                app.toasts.ok("Gra dodana.");
                app.scan(ui.ctx());
            }
            ui.add(
                egui::TextEdit::singleline(&mut app.library.search)
                    .hint_text("Szukaj…")
                    .desired_width(160.0)
                    .margin(egui::Margin::symmetric(14, 9)),
            );
        });
    });
    ui.add_space(12.0);

    if app.is_scanning() && app.games.is_empty() {
        ui.spinner();
        return;
    }
    let needle = app.library.search.to_lowercase();
    let mut shown: Vec<usize> = (0..app.games.len())
        .filter(|&i| app.library.source == 0 || app.games[i].source == sources[app.library.source - 1])
        .filter(|&i| app.games[i].name.to_lowercase().contains(&needle))
        .collect();
    if app.library.order == 1 {
        shown.sort_by_key(|&i| std::cmp::Reverse(app.games[i].played));
    }
    if shown.is_empty() {
        label(ui, "Nic tu nie ma. Kliknij „Dodaj grę” i wskaż plik gry albo jej skrót z pulpitu.", font(14.0), MUTED);
        return;
    }
    label(ui, "Brakuje gry? „Dodaj grę” i wskaż jej skrót. Dodaną usuniesz prawym przyciskiem.", font(12.5), MUTED);
    ui.add_space(4.0);

    let gap = 16.0;
    let columns = ((ui.available_width() + gap) / (210.0 + gap)).floor().max(1.0) as usize;
    let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
    let mut picked = None;
    let mut removed = None;
    for row in shown.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &i in row {
                let game = &app.games[i];
                let texture = texture(ui, &mut app.library, game);
                // kafelki pojawiają się jeden po drugim
                let order = shown.iter().position(|&s| s == i).unwrap_or(0).min(14);
                let appear = fx::ease((app.page_age - order as f32 * 0.035) / 0.3);
                if appear < 1.0 {
                    ui.ctx().request_repaint();
                }
                let response = tile(ui, game, texture, width, appear, "Boostuj");
                if response.clicked() {
                    picked = Some(i);
                }
                if response.secondary_clicked() && game.source == "Dodane" {
                    removed = Some(i);
                }
            }
        });
        ui.add_space(gap - 10.0);
    }
    if let Some(i) = removed {
        crate::games::remove(&app.games[i]);
        app.games.remove(i);
        app.toasts.ok("Usunięta z listy (plików nie ruszałem).");
        app.scan(ui.ctx());
        return;
    }
    if let Some(i) = picked {
        app.boost.game = app.games[i].name.clone();
        app.go(Page::Boost);
    }
}

/// Okładka wczytana do karty graficznej (raz na grę).
pub fn texture(ui: &Ui, state: &mut State, game: &crate::games::Game) -> Option<egui::TextureId> {
    let image = game.cover.as_ref()?;
    let handle = state.covers.entry(game.name.clone()).or_insert_with(|| ui.ctx().load_texture(&game.name, image.clone(), egui::TextureOptions::LINEAR));
    Some(handle.id())
}

/// Sama okładka i nazwa; reszta pojawia się po najechaniu.
pub fn tile(ui: &mut Ui, game: &crate::games::Game, texture: Option<egui::TextureId>, width: f32, appear: f32, action: &str) -> egui::Response {
    let art = (width * 215.0 / 460.0).round();
    let (rect, response) = ui.allocate_exact_size(vec2(width, art + 46.0), Sense::click());
    let t = ui.ctx().animate_bool(response.id, response.hovered());
    let mut p = ui.painter().with_clip_rect(rect.expand(18.0).intersect(ui.clip_rect()));
    p.multiply_opacity(appear);
    // po najechaniu okładka unosi się i dostaje złotą poświatę
    let cover = egui::Rect::from_min_size(rect.min + vec2(0.0, (1.0 - appear) * 14.0 - 4.0 * t), vec2(width, art));
    if t > 0.0 {
        let shadow = egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: GOLD.gamma_multiply(0.3 * t) };
        p.add(shadow.as_shape(cover, CornerRadius::same(10)));
    }
    if let Some(texture) = texture {
        egui::Image::new((texture, cover.size()))
            .corner_radius(10)
            .tint(egui::Color32::WHITE.gamma_multiply(appear))
            .paint_at(ui, cover);
    } else {
        p.rect_filled(cover, CornerRadius::same(10), CARD_HOVER);
        let initials: String = game
            .name
            .split_whitespace()
            .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
            .take(2)
            .collect::<String>()
            .to_uppercase();
        centered_text(&p, cover.center(), &initials, light(30.0), GOLD);
    }
    if t > 0.0 {
        p.rect_filled(cover, CornerRadius::same(10), egui::Color32::from_black_alpha((150.0 * t) as u8));
        p.rect_stroke(cover, CornerRadius::same(10), Stroke::new(1.0, GOLD.gamma_multiply(t)), StrokeKind::Inside);
        centered_text(&p, cover.center(), action, bold(14.0), GOLD_LIGHT.gamma_multiply(t));
    }

    let mut job = egui::text::LayoutJob::simple_singleline(game.name.clone(), bold(13.0), TEXT);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 4.0);
    let name = p.layout_job(job);
    p.galley(rect.min + vec2(2.0, art + 8.0), name, TEXT);
    p.text(rect.min + vec2(2.0, art + 34.0), egui::Align2::LEFT_CENTER, game.source, font(11.5), MUTED);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(game.path.display().to_string())
}
