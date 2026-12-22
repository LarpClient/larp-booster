//! Obraz: soczystość (NVIDIA Digital Vibrance) oraz jasność, kontrast, gamma i ciepło (rampa gamma Windowsa).
//! Przed pierwszą zmianą zapisujemy stan wyjściowy i do niego wracamy.

use std::sync::Mutex;

use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
use windows::Win32::UI::Magnification::{MAGCOLOREFFECT, MagInitialize, MagSetFullscreenColorEffect, MagUninitialize};
use windows::core::{s, w};

use crate::store;

const FILE: &str = "picture.json";

type Ramp = [[u16; 256]; 3];

#[derive(Clone, PartialEq)]
pub struct Settings {
    /// poziom NVIDIA: 0 = 50% w panelu sterownika
    pub vibrance: i32,
    pub brightness: f32,
    pub contrast: f32,
    pub gamma: f32,
    pub warmth: f32,
    /// nasycenie ponad to, co daje sterownik (1.0 = bez zmian); działa w procesie nakładki
    pub extra: f32,
    pub only_games: bool,
    /// użytkownik coś ustawił i trzeba to utrzymywać
    pub active: bool,
    pub base_vibrance: i32,
    base_ramp: Vec<u16>,
}

/// Profile: (nazwa, soczystość ponad stan wyjściowy, jasność, kontrast, gamma, ciepło, ekstra nasycenie)
pub const PRESETS: [(&str, i32, f32, f32, f32, f32, f32); 5] = [
    ("Normalny", 0, 0.0, 1.0, 1.0, 0.0, 1.0),
    ("Soczysty", 22, 0.0, 1.05, 1.0, 0.0, 1.25),
    ("Strzelanki", 32, 0.02, 1.05, 1.25, 0.0, 1.2),
    ("Mroczne gry", 10, 0.04, 1.0, 1.35, 0.0, 1.05),
    ("Noc", 0, -0.02, 1.0, 1.0, 0.6, 1.0),
];

impl Settings {
    /// Wczytuje ustawienia; przy pierwszym razie zapamiętuje obecny obraz jako wyjściowy.
    pub fn load() -> Settings {
        let json = store::read(FILE).unwrap_or_default();
        let number = |name: &str, default: f32| json[name].as_f64().map_or(default, |v| v as f32);
        let base_ramp: Vec<u16> = json["base_ramp"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_u64()).map(|v| v as u16).collect())
            .filter(|v: &Vec<u16>| v.len() == 768)
            .unwrap_or_else(|| read_ramp().map(|r| r.concat()).unwrap_or_else(|| identity().concat()));
        let base_vibrance =
            json["base_vibrance"].as_i64().map_or_else(|| Nvidia::open().and_then(|n| n.level()).unwrap_or(0), |v| v as i32);
        Settings {
            vibrance: number("vibrance", base_vibrance as f32) as i32,
            brightness: number("brightness", 0.0).clamp(-0.1, 0.1),
            contrast: number("contrast", 1.0).clamp(0.85, 1.2),
            gamma: number("gamma", 1.0).clamp(0.8, 1.4),
            warmth: number("warmth", 0.0).clamp(0.0, 1.0),
            extra: number("extra", 1.0).clamp(1.0, 1.6),
            only_games: json["only_games"].as_bool().unwrap_or(false),
            active: json["active"].as_bool().unwrap_or(false),
            base_vibrance,
            base_ramp,
        }
    }

    pub fn save(&self) {
        let json = serde_json::json!({
            "vibrance": self.vibrance, "brightness": self.brightness, "contrast": self.contrast, "gamma": self.gamma,
            "warmth": self.warmth, "extra": self.extra, "only_games": self.only_games, "active": self.active,
            "base_vibrance": self.base_vibrance, "base_ramp": self.base_ramp,
        });
        store::write(FILE, &json.to_string());
    }

    /// Gdy nic nie jest włączone, to co widać na ekranie jest nowym stanem wyjściowym
    /// (np. po zmianie soczystości w panelu NVIDIA). Wołane przy starcie aplikacji.
    pub fn refresh_base(&mut self) {
        if self.active {
            return;
        }
        if let Some(level) = nvidia().and_then(|n| n.level()) {
            (self.base_vibrance, self.vibrance) = (level, level);
        }
        if let Some(ramp) = read_ramp() {
            self.base_ramp = ramp.concat();
        }
    }

    /// Który profil odpowiada obecnym suwakom.
    pub fn preset_index(&self) -> Option<usize> {
        if !self.active {
            return Some(0);
        }
        (1..PRESETS.len()).find(|&i| {
            let mut other = self.clone();
            other.preset(i);
            other == *self
        })
    }

    pub fn preset(&mut self, index: usize) {
        let (_, extra, brightness, contrast, gamma, warmth, saturation) = PRESETS[index];
        self.extra = saturation;
        self.vibrance = (self.base_vibrance + extra).min(63);
        (self.brightness, self.contrast, self.gamma, self.warmth) = (brightness, contrast, gamma, warmth);
        self.active = index != 0;
    }

    fn base(&self) -> Ramp {
        let mut ramp = identity();
        for (i, v) in self.base_ramp.iter().enumerate() {
            ramp[i / 256][i % 256] = *v;
        }
        ramp
    }

    /// Rampa po suwakach, nałożona na wyjściową (zachowuje kalibrację monitora).
    fn ramp(&self) -> Ramp {
        let base = self.base();
        let tint = [1.0, 1.0 - 0.10 * self.warmth, 1.0 - 0.30 * self.warmth];
        std::array::from_fn(|c| {
            std::array::from_fn(|i| {
                let v = (i as f32 / 255.0).powf(1.0 / self.gamma);
                let v = (((v - 0.5) * self.contrast + 0.5 + self.brightness) * tint[c]).clamp(0.0, 1.0) * 255.0;
                let (low, part) = (v.floor() as usize, v.fract());
                let high = (low + 1).min(255);
                (f32::from(base[c][low]) * (1.0 - part) + f32::from(base[c][high]) * part).round() as u16
            })
        })
    }

    /// `false`: wróć do obrazu wyjściowego.
    pub fn apply(&self, on: bool) -> Result<(), String> {
        let ramp = if on { self.ramp() } else { self.base() };
        if let Some(nvidia) = nvidia() {
            nvidia.set(if on { self.vibrance } else { self.base_vibrance });
        }
        if read_ramp() != Some(ramp) && !write_ramp(&ramp) {
            return Err("Windows odrzucił te ustawienia. Przesuń suwaki bliżej środka.".into());
        }
        Ok(())
    }
}

