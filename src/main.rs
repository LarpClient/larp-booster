//! Larp Booster (beta): boosty do gier, tweaki Windowsa i overlay.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bench;
mod firmware;
mod fx;
mod disks;
mod games;
mod guides;
mod hardware;
mod history;
mod icons;
mod live;
mod nvml;
mod overlay_window;
mod pages;
mod picture;
mod processes;
mod reg;
mod startup;
mod store;
mod system;
mod theme;
mod toast;
mod tools;
mod tray;
mod tweaks;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, Align2, Color32, CornerRadius, CursorIcon, Frame, Rect, Response, Sense, Stroke, Ui, ViewportCommand, pos2, vec2};
use theme::*;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW, FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow};
use windows::core::w;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Home,
    Games,
    Boost,
    Overlay,
    Picture,
    Pc,
    Test,
    Graphs,
    Bios,
    Tweaks,
    Startup,
    Tools,
}

/// Menu boczne: nagłówki grup i strony.
const NAV: [(&str, &[(Page, &str)]); 4] = [
    ("", &[(Page::Home, "Start")]),
    ("Granie", &[(Page::Games, "Gry"), (Page::Boost, "Boosty"), (Page::Overlay, "Overlay"), (Page::Picture, "Obraz")]),
    ("Komputer", &[(Page::Pc, "Mój PC"), (Page::Test, "Test komputera"), (Page::Graphs, "Wykresy"), (Page::Bios, "BIOS")]),
    ("Windows", &[(Page::Tweaks, "Tweaki"), (Page::Startup, "Autostart"), (Page::Tools, "Narzędzia")]),
];

const SIDEBAR: f32 = 204.0;
/// Pasek do przeciągania okna z przyciskami po prawej.
const STRIP: f32 = 42.0;

/// Najszersza kolumna treści; na dużym ekranie zostaje wyśrodkowana.
const COLUMN: f32 = 940.0;

/// Wynik pracy w tle: komunikaty, błędy i świeży stan systemu.
type Done = (Vec<String>, Vec<String>, pages::tweaks::Snapshot);
/// Skan przy starcie: podzespoły, płyta i rozmiar BAR1.
type Hardware = (hardware::Pc, firmware::Firmware, Option<u64>);

pub struct App {
    page: Page,
    pub games: Vec<games::Game>,
    scanning: Option<Receiver<Vec<games::Game>>>,
    pub pc: Option<hardware::Pc>,
    loading_pc: Option<Receiver<Hardware>>,
    pub firmware: Option<firmware::Firmware>,
    /// okno pamięci karty; 256 MB oznacza brak Resizable BAR
    pub bar1_mb: Option<u64>,
    job: Option<Receiver<Done>>,
    pub toasts: toast::Toasts,
    /// trwa zmiana zlecona przez użytkownika (a nie zwykły odczyt)
    working: bool,
    pub monitor: live::Monitor,
    pub home: pages::home::State,
    /// kopia `is_busy()` na czas rysowania, gdy `App` jest częściowo pożyczony
    pub busy_now: bool,
    pub startup: Vec<startup::Entry>,
    pub history: history::History,
    pub picture: picture::Settings,
    pub picture_error: Option<String>,
    pub nvidia: bool,
    pub programs: Vec<processes::Program>,
    /// świąteczny wystrój
    pub festive: bool,
    last_page: Page,
    page_since: f64,
    /// ile sekund temu otwarto obecną zakładkę (do animacji)
    pub page_age: f32,
    pub boost: pages::boost::State,
    pub tweaks: pages::tweaks::State,
    pub overlay: pages::overlay::State,
    pub library: pages::library::State,
    pub bios: pages::bios::State,
    pub graphs: pages::graphs::State,
    pub test: pages::test::State,
    pub tools: pages::tools::State,
    /// `--shot plik.png`: zrzut okna i wyjście (do sprawdzania wyglądu)
    pub shot: Option<PathBuf>,
    /// ile sekund czekać ze zrzutem po wczytaniu
    shot_delay: f64,
    /// przewinięcie strony na zrzucie (strony dłuższe niż ekran)
    shot_scroll: Option<f32>,
    ready_at: Option<f64>,
}

