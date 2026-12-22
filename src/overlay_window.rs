//! Nakładka nad grą: osobny proces ze zwykłymi oknami warstwowymi, przez które przechodzą kliknięcia.
//!
//! Obraz składamy sami (GDI + kanał alfa) i oddajemy przez `UpdateLayeredWindow`;
//! okno OpenGL z przezroczystością potrafiło nie pokazać na ekranie nic.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_SEMIBOLD,
    GdiFlush, GetTextExtentPoint32W, HBITMAP, HDC, HFONT, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    TextOutW,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics, HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WM_HOTKEY, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::history::History;
use crate::live;
use crate::pages::overlay::{GRAPH_HEIGHT, GRAPH_WIDTH, NAMES, State, TEMPERATURE, graph_top};
use crate::picture;

/// Uruchamia proces nakładki (druga kopia sama się zamknie).
pub fn start() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--overlay").spawn();
    }
}

/// Bitmapa 32-bit (BGRA, alfa przemnożona) z własnym kontekstem GDI.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Option<Canvas> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // ujemna wysokość: pierwszy wiersz u góry
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            SelectObject(dc, bitmap.into());
            Some(Canvas { dc, bitmap, bits: bits.cast(), w, h })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        // bufor DIB ma dokładnie w*h pikseli i żyje tak długo jak `self`
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

fn font(px: f32) -> HFONT {
    unsafe {
        CreateFontW(
            -(px.round() as i32), 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, w!("Segoe UI"),
        )
    }
}

fn measure(dc: HDC, font: HFONT, text: &[u16]) -> SIZE {
    let mut size = SIZE::default();
    unsafe {
        SelectObject(dc, font.into());
        let _ = GetTextExtentPoint32W(dc, text, &mut size);
    }
    size
}

fn argb(a: u32, r: u32, g: u32, b: u32) -> u32 {
    // alfa przemnożona, tak chce UpdateLayeredWindow
    (a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255)
}

struct Cell {
    name: Vec<u16>,
    value: Vec<u16>,
    name_size: SIZE,
    value_size: SIZE,
    /// na czerwono
    warn: bool,
}

/// Dorysowuje wykres liniowy z lekkim wypełnieniem w podanym prostokącie (piksele, alfa przemnożona).
fn graph(out: &mut [u32], canvas_width: i32, area: (i32, i32, i32, i32), values: &VecDeque<f32>, top: f32, ink: (u32, u32, u32)) {
    let (left, up, width, height) = area;
    if values.len() < 2 || width < 2 || height < 2 || top <= 0.0 {
        return;
    }
    // najnowsza próbka zawsze przy prawej krawędzi
    let step = width as f32 / 59.0;
    let first = width as f32 - step * (values.len() - 1) as f32;
    let y_at = |x: f32| -> Option<f32> {
        let position = (x - first) / step;
        if position < 0.0 {
            return None;
        }
        let i = (position as usize).min(values.len() - 2);
        let t = (position - i as f32).clamp(0.0, 1.0);
        let value = values[i] + (values[i + 1] - values[i]) * t;
        Some((1.0 - (value / top).clamp(0.0, 1.0)) * (height - 2) as f32 + 1.0)
    };
    for col in 0..width {
        let (Some(a), Some(b)) = (y_at(col as f32), y_at(col as f32 + 1.0)) else { continue };
        let (high, low) = (a.min(b) - 0.8, a.max(b) + 0.8);
        for row in 0..height {
            let middle = row as f32 + 0.5;
            let line = (middle - high + 0.5).clamp(0.0, 1.0) * (low - middle + 0.5).clamp(0.0, 1.0);
            let fill = if middle > low { 0.16 } else { 0.0 };
            let cover = (line + fill).min(1.0);
            if cover <= 0.0 {
                continue;
            }
            let i = ((up + row) * canvas_width + left + col) as usize;
            let Some(pixel) = out.get_mut(i) else { continue };
            // nakładanie na istniejące tło (obie warstwy z przemnożoną alfą)
            let alpha = (cover * 255.0) as u32;
            let keep = 255 - alpha;
            let mix = |new: u32, old: u32| new * alpha / 255 + old * keep / 255;
            let old = *pixel;
            *pixel = (mix(255, old >> 24) << 24)
                | (mix(ink.0, old >> 16 & 0xFF) << 16)
                | (mix(ink.1, old >> 8 & 0xFF) << 8)
                | mix(ink.2, old & 0xFF);
        }
    }
}

