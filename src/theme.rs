//! Kolory, czcionki i własne kontrolki w stylu czarno-złotym.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Pos2, Rect, Response,
    Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

pub const BG: Color32 = Color32::from_rgb(12, 10, 10);
pub const CARD: Color32 = Color32::from_rgb(21, 18, 18);
pub const CARD_HOVER: Color32 = Color32::from_rgb(30, 26, 25);
pub const LINE: Color32 = Color32::from_rgb(39, 34, 32);
pub const GOLD: Color32 = Color32::from_rgb(212, 175, 96);
pub const GOLD_LIGHT: Color32 = Color32::from_rgb(240, 212, 140);
pub const GOLD_DIM: Color32 = Color32::from_rgb(40, 33, 19);
pub const TEXT: Color32 = Color32::from_rgb(240, 238, 232);
pub const MUTED: Color32 = Color32::from_rgb(124, 121, 115);
pub const OK: Color32 = Color32::from_rgb(132, 188, 138);
pub const WARN: Color32 = Color32::from_rgb(222, 154, 88);

/// Cienki krój do dużych nagłówków i liczb.
pub fn light(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("light".into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    // czcionki systemowe Windowsa; gdy ich brak, zostaje domyślna z egui
    let mut load = |name: &str, file: &str, family: FontFamily| {
        if let Ok(bytes) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) {
            fonts.font_data.insert(name.into(), FontData::from_owned(bytes).into());
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
    };
    load("segoe", "segoeui.ttf", FontFamily::Proportional);
    load("segoe-bold", "seguisb.ttf", FontFamily::Name("bold".into()));
    load("segoe-light", "segoeuil.ttf", FontFamily::Name("light".into()));
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for family in ["bold", "light"] {
        fonts.families.entry(FontFamily::Name(family.into())).or_default().extend(fallback.clone());
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(10.0, 10.0);
        style.interaction.selectable_labels = false;
        let v = &mut style.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.selection.bg_fill = GOLD_DIM;
        v.selection.stroke = Stroke::new(1.0, GOLD);
        v.slider_trailing_fill = true;
        v.extreme_bg_color = CARD;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.inactive.bg_fill = Color32::from_rgb(46, 42, 34);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(34, 31, 27);
        v.widgets.hovered.bg_fill = GOLD;
        v.widgets.active.bg_fill = GOLD_LIGHT;
    });
}

/// Delikatnie jaśniejsza powierzchnia, bez ramki.
pub fn card() -> Frame {
    Frame::new().fill(CARD).corner_radius(CornerRadius::same(16)).inner_margin(Margin::same(22))
}

/// Cienka linia oddzielająca wiersze.
pub fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, LINE);
}

pub fn label(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(color)).wrap())
}

pub fn heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.add_space(14.0);
    label(ui, title, light(34.0), TEXT);
    ui.add_space(-8.0);
    label(ui, subtitle, font(14.0), MUTED);
    ui.add_space(14.0);
}

/// Mała kropka z opisem, np. "Bezpieczne".
pub fn badge(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text.into(), font(12.0), color);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(12.0, 0.0), Sense::hover());
    ui.painter().circle_filled(pos2(rect.left() + 3.0, rect.center().y + 0.5), 2.5, color);
    ui.painter().galley(rect.min + vec2(12.0, 0.0), galley, color);
}