impl App {
    pub fn go(&mut self, page: Page) {
        if page != self.page {
            self.tools.leave();
        }
        self.page = page;
        // nakładka dopisuje wyniki w tle
        self.history = history::History::load();
        if page == Page::Pc {
            self.programs = processes::heavy();
        }
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning.is_some()
    }

    pub fn scan(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(games::detect());
            ctx.request_repaint();
        });
        self.scanning = Some(rx);
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// Zmiany w systemie idą w tle: UAC i powercfg potrafią chwilę trwać.
    pub fn run(&mut self, ctx: &egui::Context, changes: Vec<system::Change>) {
        if self.is_busy() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        self.working = !changes.is_empty();
        std::thread::spawn(move || {
            let (notes, errors) = system::apply(changes);
            let _ = tx.send((notes, errors, pages::tweaks::read_system()));
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    pub fn set_overlay(&mut self, on: bool) {
        self.overlay.running = on;
        self.overlay.save();
        if on {
            overlay_window::start();
            // o administratora prosi aplikacja na wierzchu, żeby okienko nie schowało się na pasku
            if self.overlay.needs_frames() {
                live::start_fps_helper();
            }
        }
    }

    /// Zapisuje i nakłada ustawienia obrazu (w trybie „tylko w grach” robi to nakładka).
    pub fn apply_picture(&mut self) {
        self.picture.save();
        self.picture_error = self.picture.apply(self.picture.active && !self.picture.only_games).err();
    }

    fn receive(&mut self) {
        if let Some(found) = self.scanning.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.games = found;
            self.scanning = None;
        }
        if let Some((pc, firmware, bar1)) = self.loading_pc.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.pc, self.firmware, self.bar1_mb) = (Some(pc), Some(firmware), bar1);
            self.loading_pc = None;
        }
        match self.job.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok((notes, errors, state))) => {
                notes.into_iter().for_each(|n| self.toasts.ok(n));
                errors.into_iter().for_each(|e| self.toasts.warn(e));
                self.tweaks.update(state);
                self.boost.refresh();
                self.startup = startup::list();
                self.tools.changed();
                (self.job, self.working) = (None, false);
            }
            // wątek padł: nie zostawiamy aplikacji na zawsze w „Pracuję”
            Some(Err(TryRecvError::Disconnected)) => {
                self.toasts.warn("Coś poszło nie tak przy tej zmianie. Spróbuj jeszcze raz.");
                (self.job, self.working) = (None, false);
            }
            _ => {}
        }
    }

    /// Skan sprzętu i odczyt stanu tweaków przy starcie.
    fn load_system(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let card = nvml::Nvml::open().and_then(|n| n.bar1_mb());
            let _ = tx.send((hardware::scan(), firmware::read(), card));
            repaint.request_repaint();
        });
        self.loading_pc = Some(rx);
        self.run(ctx, Vec::new());
    }

    /// Menu po lewej: logo, strony w grupach i włącznik wystroju.
    fn sidebar(&mut self, ui: &mut Ui, rect: Rect) {
        let drag = ui.interact(rect, ui.scope_id().with("side"), Sense::click_and_drag());
        drag_window(ui, &drag);
        let p = ui.painter().clone();
        p.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(70));
        p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, LINE));

        let diamond = pos2(rect.left() + 28.0, rect.top() + 36.0);
        let points = [vec2(0.0, -7.0), vec2(7.0, 0.0), vec2(0.0, 7.0), vec2(-7.0, 0.0)].map(|d| diamond + d);
        p.add(egui::Shape::convex_polygon(points.to_vec(), GOLD, Stroke::NONE));
        if self.festive {
            fx::santa_hat(&p, diamond - vec2(0.0, 7.0));
        }
        let brand = p.text(pos2(rect.left() + 46.0, diamond.y), Align2::LEFT_CENTER, "LARP", bold(14.0), TEXT);
        p.text(pos2(brand.right() + 6.0, diamond.y), Align2::LEFT_CENTER, "BOOSTER", light(14.0), GOLD);

        let mut y = rect.top() + 68.0;
        for (group, items) in NAV {
            if !group.is_empty() {
                p.text(pos2(rect.left() + 22.0, y + 14.0), Align2::LEFT_CENTER, group, bold(11.5), MUTED.gamma_multiply(0.75));
                y += 26.0;
            }
            for &(page, name) in items {
                let item = Rect::from_min_size(pos2(rect.left() + 10.0, y), vec2(rect.width() - 20.0, 31.0));
                y += 32.0;
                let response = ui.interact(item, ui.scope_id().with(name), Sense::click());
                let active = self.page == page;
                let lit = ui.ctx().animate_bool(response.id, active);
                let hover = ui.ctx().animate_bool(response.id.with("hover"), response.hovered() && !active);
                if lit > 0.0 || hover > 0.0 {
                    p.rect_filled(item, CornerRadius::same(10), CARD_HOVER.gamma_multiply(lit.max(hover * 0.6)));
                }
                if lit > 0.0 {
                    let bar = Rect::from_center_size(pos2(item.left() + 1.5, item.center().y), vec2(3.0, 16.0 * lit));
                    p.rect_filled(bar, CornerRadius::same(1), GOLD);
                }
                let bright = active || response.hovered();
                icons::draw(&p, pos2(item.left() + 22.0, item.center().y), page, if active { GOLD_LIGHT } else if bright { TEXT } else { MUTED });
                p.text(pos2(item.left() + 42.0, item.center().y), Align2::LEFT_CENTER, name, bold(13.5), if bright { TEXT } else { MUTED });
                // kropka: coś tu działa w tle
                let running = match page {
                    Page::Graphs => self.monitor.recorded().is_some(),
                    Page::Tools => self.tools.counting_down(),
                    _ => false,
                };
                if running {
                    p.circle_filled(pos2(item.right() - 14.0, item.center().y), 3.5, WARN);
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.go(page);
                }
            }
            y += 6.0;
        }

        // przycisk ze śnieżynką włącza i wyłącza wystrój
        let festive = Rect::from_min_size(pos2(rect.left() + 10.0, rect.bottom() - 42.0), vec2(rect.width() - 20.0, 31.0));
        let response = ui.interact(festive, ui.scope_id().with("festive"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let ink = if self.festive { GOLD_LIGHT } else if response.hovered() { TEXT } else { MUTED };
        fx::flake(&p, pos2(festive.left() + 22.0, festive.center().y), ink);
        let text = if self.festive { "Wystrój świąteczny" } else { "Włącz wystrój" };
        p.text(pos2(festive.left() + 42.0, festive.center().y), Align2::LEFT_CENTER, text, font(12.5), if response.hovered() { TEXT } else { MUTED });
        if response.clicked() {
            self.festive = !self.festive;
            fx::save_festive(self.festive);
        }
    }

    /// Górny pasek nad treścią: przeciąganie okna i jego przyciski.
    fn window_bar(&mut self, ui: &mut Ui, area: Rect) {
        let strip = Rect::from_min_size(area.min, vec2(area.width(), STRIP));
        let drag = ui.interact(strip, ui.scope_id().with("strip"), Sense::click_and_drag());
        drag_window(ui, &drag);
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        // zamknij, powiększ, zminimalizuj (od prawej)
        for i in 0..3 {
            let button = Rect::from_min_size(pos2(area.right() - 46.0 * (i as f32 + 1.0), area.top()), vec2(46.0, 38.0));
            let response = ui.interact(button, ui.scope_id().with(("window", i)), Sense::click());
            let hovered = response.hovered();
            let p = ui.painter();
            if hovered {
                let fill = if i == 0 { Color32::from_rgb(196, 43, 28) } else { CARD_HOVER };
                p.rect_filled(button.shrink2(vec2(4.0, 4.0)), CornerRadius::same(8), fill);
            }
            let c = button.center();
            let s = Stroke::new(1.0, if hovered { TEXT } else { MUTED });
            match i {
                0 => {
                    p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], s);
                    p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], s);
                }
                1 => {
                    p.rect_stroke(Rect::from_center_size(c, vec2(10.0, 10.0)), CornerRadius::same(2), s, egui::StrokeKind::Middle);
                }
                _ => {
                    p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], s);
                }
            }
            if response.clicked() {
                ui.ctx().send_viewport_cmd(match i {
                    0 => ViewportCommand::Close,
                    1 => ViewportCommand::Maximized(!maximized),
                    _ => ViewportCommand::Minimized(true),
                });
            }
        }
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        if self.shot.is_none() {
            return;
        }
        ctx.request_repaint();
        // czekamy, aż skończy się odczyt systemu, i jeszcze chwilę na animacje
        let now = ctx.input(|i| i.time);
        if self.job.is_none() && self.loading_pc.is_none() && self.scanning.is_none() && !self.test.busy() && self.ready_at.is_none() {
            self.ready_at = Some(now + self.shot_delay);
        }
        if self.ready_at.is_none_or(|at| now < at) {
            return;
        }
        self.ready_at = Some(f64::MAX);
        let path = self.shot.clone().unwrap_or_default();
        let window = ctx.clone();
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |image| {
            let [w, h] = image.resolution();
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b(), 255]).collect();
            let _ = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8);
            window.send_viewport_cmd(ViewportCommand::Close);
        })));
    }
}

