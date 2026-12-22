//! Test komputera: krótki pomiar procesora, pamięci i dysku.
//! Nic nie zmienia w systemie; na dysku powstaje jeden plik tymczasowy, który od razu znika.

use std::fs::OpenOptions;
use std::hint::black_box;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::live::{self, Counters, NetResult};
use crate::nvml::Nvml;
use crate::reg::{self, Hive, Value};
use crate::store;

const FILE: &str = "tests.json";

#[derive(Clone, Copy, Default)]
pub struct Scores {
    /// punkty jednego wątku i wszystkich naraz (do porównywania z własnymi wynikami)
    pub single: u32,
    pub multi: u32,
    /// kopiowanie pamięci, GB/s
    pub memory: f32,
    /// dysk z folderem TEMP, MB/s (0: nie zmierzono)
    pub write: u32,
    pub read: u32,
    /// najwyższe taktowanie pod obciążeniem i bazowe
    pub peak_mhz: u32,
    pub base_mhz: u32,
}

#[derive(Clone)]
pub struct Results {
    pub scores: Scores,
    pub net: NetResult,
    pub temperature: Option<u32>,
    /// wersja i data sterownika karty (rok, miesiąc)
    pub driver: Option<(String, (u32, u32))>,
    pub uptime_hours: u64,
}

/// Praca dla jednego wątku; zwraca liczbę porcji na sekundę.
fn grind(time: Duration) -> f64 {
    let started = Instant::now();
    let mut chunks = 0u64;
    let (mut x, mut sum) = (1u64, 0.0f64);
    while started.elapsed() < time {
        for _ in 0..20_000 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            sum += ((x >> 40) as f64).sqrt();
        }
        black_box(sum);
        chunks += 1;
    }
    chunks as f64 / started.elapsed().as_secs_f64()
}

fn all_threads(time: Duration) -> f64 {
    let count = std::thread::available_parallelism().map_or(1, |n| n.get());
    let workers: Vec<_> = (0..count).map(|_| std::thread::spawn(move || grind(time))).collect();
    workers.into_iter().filter_map(|w| w.join().ok()).sum()
}

/// Podgląda taktowanie, dopóki `done` nie powie dość.
fn watch_clock(done: Arc<AtomicBool>, peak: Arc<AtomicU32>) {
    let Some(counters) = Counters::open() else { return };
    while !done.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(250));
        if counters.collect()
            && let Some(mhz) = counters.mhz()
        {
            peak.fetch_max(mhz, Ordering::Relaxed);
        }
    }
}

fn memory_speed() -> f32 {
    const SIZE: usize = 32 * 1024 * 1024;
    let workers: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                let source = vec![1u8; SIZE];
                let mut target = vec![0u8; SIZE];
                let started = Instant::now();
                let mut copied = 0u64;
                while started.elapsed() < Duration::from_millis(800) {
                    target.copy_from_slice(black_box(&source));
                    black_box(&mut target);
                    copied += SIZE as u64;
                }
                copied as f64 / started.elapsed().as_secs_f64()
            })
        })
        .collect();
    (workers.into_iter().filter_map(|w| w.join().ok()).sum::<f64>() / 1e9) as f32
}

/// (zapis, odczyt) w MB/s z pominięciem pamięci podręcznej Windowsa.
fn disk_speed() -> Option<(u32, u32)> {
    const NO_BUFFERING: u32 = 0x2000_0000;
    const WRITE_THROUGH: u32 = 0x8000_0000;
    const CHUNK: usize = 4 * 1024 * 1024;
    const CHUNKS: usize = 64;
    let path = std::env::temp_dir().join(format!("larp-booster-test-{}.bin", std::process::id()));
    // bez buforowania bufor musi być wyrównany do sektora
    let mut raw = vec![0u8; CHUNK + 4096];
    let start = raw.as_ptr().align_offset(4096);
    let buffer = &mut raw[start..start + CHUNK];
    let mut x = 0x9E37_79B9u32;
    for byte in buffer.iter_mut() {
        // dane losowe, żeby dysk nie mógł ich skompresować
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *byte = x as u8;
    }
    let speed = |started: Instant| ((CHUNK * CHUNKS) as f64 / 1e6 / started.elapsed().as_secs_f64()) as u32;
    let measure = |buffer: &mut [u8]| -> std::io::Result<(u32, u32)> {
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).custom_flags(NO_BUFFERING | WRITE_THROUGH).open(&path)?;
        let started = Instant::now();
        for _ in 0..CHUNKS {
            file.write_all(buffer)?;
        }
        let write = speed(started);
        drop(file);
        let mut file = OpenOptions::new().read(true).custom_flags(NO_BUFFERING).open(&path)?;
        let started = Instant::now();
        for _ in 0..CHUNKS {
            file.read_exact(buffer)?;
        }
        Ok((write, speed(started)))
    };
    let result = measure(buffer).ok();
    let _ = std::fs::remove_file(&path);
    result
}