/// Przełącznik włącz/wyłącz.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    let p = ui.painter();
    let base = if response.hovered() { Color32::from_rgb(50, 48, 50) } else { Color32::from_rgb(38, 37, 39) };
    p.rect_filled(rect, CornerRadius::same(11), base.lerp_to_gamma(GOLD, t));
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    p.circle_filled(pos2(x, rect.center().y), 7.5, MUTED.lerp_to_gamma(BG, t));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn button_base(ui: &mut Ui, text: &str, fill: Color32, hover: Color32, ink: Color32, edge: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.into(), bold(13.0), ink);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 36.0, 36.0), Sense::click());
    let t = ui.ctx().animate_bool(response.id, response.hovered());
    // wciśnięcie lekko ściska przycisk, najechanie na złoty daje poświatę
    let rect = if response.is_pointer_button_down_on() { rect.shrink(1.5) } else { rect };
    if fill == GOLD && t > 0.0 {
        let shadow = egui::Shadow { offset: [0, 3], blur: 20, spread: 0, color: GOLD.gamma_multiply(0.35 * t) };
        ui.painter().add(shadow.as_shape(rect, CornerRadius::same(18)));
    }
    ui.painter().rect(rect, CornerRadius::same(18), fill.lerp_to_gamma(hover, t), Stroke::new(1.0, edge), StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn gold_button(ui: &mut Ui, text: &str) -> Response {
    button_base(ui, text, GOLD, GOLD_LIGHT, BG, Color32::TRANSPARENT)
}

pub fn ghost_button(ui: &mut Ui, text: &str) -> Response {
    button_base(ui, text, Color32::TRANSPARENT, CARD_HOVER, TEXT, LINE)
}

/// Wybór jednej z kilku opcji: jedna pigułka z przesuwanym zaznaczeniem.
/// Gdy brakuje miejsca, opcje przechodzą do następnego wiersza. `selected` spoza listy: nic nie zaznaczone.
pub fn segmented(ui: &mut Ui, id: &str, options: &[&str], selected: &mut usize) -> bool {
    let galleys: Vec<_> = options.iter().map(|o| ui.painter().layout_no_wrap(o.to_string(), bold(13.0), Color32::PLACEHOLDER)).collect();
    let room = ui.available_width() - 8.0;
    let (mut x, mut row, mut widest) = (0.0f32, 0, 0.0f32);
    let places: Vec<(f32, usize, f32)> = galleys
        .iter()
        .map(|g| {
            let width = g.size().x + 28.0;
            if x > 0.0 && x + width > room {
                (x, row) = (0.0, row + 1);
            }
            let place = (x, row, width);
            x += width;
            widest = widest.max(x);
            place
        })
        .collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widest + 8.0, 36.0 + row as f32 * 30.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(18), CARD_HOVER);
    let id = ui.scope_id().with(id);
    let mut changed = false;
    let mut cells = Vec::new();
    for (i, (x, row, width)) in places.into_iter().enumerate() {
        let cell = Rect::from_min_size(rect.min + vec2(4.0 + x, 4.0 + row as f32 * 30.0), vec2(width, 28.0));
        let response = ui.interact(cell, id.with(i), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() && *selected != i {
            *selected = i;
            changed = true;
        }
        cells.push((cell, response.hovered()));
    }
    if let Some((target, _)) = cells.get(*selected) {
        let left = ui.ctx().animate_value_with_time(id.with("x"), target.left() - rect.left(), 0.15);
        let top = ui.ctx().animate_value_with_time(id.with("y"), target.top() - rect.top(), 0.15);
        let width = ui.ctx().animate_value_with_time(id.with("w"), target.width(), 0.15);
        let thumb = Rect::from_min_size(rect.min + vec2(left, top), vec2(width, 28.0));
        ui.painter().rect_filled(thumb, CornerRadius::same(14), GOLD);
    }
    for (i, ((cell, hovered), galley)) in cells.into_iter().zip(galleys).enumerate() {
        let ink = if i == *selected { BG } else if hovered { TEXT } else { MUTED };
        ui.painter().galley(cell.center() - galley.size() / 2.0, galley, ink);
    }
    changed
}

/// Wiersz listy jako karta: rozjaśnia się pod myszką, a włączony ma złotą krawędź.
pub fn row_card(ui: &mut Ui, id: &str, active: bool, content: impl FnOnce(&mut Ui)) {
    let background = ui.painter().add(egui::Shape::Noop);
    let inner = Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui);
    });
    let rect = inner.response.rect;
    let id = ui.scope_id().with(("row", id));
    let hover = ui.ctx().animate_bool(id, ui.rect_contains_pointer(rect));
    let lit = ui.ctx().animate_bool(id.with("on"), active);
    let edge = LINE.lerp_to_gamma(GOLD, lit * 0.45 + hover * 0.15);
    let shape = egui::epaint::RectShape::new(rect, CornerRadius::same(14), CARD.lerp_to_gamma(CARD_HOVER, hover), Stroke::new(1.0, edge), StrokeKind::Inside);
    ui.painter().set(background, shape);
}

/// Liczba z jednym miejscem po przecinku, po polsku.
pub fn decimal(value: f32) -> String {
    format!("{value:.1}").replace('.', ",")
}

/// Polska odmiana: 1 gra, 2 gry, 5 gier.
pub fn plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    if n == 1 {
        one
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        few
    } else {
        many
    }
}

pub fn centered_text(p: &egui::Painter, pos: Pos2, text: &str, font: FontId, color: Color32) {
    p.text(pos, Align2::CENTER_CENTER, text, font, color);
}

#[cfg(test)]
mod tests {
    #[test]
    fn polish_plurals() {
        let word = |n| super::plural(n, "gra", "gry", "gier");
        assert_eq!([1, 2, 5, 12, 22, 25].map(word), ["gra", "gry", "gier", "gier", "gry", "gier"]);
    }
}