/// Przeciąganie za pasek i podwójne kliknięcie, jak w zwykłym oknie.
fn drag_window(ui: &Ui, drag: &Response) {
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
}

/// Okno bez ramki systemowej: rozciąganie za krawędzie.
fn resize_edges(ctx: &egui::Context) {
    use egui::ResizeDirection as D;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let rect = ctx.content_rect();
    let edge = 5.0;
    let (l, r) = (pos.x < rect.left() + edge, pos.x > rect.right() - edge);
    let (t, b) = (pos.y < rect.top() + edge, pos.y > rect.bottom() - edge);
    let (direction, cursor) = match (l, r, t, b) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNorthWest),
        (_, true, true, _) => (D::NorthEast, CursorIcon::ResizeNorthEast),
        (true, _, _, true) => (D::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (D::West, CursorIcon::ResizeWest),
        (_, true, ..) => (D::East, CursorIcon::ResizeEast),
        (_, _, true, _) => (D::North, CursorIcon::ResizeNorth),
        (_, _, _, true) => (D::South, CursorIcon::ResizeSouth),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        // „zamknij” tylko chowa okno do ikony przy zegarze
        if self.shot.is_none() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.tools.leave();
            pages::test::leave(self);
            self.monitor.watch(false);
            tray::hide();
            return;
        }
        if tray::hidden() {
            self.monitor.watch(false);
            return;
        }
        if tray::overlay_was_turned_off() {
            self.overlay.running = false;
        }
        self.receive();
        if self.tools.testing_pixels() {
            egui::CentralPanel::default().frame(Frame::new()).show(root, |ui| pages::tools::pixel_test(self, ui));
            return;
        }

        egui::CentralPanel::default().frame(Frame::new().fill(BG)).show(root, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let window = ui.max_rect();
            fx::warm_glow(ui.painter(), window);
            let split = window.left() + SIDEBAR;
            let main = Rect::from_min_max(pos2(split, window.top()), window.max);
            self.sidebar(ui, Rect::from_min_max(window.min, pos2(split, window.bottom())));
            self.window_bar(ui, main);
            let bar_bottom = window.top() + STRIP;
            let top = bar_bottom + if self.festive { 18.0 } else { 0.0 };

            let now = ctx.input(|i| i.time);
            if self.page != self.last_page {
                self.last_page = self.page;
                self.page_since = now;
            }
            self.page_age = (now - self.page_since) as f32;
            // nowa zakładka wjeżdża od dołu i się rozjaśnia
            let appear = fx::ease(self.page_age / 0.35);
            if appear < 1.0 {
                ctx.request_repaint();
            }

            let mut side = 0.0;
            let content = Rect::from_min_max(pos2(split + 1.0, top), window.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                ui.set_clip_rect(content);
                let mut scroll = egui::ScrollArea::vertical().id_salt(self.page as u8).auto_shrink(false);
                if let Some(offset) = self.shot_scroll {
                    scroll = scroll.vertical_scroll_offset(offset);
                }
                scroll.show(ui, |ui| {
                    let width = (ui.available_width() - 56.0).min(COLUMN);
                    side = (ui.available_width() - width) / 2.0;
                    let area = ui.available_rect_before_wrap().shrink2(vec2(side, 0.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                        ui.set_width(width);
                        ui.multiply_opacity(appear);
                        ui.add_space(2.0 + (1.0 - appear) * 22.0);
                        match self.page {
                            Page::Home => pages::home::show(self, ui),
                            Page::Games => pages::library::show(self, ui),
                            Page::Boost => pages::boost::show(self, ui),
                            Page::Overlay => pages::overlay::show(self, ui),
                            Page::Picture => pages::picture::show(self, ui),
                            Page::Pc => pages::pc::show(self, ui),
                            Page::Test => pages::test::show(self, ui),
                            Page::Graphs => pages::graphs::show(self, ui),
                            Page::Bios => pages::bios::show(self, ui),
                            Page::Tweaks => pages::tweaks::show(self, ui),
                            Page::Startup => pages::startup::show(self, ui),
                            Page::Tools => pages::tools::show(self, ui),
                        }
                        ui.add_space(56.0);
                    });
                });
            });

            if self.festive {
                let time = ctx.input(|i| i.time);
                fx::garland(ui.painter(), main.left(), main.right(), bar_bottom, time);
                fx::ground(ui.painter(), main, side, time);
            }
        });

        if self.festive && !fx::minimized(&ctx) {
            fx::snow(&ctx);
            // w tle śnieg stoi (nie zabieramy mocy grze); 30 klatek na sekundę w zupełności wystarcza
            if fx::animating(&ctx) {
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
        }

        pages::test::tick(self, &ctx);
        self.toasts.show(&ctx, self.working);
        self.monitor.watch(!fx::minimized(&ctx));
        resize_edges(&ctx);
        self.screenshot(&ctx);
    }
}

