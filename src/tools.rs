//! Narzędzia: co można posprzątać, który DNS jest najszybszy i jak szybko raportuje myszka.

use std::net::{Ipv4Addr, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices};
use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetShellWindow, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WNDCLASSW,
};
use windows::core::{PCWSTR, w};
use windows_registry::LOCAL_MACHINE;

use crate::system::{self, Change};

/// Rzecz do posprzątania z jej obecnym rozmiarem.
pub struct Cleanup {
    pub name: &'static str,
    pub what: &'static str,
    pub bytes: u64,
    /// zaznaczone na starcie (bezpieczne i bez żalu)
    pub default: bool,
    pub change: fn() -> Change,
}

/// Mierzy wszystko bez kasowania (trwa chwilę, więc w tle).
pub fn scan_cleanup() -> Vec<Cleanup> {
    let mut bin = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    let recycled = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut bin) }.map_or(0, |_| bin.i64Size.max(0) as u64);
    vec![
        Cleanup {
            name: "Pliki tymczasowe",
            what: "Śmieci po instalatorach i programach. Tylko starsze niż doba.",
            bytes: system::temp_files(false).1,
            default: true,
            change: || Change::CleanTemp,
        },
        Cleanup {
            name: "Cache shaderów",
            what: "Pomaga na przycięcia po aktualizacji sterownika. Gry zbudują go od nowa (pierwsze uruchomienie dłuższe).",
            bytes: system::shader_cache(false),
            default: false,
            change: || Change::CleanShaders,
        },
        Cleanup {
            name: "Miniatury i ikony",
            what: "Podglądy zdjęć w Eksploratorze. Odtworzą się same; naprawia też złe ikony.",
            bytes: system::thumbnails(false),
            default: true,
            change: || Change::CleanThumbnails,
        },
        Cleanup {
            name: "Zrzuty po awariach",
            what: "Pliki, które programy zostawiają po wysypaniu się.",
            bytes: system::crash_dumps(false),
            default: true,
            change: || Change::CleanDumps,
        },
        Cleanup {
            name: "Kosz",
            what: "Usunięte z kosza pliki przepadają na dobre. Zajrzyj do niego, zanim zaznaczysz.",
            bytes: recycled,
            default: false,
            change: || Change::EmptyRecycleBin,
        },
    ]
}

/// Rozmiar pliku hibernacji (`None`, gdy hibernacja jest wyłączona).
pub fn hibernation_bytes() -> Option<u64> {
    std::fs::read_dir(r"C:\")
        .ok()?
        .flatten()
        .find(|e| e.file_name().eq_ignore_ascii_case("hiberfil.sys"))
        .and_then(|e| e.metadata().ok())
        .map(|m| m.len())
}

/// Zabija i uruchamia od nowa pasek zadań i pulpit.
pub fn restart_explorer() {
    std::thread::spawn(|| {
        let _ = Command::new(system::windows_tool("taskkill")).args(["/f", "/im", "explorer.exe"]).creation_flags(0x0800_0000).output();
        std::thread::sleep(Duration::from_secs(5));
        // Windows zwykle sam wstaje; jeśli nie, pomagamy
        if unsafe { GetShellWindow() }.0.is_null() {
            let explorer = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("explorer.exe"), |w| PathBuf::from(w).join("explorer.exe"));
            let _ = Command::new(explorer).spawn();
        }
    });
}

/// (nazwa, serwery); indeks idzie do procesu administratora, więc lista jest stała.
pub const DNS: [(&str, [Ipv4Addr; 2]); 3] = [
    ("Cloudflare", [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(1, 0, 0, 1)]),
    ("Google", [Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(8, 8, 4, 4)]),
    ("Quad9 (blokuje złośliwe strony)", [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(149, 112, 112, 112)]),
];

/// Czy DNS zmieniła ta aplikacja (jest kopia do przywrócenia).
pub fn dns_changed() -> bool {
    LOCAL_MACHINE
        .open(crate::reg::BACKUP)
        .and_then(|key| key.values().map(|mut values| values.any(|(name, _)| name.starts_with("dns|"))))
        .unwrap_or(false)
}

/// Zapytanie DNS o rekord A.
fn question(id: u16, name: &str) -> Vec<u8> {
    let mut packet = id.to_be_bytes().to_vec();
    // zwykłe zapytanie z rekursją, jedno pytanie
    packet.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for part in name.split('.') {
        packet.push(part.len() as u8);
        packet.extend(part.as_bytes());
    }
    packet.extend([0, 0, 1, 0, 1]);
    packet
}