/// „6-25-2026” → (2026, 6)
fn driver_date(text: &str) -> Option<(u32, u32)> {
    let parts: Vec<u32> = text.split('-').filter_map(|p| p.parse().ok()).collect();
    (parts.len() == 3).then(|| (parts[2], parts[0]))
}

fn driver() -> Option<(String, (u32, u32))> {
    const CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let text = |key: &str, name: &str| match reg::read(Hive::Machine, key, name) {
        Some(Value::Text(s)) => Some(s),
        _ => None,
    };
    (0..8).map(|i| format!(r"{CLASS}\{i:04}")).find_map(|key| {
        let date = driver_date(&text(&key, "DriverDate")?)?;
        let version = Nvml::open().and_then(|n| n.driver()).or_else(|| text(&key, "DriverVersion"))?;
        Some((version, date))
    })
}

/// Cały test (ok. 15 sekund). `step` dostaje opis tego, co się właśnie dzieje.
pub fn run(free_gb: u64, step: impl Fn(&'static str)) -> Results {
    let mut scores = Scores::default();
    let temperature = Nvml::open().and_then(|n| n.read().temperature);
    scores.base_mhz = match reg::read(Hive::Machine, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz") {
        Some(Value::Dword(n)) => n,
        _ => 0,
    };

    step("Procesor: jeden wątek…");
    let (done, peak) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
    let clock = {
        let (done, peak) = (done.clone(), peak.clone());
        std::thread::spawn(move || watch_clock(done, peak))
    };
    scores.single = (grind(Duration::from_secs(3)) / 10.0).round() as u32;
    step("Procesor: wszystkie wątki…");
    scores.multi = (all_threads(Duration::from_secs(3)) / 10.0).round() as u32;
    done.store(true, Ordering::Relaxed);
    let _ = clock.join();
    scores.peak_mhz = peak.load(Ordering::Relaxed);

    step("Pamięć RAM…");
    scores.memory = memory_speed();
    step("Dysk…");
    if free_gb >= 2
        && let Some((write, read)) = disk_speed()
    {
        (scores.write, scores.read) = (write, read);
    }
    step("Sieć…");
    let net = live::net_test([1, 1, 1, 1]);
    let uptime_hours = unsafe { GetTickCount64() } / 3_600_000;
    Results { scores, net, temperature, driver: driver(), uptime_hours }
}

/// Wcześniejsze wyniki, od najstarszego: (data, punkty).
pub fn history() -> Vec<(String, Scores)> {
    let Some(json) = store::read(FILE) else { return Vec::new() };
    json.as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let number = |name: &str| e[name].as_f64().unwrap_or(0.0);
            let scores = Scores {
                single: number("single") as u32,
                multi: number("multi") as u32,
                memory: number("memory") as f32,
                write: number("write") as u32,
                read: number("read") as u32,
                ..Default::default()
            };
            (e["date"].as_str().unwrap_or("").to_string(), scores)
        })
        .collect()
}

pub fn remember(date: &str, scores: &Scores) {
    let mut list = history();
    list.push((date.into(), *scores));
    let extra = list.len().saturating_sub(10);
    list.drain(..extra);
    let json: Vec<_> = list
        .iter()
        .map(|(date, s)| serde_json::json!({ "date": date, "single": s.single, "multi": s.multi, "memory": s.memory, "write": s.write, "read": s.read }))
        .collect();
    store::write(FILE, &serde_json::Value::Array(json).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_dates() {
        assert_eq!(driver_date("6-25-2026"), Some((2026, 6)));
        assert_eq!(driver_date("cokolwiek"), None);
    }
}