/// Druga kopia aplikacji tylko wyciąga na wierzch tę, która już działa.
fn already_running() -> bool {
    unsafe {
        // uchwytu celowo nie zamykamy: ma żyć tak długo jak proces
        let _lock = CreateMutexW(None, false, w!("Local\\LarpBoosterApp"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        if let Ok(window) = FindWindowW(None, w!("Larp Booster")) {
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = SetForegroundWindow(window);
        }
        true
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // uruchomione z uprawnieniami administratora tylko po to, żeby coś ustawić
    if args.first().is_some_and(|a| a == "--admin") {
        std::process::exit(system::run_elevated(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "--fps") {
        live::fps_helper();
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--overlay") {
        let test = args.iter().any(|a| a == "--test");
        let shot = args.iter().position(|a| a == "--shot").and_then(|i| args.get(i + 1)).map(PathBuf::from);
        overlay_window::run(test, shot);
        return Ok(());
    }
    // sam odczyt: sprzęt i stan tweaków (do sprawdzania)
    if args.first().is_some_and(|a| a == "--dump") {
        let pc = hardware::scan();
        println!(
            "{} | {} rdzeni / {} watkow | hybrid {} | {} GB | {:?} | {}x{} {}/{} Hz | laptop {}",
            pc.cpu, pc.cores, pc.threads, pc.hybrid, pc.ram_gb, pc.gpus, pc.width, pc.height, pc.hz, pc.max_hz, pc.laptop
        );
        println!("sli: {}", pc.sli);
        for d in &pc.disks {
            println!("dysk: {} | {} | {} | {} GB | {:?}", d.name, d.kind(), d.bus, d.size_gb, d.volumes);
        }
        println!("nvidia vibrance: {:?}", picture::Nvidia::open().and_then(|n| n.level()));
        for t in tweaks::TWEAKS {
            println!("{} {}", t.id, tweaks::is_on(t));
        }
        let history = history::History::load();
        for game in games::detect() {
            let exe = games::executables(&game.name, &game.path, history.main_exe(&game.path)).into_iter().next();
            println!("{} -> {}", game.name, exe.map_or("?".into(), |e| e.strip_prefix(&game.path).unwrap_or(&e).display().to_string()));
        }
        return Ok(());
    }
    let shot = args.iter().position(|a| a == "--shot").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str);
    let page = match value("--page") {
        Some("games") => Page::Games,
        Some("boost") => Page::Boost,
        Some("tweaks") => Page::Tweaks,
        Some("pc") => Page::Pc,
        Some("picture") => Page::Picture,
        Some("startup") => Page::Startup,
        Some("overlay") => Page::Overlay,
        Some("test") => Page::Test,
        Some("graphs") => Page::Graphs,
        Some("bios") => Page::Bios,
        Some("tools") => Page::Tools,
        _ => Page::Home,
    };
    let height: Option<f32> = value("--height").and_then(|v| v.parse().ok());
    let shot_delay: f64 = value("--wait").and_then(|v| v.parse().ok()).unwrap_or(3.5);
    let width: Option<f32> = value("--width").and_then(|v| v.parse().ok());
    let shot_scroll: Option<f32> = value("--scroll").and_then(|v| v.parse().ok());
    // cała aplikacja działa jako administrator: jedno pytanie na starcie, potem już żadnych
    if shot.is_none() && !system::elevated() {
        if !system::relaunch_as_admin(&args) {
            unsafe {
                MessageBoxW(
                    None,
                    w!("Larp Booster musi działać jako administrator.\nUruchom go jeszcze raz i kliknij „Tak” w okienku Windowsa."),
                    w!("Larp Booster"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        return Ok(());
    }
    if shot.is_none() && already_running() {
        return Ok(());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Larp Booster")
        .with_inner_size([1200.0, 760.0])
        .with_min_inner_size([1000.0, 620.0])
        .with_decorations(false);
    // zrzut do sprawdzania: okno poza ekranem, nie zabiera klawiatury ani myszki
    if shot.is_some() {
        viewport = viewport
            .with_title("Larp Booster (zrzut)")
            .with_inner_size([width.unwrap_or(1200.0), height.unwrap_or(760.0)])
            .with_position([-4000.0, 0.0])
            .with_active(false)
            .with_mouse_passthrough(true)
            .with_taskbar(false);
    }
    let options = eframe::NativeOptions { viewport, centered: shot.is_none(), ..Default::default() };
    eframe::run_native(
        "Larp Booster",
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            let mut app = App {
                page,
                games: Vec::new(),
                scanning: None,
                pc: None,
                loading_pc: None,
                firmware: None,
                bar1_mb: None,
                job: None,
                toasts: Default::default(),
                working: false,
                monitor: live::Monitor::start(),
                home: Default::default(),
                busy_now: false,
                startup: startup::list(),
                history: history::History::load(),
                picture: picture::Settings::load(),
                picture_error: None,
                nvidia: pages::picture::has_nvidia(),
                programs: processes::heavy(),
                festive: fx::load_festive(),
                last_page: page,
                page_since: 0.0,
                page_age: 0.0,
                boost: Default::default(),
                tweaks: Default::default(),
                overlay: pages::overlay::State::load(),
                library: Default::default(),
                bios: Default::default(),
                graphs: Default::default(),
                test: Default::default(),
                tools: Default::default(),
                shot,
                shot_delay,
                shot_scroll,
                ready_at: None,
            };
            if app.shot.is_none() {
                tray::start(cc.egui_ctx.clone());
            }
            // zrzut strony testu ma pokazać wyniki
            app.test.auto = app.shot.is_some() && page == Page::Test;
            app.scan(&cc.egui_ctx);
            if let Some(game) = std::env::args().skip_while(|a| a != "--game").nth(1) {
                app.boost.game = game;
            }
            // po restarcie komputera obraz wraca do domyślnego, więc nakładamy go ponownie
            if app.shot.is_none() {
                app.picture.refresh_base();
                app.picture.save();
                if app.picture.active && !app.picture.only_games {
                    app.picture_error = app.picture.apply(true).err();
                }
            }
            app.load_system(&cc.egui_ctx);
            // nakładka była włączona, a jej proces już nie żyje
            if app.overlay.running && app.shot.is_none() {
                overlay_window::start();
                if app.overlay.needs_frames() && !live::fps_helper_running() {
                    live::start_fps_helper();
                }
            }
            Ok(Box::new(app))
        }),
    )
}