/// Mediana czasu odpowiedzi w ms; `None`, gdy serwer nie odpowiada.
fn dns_time(server: Ipv4Addr) -> Option<f32> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    socket.connect((server, 53)).ok()?;
    let names = ["google.com", "youtube.com", "store.steampowered.com", "discord.com", "microsoft.com", "wikipedia.org"];
    let mut times = Vec::new();
    for (i, name) in names.iter().cycle().take(names.len() * 2).enumerate() {
        let id = 0x4C00 + i as u16;
        let started = Instant::now();
        socket.send(&question(id, name)).ok()?;
        let mut answer = [0u8; 512];
        let answered = loop {
            match socket.recv(&mut answer) {
                Ok(n) if n > 12 && answer[..2] == id.to_be_bytes() => break true,
                // spóźniona odpowiedź na wcześniejsze pytanie
                Ok(_) => continue,
                Err(_) => break false,
            }
        };
        if answered {
            times.push(started.elapsed().as_secs_f32() * 1000.0);
        } else if times.is_empty() && i >= 2 {
            return None;
        }
    }
    times.sort_by(f32::total_cmp);
    times.get(times.len() / 2).copied()
}

/// Adres serwera DNS, którego Windows używa teraz.
fn current_dns() -> Option<Ipv4Addr> {
    let out = Command::new(system::windows_tool("powershell"))
        .args(["-NoProfile", "-Command", "(Get-DnsClientServerAddress -AddressFamily IPv4 | Where-Object ServerAddresses | Select-Object -First 1).ServerAddresses[0]"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// (nazwa, mediana ms, czy to obecny, numer w `DNS`), od najszybszego.
pub fn dns_test() -> Vec<(String, Option<f32>, Option<usize>)> {
    let mut list: Vec<(String, Ipv4Addr, Option<usize>)> = DNS.iter().enumerate().map(|(i, (name, s))| (name.to_string(), s[0], Some(i))).collect();
    if let Some(now) = current_dns() {
        match DNS.iter().position(|(_, servers)| servers.contains(&now)) {
            Some(i) => list[i].0 += " (teraz)",
            None => list.push((format!("Obecny: {now}"), now, None)),
        }
    }
    let workers: Vec<_> = list.into_iter().map(|(name, server, index)| std::thread::spawn(move || (name, dns_time(server), index))).collect();
    let mut results: Vec<_> = workers.into_iter().filter_map(|w| w.join().ok()).collect();
    results.sort_by(|a, b| a.1.unwrap_or(f32::MAX).total_cmp(&b.1.unwrap_or(f32::MAX)));
    results
}

unsafe extern "system" fn meter_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Liczy, ile razy na sekundę myszka zgłasza ruch (surowe dane z urządzenia).
pub struct MouseMeter {
    stop: Arc<AtomicBool>,
    pub current: Arc<AtomicU32>,
    pub best: Arc<AtomicU32>,
}

impl MouseMeter {
    pub fn start() -> MouseMeter {
        let meter = MouseMeter { stop: Default::default(), current: Default::default(), best: Default::default() };
        let (stop, current, best) = (meter.stop.clone(), meter.current.clone(), meter.best.clone());
        std::thread::spawn(move || unsafe {
            let class = w!("LarpBoosterMouseMeter");
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(meter_proc), lpszClassName: class, ..Default::default() });
            // okno tylko do komunikatów: nic nie widać
            let Ok(window) = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
            else {
                return;
            };
            let device = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: window };
            if RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32).is_ok() {
                let (mut count, mut since) = (0u32, Instant::now());
                while !stop.load(Ordering::Relaxed) {
                    let mut message = MSG::default();
                    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        count += u32::from(message.message == WM_INPUT);
                        DispatchMessageW(&message);
                    }
                    let passed = since.elapsed().as_secs_f64();
                    if passed >= 0.25 {
                        let rate = (f64::from(count) / passed).round() as u32;
                        current.store(rate, Ordering::Relaxed);
                        best.fetch_max(rate, Ordering::Relaxed);
                        (count, since) = (0, Instant::now());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                let remove = RAWINPUTDEVICE { dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default(), ..device };
                let _ = RegisterRawInputDevices(&[remove], size_of::<RAWINPUTDEVICE>() as u32);
            }
            let _ = DestroyWindow(window);
        });
        meter
    }
}

impl Drop for MouseMeter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_question_has_the_right_shape() {
        let packet = question(0x1234, "a.pl");
        assert_eq!(&packet[..2], &[0x12, 0x34]);
        assert_eq!(&packet[12..], &[1, b'a', 2, b'p', b'l', 0, 0, 1, 0, 1]);
    }
}