/// Panel z odczytami jako gotowa bitmapa.
fn panel(state: &State, values: &[String; 10], hot: bool, line_data: Option<&VecDeque<f32>>, dpi: f32) -> Option<Canvas> {
    let k = state.scale * dpi;
    let (small, big) = (font(12.0 * k), font(17.0 * k));
    let probe = Canvas::new(1, 1)?;
    let cells: Vec<Cell> = state
        .shown(hot)
        .map(|i| {
            let name: Vec<u16> = NAMES[i].encode_utf16().collect();
            let value: Vec<u16> = values[i].encode_utf16().collect();
            let (name_size, value_size) = (measure(probe.dc, small, &name), measure(probe.dc, big, &value));
            Cell { name, value, name_size, value_size, warn: i == TEMPERATURE && hot && state.alarm }
        })
        .collect();

    let px = |v: f32| (v * k).round() as i32;
    let (pad_x, pad_y, gap, between, line) = (px(10.0), px(6.0), px(6.0), px(16.0), px(22.0));
    let widths: Vec<i32> = cells.iter().map(|c| c.name_size.cx + gap + c.value_size.cx).collect();
    let (mut w, mut h) = if state.column {
        (widths.iter().copied().max().unwrap_or(0), line * cells.len() as i32)
    } else {
        (widths.iter().sum::<i32>() + between * (cells.len() as i32 - 1).max(0), line * (cells.len() as i32).min(1))
    };
    let graph_height = if state.graph > 0 { px(GRAPH_HEIGHT) } else { 0 };
    if state.graph > 0 {
        w = w.max(px(GRAPH_WIDTH));
        h += graph_height;
    }
    let wanted = !cells.is_empty() || state.graph > 0;
    let result = wanted.then(|| Canvas::new(w + 2 * pad_x, h + 2 * pad_y)).flatten().and_then(|mut canvas| {
        // prostokąty (x od, x do, y od, y do) z czerwonym tekstem
        let mut red: Vec<(i32, i32, i32, i32)> = Vec::new();
        // tekst rysujemy biało na czarnej masce; jasność piksela to jego krycie
        let mut names = Canvas::new(canvas.w, canvas.h)?;
        let mut numbers = Canvas::new(canvas.w, canvas.h)?;
        unsafe {
            for (mask, font) in [(&names, small), (&numbers, big)] {
                SelectObject(mask.dc, font.into());
                SetBkMode(mask.dc, TRANSPARENT);
                SetTextColor(mask.dc, COLORREF(0x00FF_FFFF));
            }
            let (mut x, mut y) = (pad_x, pad_y);
            for (cell, width) in cells.iter().zip(&widths) {
                let _ = TextOutW(names.dc, x, y + (line - cell.name_size.cy) / 2, &cell.name);
                let _ = TextOutW(numbers.dc, x + cell.name_size.cx + gap, y + (line - cell.value_size.cy) / 2, &cell.value);
                if cell.warn {
                    red.push((x, x + width, y, y + line));
                }
                if state.column {
                    y += line;
                } else {
                    x += width + between;
                }
            }
        }

        let ink = state.ink();
        let back = (state.opacity * 230.0) as u32;
        let radius = 8.0 * dpi;
        let (cw, ch) = (canvas.w, canvas.h);
        let (names, numbers) = (names.pixels(), numbers.pixels());
        let out = canvas.pixels();
        for row in 0..ch {
            for col in 0..cw {
                let i = (row * cw + col) as usize;
                // zaokrąglone rogi tła
                let dx = (radius - (col.min(cw - 1 - col) as f32 + 0.5)).max(0.0);
                let dy = (radius - (row.min(ch - 1 - row) as f32 + 0.5)).max(0.0);
                let inside = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                let ground = (back as f32 * inside) as u32;
                // etykiety przygaszone, liczby w pełnym kolorze
                let text = ((names[i] >> 8 & 0xFF) * 170 / 255).max(numbers[i] >> 8 & 0xFF);
                let alpha = text + ground * (255 - text) / 255;
                let warn = red.iter().any(|r| col >= r.0 && col < r.1 && row >= r.2 && row < r.3);
                let (r, g, b) = if warn { (255, 90, 80) } else { (ink.r(), ink.g(), ink.b()) };
                let channel = |c: u8| u32::from(c) * text / 255;
                out[i] = (alpha << 24) | (channel(r) << 16) | (channel(g) << 8) | channel(b);
            }
        }
        if let Some(values) = line_data.filter(|_| state.graph > 0) {
            let area = (pad_x, ch - pad_y - graph_height + px(3.0), cw - 2 * pad_x, graph_height - px(3.0));
            graph(out, cw, area, values, graph_top(state.graph, values), (u32::from(ink.r()), u32::from(ink.g()), u32::from(ink.b())));
        }
        Some(canvas)
    });
    unsafe {
        let _ = DeleteObject(small.into());
        let _ = DeleteObject(big.into());
    }
    result
}

