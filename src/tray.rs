//! Ikona przy zegarze: zamknięcie okna tylko je chowa, a stąd można je otworzyć albo wyłączyć wszystko.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;

use eframe::egui;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowExW, GetCursorPos, GetMessageW, GetWindowThreadProcessId, HICON, IsWindowVisible, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW,
    PostMessageW, RegisterClassW, RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    WNDCLASSW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::pages::overlay::State;

const MESSAGE: u32 = WM_APP + 1;
const OPEN: usize = 1;
const OVERLAY: usize = 2;
const QUIT: usize = 3;

static HIDDEN: AtomicBool = AtomicBool::new(false);
static TOLD: AtomicBool = AtomicBool::new(false);
static OVERLAY_OFF: AtomicBool = AtomicBool::new(false);
/// ukryte okienko, które odbiera kliknięcia ikony
static OWN: AtomicIsize = AtomicIsize::new(0);
/// wiadomość „Eksplorator wstał od nowa”, po niej ikonę trzeba dodać jeszcze raz
static TASKBAR: OnceLock<u32> = OnceLock::new();
static CONTEXT: OnceLock<egui::Context> = OnceLock::new();

fn main_window() -> Option<HWND> {
    let mut after = None;
    unsafe {
        while let Ok(window) = FindWindowExW(None, after, None, w!("Larp Booster")) {
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            if process == GetCurrentProcessId() {
                return Some(window);
            }
            after = Some(window);
        }
    }
    None
}

/// Czy okno siedzi schowane w zasobniku (druga kopia aplikacji może je wyciągnąć sama).
pub fn hidden() -> bool {
    if !HIDDEN.load(Ordering::Relaxed) {
        return false;
    }
    let visible = main_window().is_some_and(|w| unsafe { IsWindowVisible(w) }.as_bool());
    if visible {
        HIDDEN.store(false, Ordering::Relaxed);
    }
    !visible
}

/// Czy nakładkę wyłączono z menu ikony (raz).
pub fn overlay_was_turned_off() -> bool {
    OVERLAY_OFF.swap(false, Ordering::Relaxed)
}

pub fn hide() {
    let Some(window) = main_window() else { return };
    unsafe {
        let _ = ShowWindow(window, SW_HIDE);
    }
    HIDDEN.store(true, Ordering::Relaxed);
    if !TOLD.swap(true, Ordering::Relaxed) {
        balloon("Larp Booster dalej działa. Ikona jest przy zegarze (czasem pod strzałką). Prawy klik → Zamknij całkowicie.");
    }
}

fn show() {
    let Some(window) = main_window() else { return };
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = ShowWindow(window, SW_RESTORE);
        let _ = SetForegroundWindow(window);
    }
    HIDDEN.store(false, Ordering::Relaxed);
    if let Some(ctx) = CONTEXT.get() {
        ctx.request_repaint();
    }
}

fn copy(to: &mut [u16], text: &str) {
    let end = to.len() - 1;
    for (slot, c) in to[..end].iter_mut().zip(text.encode_utf16()) {
        *slot = c;
    }
}

/// Złoty romb z logo, rysowany w kodzie.
fn icon() -> HICON {
    const N: i32 = 32;
    let mut pixels = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let distance = ((x * 2 + 1 - N).abs() + (y * 2 + 1 - N).abs()) as f32 / 2.0;
            let alpha = ((15.5 - distance).clamp(0.0, 1.0) * 255.0) as u8;
            pixels.extend_from_slice(&[0x5F, 0xAF, 0xD6, alpha]);
        }
    }
    let mask = [0u8; (N * N / 8) as usize];
    unsafe { CreateIcon(None, N, N, 1, 32, mask.as_ptr(), pixels.as_ptr()) }.unwrap_or_default()
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() }
}

fn add(window: HWND) {
    let mut data = data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = MESSAGE;
    data.hIcon = icon();
    copy(&mut data.szTip, "Larp Booster");
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
    }
}

fn balloon(text: &str) {
    let mut data = data(HWND(OWN.load(Ordering::Relaxed) as *mut _));
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    copy(&mut data.szInfoTitle, "Larp Booster");
    copy(&mut data.szInfo, text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

fn turn_overlay_off() {
    let mut state = State::load();
    state.running = false;
    state.save();
    OVERLAY_OFF.store(true, Ordering::Relaxed);
}

fn menu(window: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Otwórz Larp Booster"));
        if State::load().running {
            let _ = AppendMenuW(menu, MF_STRING, OVERLAY, w!("Wyłącz overlay"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Zamknij całkowicie"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // bez tego menu nie znika po kliknięciu obok
        let _ = SetForegroundWindow(window);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, None, window, None).0 as usize;
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match choice {
            OPEN => show(),
            OVERLAY => turn_overlay_off(),
            QUIT => {
                turn_overlay_off();
                let _ = Shell_NotifyIconW(NIM_DELETE, &data(window));
                // ustawienia zapisują się od razu, więc nie ma czego domykać
                std::process::exit(0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == MESSAGE {
        match lparam.0 as u32 {
            WM_LBUTTONUP => show(),
            WM_RBUTTONUP => menu(window),
            _ => {}
        }
        return LRESULT(0);
    }
    if TASKBAR.get() == Some(&message) {
        add(window);
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Ikona żyje we własnym wątku, więc działa też przy schowanym oknie.
pub fn start(ctx: egui::Context) {
    let _ = CONTEXT.set(ctx);
    std::thread::spawn(|| unsafe {
        let class = w!("LarpBoosterTray");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(procedure), lpszClassName: class, ..Default::default() });
        let Ok(window) = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Larp Booster (ikona)"), WS_POPUP, 0, 0, 0, 0, None, None, None, None) else {
            return;
        };
        OWN.store(window.0 as isize, Ordering::Relaxed);
        let taskbar = *TASKBAR.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated")));
        // aplikacja działa jako administrator, więc te wiadomości trzeba wpuścić wprost
        for message in [MESSAGE, taskbar] {
            let _ = ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, None);
        }
        add(window);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    });
}