fn identity() -> Ramp {
    std::array::from_fn(|_| std::array::from_fn(|i| (i * 257) as u16))
}

fn read_ramp() -> Option<Ramp> {
    let mut ramp: Ramp = [[0; 256]; 3];
    unsafe {
        let dc = GetDC(None);
        let ok = GetDeviceGammaRamp(dc, ramp.as_mut_ptr().cast()).as_bool();
        ReleaseDC(None, dc);
        ok.then_some(ramp)
    }
}

fn write_ramp(ramp: &Ramp) -> bool {
    unsafe {
        let dc = GetDC(None);
        let ok = SetDeviceGammaRamp(dc, ramp.as_ptr().cast()).as_bool();
        ReleaseDC(None, dc);
        ok
    }
}

#[repr(C)]
struct Dvc {
    version: u32,
    current: i32,
    min: i32,
    max: i32,
}

type Query = unsafe extern "C" fn(u32) -> *const std::ffi::c_void;
type Init = unsafe extern "C" fn() -> i32;
type Enumerate = unsafe extern "C" fn(u32, *mut usize) -> i32;
type GetDvc = unsafe extern "C" fn(usize, u32, *mut Dvc) -> i32;
type SetDvc = unsafe extern "C" fn(usize, u32, i32) -> i32;

/// Jedno połączenie ze sterownikiem na proces (nakładka pyta o nie cztery razy na sekundę);
/// po restarcie sterownika otwieramy je od nowa.
fn nvidia() -> Option<Nvidia> {
    static CACHE: Mutex<Option<Nvidia>> = Mutex::new(None);
    let mut cache = CACHE.lock().ok()?;
    if cache.and_then(|n| n.level()).is_none() {
        *cache = Nvidia::open();
    }
    *cache
}

/// Czy sterownik ma spięte dwie karty (SLI).
pub fn sli_active() -> bool {
    type Logical = unsafe extern "C" fn(*mut [usize; 64], *mut u32) -> i32;
    type Physical = unsafe extern "C" fn(usize, *mut [usize; 64], *mut u32) -> i32;
    unsafe {
        let Ok(library) = LoadLibraryW(w!("nvapi64.dll")) else { return false };
        let Some(query) = GetProcAddress(library, s!("nvapi_QueryInterface")) else { return false };
        let query: Query = std::mem::transmute(query);
        let (init, logical, physical) = (query(0x0150_E828), query(0x48B3_EA59), query(0xAEA3_FA32));
        if init.is_null() || logical.is_null() || physical.is_null() {
            return false;
        }
        let init: Init = std::mem::transmute(init);
        let logical: Logical = std::mem::transmute(logical);
        let physical: Physical = std::mem::transmute(physical);
        let (mut groups, mut count) = ([0usize; 64], 0u32);
        if init() != 0 || logical(&mut groups, &mut count) != 0 {
            return false;
        }
        groups.iter().take(count as usize).any(|&group| {
            let (mut cards, mut n) = ([0usize; 64], 0u32);
            physical(group, &mut cards, &mut n) == 0 && n > 1
        })
    }
}