fn crosshair(state: &State, dpi: f32) -> Option<Canvas> {
    let side = ((28.0 * state.size.max(1.0)) * dpi).round() as i32 + 4;
    let mut canvas = Canvas::new(side, side)?;
    let ink = state.ink();
    let (r, g, b) = (u32::from(ink.r()), u32::from(ink.g()), u32::from(ink.b()));
    let center = side as f32 / 2.0;
    let half = dpi.max(1.0);
    let arms = state.arms().map(|(from, to)| (from * dpi, to * dpi));
    let dot = state.dot().map(|radius| radius * dpi);
    let ring = state.ring().map(|radius| radius * dpi);
    let pixels = canvas.pixels();
    for row in 0..side {
        for col in 0..side {
            let (x, y) = (col as f32 + 0.5 - center, row as f32 + 0.5 - center);
            let distance = (x * x + y * y).sqrt();
            // ile piksela pokrywa dany element (0..1)
            let cover = |d: f32| d.clamp(0.0, 1.0);
            let bar = |along: f32, across: f32, (from, to): (f32, f32)| {
                cover(half - across.abs() + 0.5) * cover(along.abs() - from + 0.5) * cover(to - along.abs() + 0.5)
            };
            let mut a = 0.0f32;
            if let Some(arms) = arms {
                a = a.max(bar(x, y, arms)).max(bar(y, x, arms));
            }
            if let Some(radius) = dot {
                a = a.max(cover(radius - distance + 0.5));
            }
            if let Some(radius) = ring {
                a = a.max(cover(half - (distance - radius).abs() + 0.5));
            }
            pixels[(row * side + col) as usize] = argb((a * 255.0) as u32, r, g, b);
        }
    }
    Some(canvas)
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

const CLASS: PCWSTR = w!("LarpBoosterOverlay");

fn window() -> Option<HWND> {
    unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("Larp Booster overlay"),
            WS_POPUP,
            0, 0, 1, 1,
            None, None, None, None,
        )
        .ok()
    }
}