/// Funkcje Digital Vibrance z nvapi64.dll (te same, których używa panel NVIDIA).
#[derive(Clone, Copy)]
pub struct Nvidia {
    display: usize,
    get: GetDvc,
    write: SetDvc,
}

impl Nvidia {
    pub fn open() -> Option<Nvidia> {
        unsafe {
            let library = LoadLibraryW(w!("nvapi64.dll")).ok()?;
            let query: Query = std::mem::transmute(GetProcAddress(library, s!("nvapi_QueryInterface"))?);
            let find = |id: u32| {
                let p = query(id);
                (!p.is_null()).then_some(p)
            };
            let init: Init = std::mem::transmute(find(0x0150_E828)?);
            let enumerate: Enumerate = std::mem::transmute(find(0x9ABD_D40D)?);
            let get: GetDvc = std::mem::transmute(find(0x4085_DE45)?);
            let write: SetDvc = std::mem::transmute(find(0x1724_09B4)?);
            let mut display = 0;
            (init() == 0 && enumerate(0, &mut display) == 0).then_some(Nvidia { display, get, write })
        }
    }

    pub fn level(&self) -> Option<i32> {
        let mut info = Dvc { version: size_of::<Dvc>() as u32 | 0x1_0000, current: 0, min: 0, max: 0 };
        unsafe { ((self.get)(self.display, 0, &mut info) == 0).then_some(info.current) }
    }

    pub fn set(&self, level: i32) {
        let level = level.clamp(0, 63);
        if self.level() != Some(level) {
            unsafe {
                (self.write)(self.display, 0, level);
            }
        }
    }
}

/// Nasycenie całego ekranu przez lupę Windowsa. Efekt znika razem z procesem, który go ustawił.
pub struct Saturation {
    current: f32,
    ready: bool,
}

impl Saturation {
    pub fn new() -> Saturation {
        Saturation { current: 1.0, ready: false }
    }

    pub fn set(&mut self, value: f32) -> bool {
        if (value - self.current).abs() < 0.001 {
            return true;
        }
        unsafe {
            if !self.ready {
                self.ready = MagInitialize().as_bool();
            }
            let ok = self.ready && MagSetFullscreenColorEffect(&effect(value)).as_bool();
            if ok {
                self.current = value;
            }
            ok
        }
    }
}

impl Drop for Saturation {
    fn drop(&mut self) {
        self.set(1.0);
        if self.ready {
            unsafe {
                let _ = MagUninitialize();
            }
        }
    }
}

/// Macierz kolorów 5×5: szarości zostają, reszta oddala się od szarości `s` razy.
fn effect(s: f32) -> MAGCOLOREFFECT {
    let luma = [0.3086, 0.6094, 0.0820];
    let mut m = [0.0f32; 25];
    for (input, weight) in luma.iter().enumerate() {
        for output in 0..3 {
            m[input * 5 + output] = (1.0 - s) * weight + if input == output { s } else { 0.0 };
        }
    }
    m[18] = 1.0;
    m[24] = 1.0;
    MAGCOLOREFFECT { transform: m }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test -- --ignored`: czy Windows przyjmuje efekt (zmiana 0,2%, od razu cofana).
    #[test]
    #[ignore]
    fn magnification_accepts_the_effect() {
        assert!(Saturation::new().set(1.002));
    }

    #[test]
    fn saturation_matrix_keeps_greys() {
        for s in [1.0, 1.4] {
            let m = effect(s).transform;
            for output in 0..3 {
                assert!(((0..3).map(|i| m[i * 5 + output]).sum::<f32>() - 1.0).abs() < 1e-4);
            }
        }
        assert_eq!(effect(1.0).transform[0], 1.0);
    }

    #[test]
    fn neutral_sliders_keep_the_original_ramp() {
        let s = Settings {
            vibrance: 0,
            brightness: 0.0,
            contrast: 1.0,
            gamma: 1.0,
            warmth: 0.0,
            extra: 1.0,
            only_games: false,
            active: false,
            base_vibrance: 0,
            base_ramp: identity().concat(),
        };
        assert_eq!(s.ramp(), identity());
        let brighter = Settings { gamma: 1.3, ..s.clone() }.ramp();
        assert!(brighter[0][64] > identity()[0][64] && brighter[0][255] == 65535);
        assert!(Settings { warmth: 1.0, ..s }.ramp()[2][255] < 50000);
    }
}