/// Pokazuje bitmapę w oknie; `None` chowa okno.
fn present(hwnd: HWND, content: Option<(&Canvas, POINT)>) {
    unsafe {
        let Some((canvas, at)) = content else {
            let _ = ShowWindow(hwnd, SW_HIDE);
            return;
        };
        let size = SIZE { cx: canvas.w, cy: canvas.h };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            BlendFlags: 0,
        };
        let _ = UpdateLayeredWindow(
            hwnd, None, Some(&at), Some(&size), Some(canvas.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        // gra potrafi przykryć okno „zawsze na wierzchu”
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

fn save(canvas: &mut Canvas, path: &Path) {
    let (w, h) = (canvas.w as u32, canvas.h as u32);
    let bytes: Vec<u8> = canvas
        .pixels()
        .iter()
        .flat_map(|&p| {
            let a = p >> 24;
            let un = |c: u32| (c & 0xFF).saturating_mul(255).checked_div(a).unwrap_or(0).min(255) as u8;
            [un(p >> 16), un(p >> 8), un(p), a as u8]
        })
        .collect();
    let _ = image::save_buffer(path, &bytes, w, h, image::ColorType::Rgba8);
}

/// `test`: pokaż przez 8 sekund bez względu na ustawienia; `shot`: zapisz panel do pliku.
pub fn run(test: bool, shot: Option<PathBuf>) {
    // tylko jedna nakładka naraz
    let _guard = if test {
        None
    } else {
        let Some(guard) = live::single_overlay() else { return };
        Some(guard)
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&class);
    }
    let dpi = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let (Some(info), Some(aim)) = (window(), window()) else { return };
    let readings = live::Readings::start();
    let mut fps = live::FpsReader::new();
    let started = Instant::now();
    let mut history = History::load();
    let mut hidden = false;
    let (mut sampled, mut saved) = (Instant::now(), Instant::now());
    let mut unsaved = false;
    let mut pictured = false;
    let mut saturation = picture::Saturation::new();
    let mut frame_line: VecDeque<f32> = VecDeque::new();
    if !test {
        unsafe {
            let _ = RegisterHotKey(None, 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, u32::from(b'O'));
        }
    }

    let mut state = State::load();
    loop {
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_HOTKEY {
                    hidden = !hidden;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        // plik może akurat być w trakcie podmiany; wtedy zostają poprzednie ustawienia
        if let Some(fresh) = State::try_load() {
            state = fresh;
        }
        if !state.running && !test {
            if unsaved {
                history.save();
            }
            if pictured {
                let settings = picture::Settings::load();
                if settings.only_games {
                    let _ = settings.apply(false);
                }
            }
            return;
        }
        if !test {
            // gry i restart sterownika potrafią zresetować obraz, więc pilnujemy go na bieżąco
            let settings = picture::Settings::load();
            let on = settings.active && (!settings.only_games || live::fullscreen_app().is_some());
            saturation.set(if on { settings.extra } else { 1.0 });
            if settings.active {
                let _ = settings.apply(on);
                pictured = true;
            }
        }
        let Some(mut now) = readings.now() else { return };
        let frames = fps.foreground();
        now.text[0] = frames.map_or("—".into(), |f| f.fps.to_string());
        now.text[6] = frames.filter(|f| f.low > 0).map_or("—".into(), |f| f.low.to_string());
        let frames = frames.map(|f| f.fps);
        // próbka co sekundę, tylko z okna na cały ekran (czyli raczej gry)
        if sampled.elapsed() >= Duration::from_secs(1) {
            sampled = Instant::now();
            frame_line.push_back(frames.unwrap_or(0) as f32);
            if frame_line.len() > 60 {
                frame_line.pop_front();
            }
            if !test && let (Some(frames), Some((exe, size))) = (frames.filter(|f| *f >= 10), live::fullscreen_app()) {
                history.add(&exe, size, frames);
                unsaved = true;
            }
        }
        if unsaved && saved.elapsed() > Duration::from_secs(15) {
            history.save();
            saved = Instant::now();
            unsaved = false;
        }
        let (screen_w, screen_h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };

        let line = match state.graph {
            1 => Some(&frame_line),
            2 => Some(&now.gpu),
            3 => Some(&now.cpu),
            4 => Some(&now.temperature),
            _ => None,
        };
        let mut drawn = panel(&state, &now.text, now.hot, line, dpi);
        let margin = (14.0 * dpi) as i32;
        // przy zrzucie do sprawdzania nic nie pojawia się na ekranie
        let offscreen = test && shot.is_some();
        present(
            info,
            drawn.as_ref().filter(|_| !hidden && !offscreen).map(|c| {
                let x = if state.left() { margin } else { screen_w - margin - c.w };
                let y = if state.top() { margin } else { screen_h - margin - c.h };
                (c, POINT { x, y })
            }),
        );
        let cross = (state.crosshair && !hidden && !offscreen).then(|| crosshair(&state, dpi)).flatten();
        present(aim, cross.as_ref().map(|c| (c, POINT { x: (screen_w - c.w) / 2, y: (screen_h - c.h) / 2 })));

        if test && started.elapsed() > Duration::from_secs(8) {
            if let (Some(path), Some(canvas)) = (&shot, drawn.as_mut()) {
                save(canvas, path);
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
