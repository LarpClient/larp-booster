//! Czujniki kart NVIDIA przez nvml.dll (przychodzi ze sterownikiem). Tylko odczyt.

use std::ffi::{c_char, c_void};

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{s, w};

type Device = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

type Init = unsafe extern "system" fn() -> i32;
type ByIndex = unsafe extern "system" fn(u32, *mut Device) -> i32;
type ReadMemory = unsafe extern "system" fn(Device, *mut Memory) -> i32;
type ReadUsage = unsafe extern "system" fn(Device, *mut Utilization) -> i32;
type ReadKind = unsafe extern "system" fn(Device, u32, *mut u32) -> i32;
type ReadNumber = unsafe extern "system" fn(Device, *mut u32) -> i32;
type ReadBits = unsafe extern "system" fn(Device, *mut u64) -> i32;
type ReadText = unsafe extern "system" fn(*mut c_char, u32) -> i32;
type ReadCount = unsafe extern "system" fn(*mut u32) -> i32;
type ReadName = unsafe extern "system" fn(Device, *mut c_char, u32) -> i32;

#[derive(Clone, Copy, Default, Debug)]
pub struct Reading {
    pub temperature: Option<u32>,
    pub usage: Option<u32>,
    pub power_w: Option<u32>,
    pub clock_mhz: Option<u32>,
    pub fan: Option<u32>,
    pub vram_used: u64,
    pub vram_total: u64,
    /// karta zwalnia z powodu temperatury
    pub too_hot: bool,
}

/// Jedna karta NVIDIA. Żyje w wątku, który ją otworzył.
pub struct Nvml {
    device: Device,
    memory: Option<ReadMemory>,
    bar1: Option<ReadMemory>,
    usage: Option<ReadUsage>,
    temperature: Option<ReadKind>,
    clock: Option<ReadKind>,
    power: Option<ReadNumber>,
    fan: Option<ReadNumber>,
    reasons: Option<ReadBits>,
    driver: Option<ReadText>,
    name: Option<ReadName>,
}

impl Nvml {
    /// Pierwsza karta.
    pub fn open() -> Option<Nvml> {
        Nvml::at(0)
    }

    /// Wszystkie karty NVIDIA, także te spięte w SLI.
    pub fn all() -> Vec<Nvml> {
        (0..Nvml::count()).filter_map(Nvml::at).collect()
    }

    fn count() -> u32 {
        unsafe {
            let Ok(library) = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return 0 };
            let init: Option<Init> = GetProcAddress(library, s!("nvmlInit_v2")).map(|f| std::mem::transmute(f));
            let count: Option<ReadCount> = GetProcAddress(library, s!("nvmlDeviceGetCount_v2")).map(|f| std::mem::transmute(f));
            let mut n = 0;
            match (init, count) {
                (Some(init), Some(count)) if init() == 0 && count(&mut n) == 0 => n,
                _ => 0,
            }
        }
    }

    fn at(index: u32) -> Option<Nvml> {
        unsafe {
            // tylko z System32, żeby nikt nie podsunął swojej biblioteki obok programu
            let library = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            macro_rules! symbol {
                ($name:literal) => {
                    GetProcAddress(library, s!($name)).map(|f| std::mem::transmute(f))
                };
            }
            let init: Init = symbol!("nvmlInit_v2")?;
            let by_index: ByIndex = symbol!("nvmlDeviceGetHandleByIndex_v2")?;
            let mut device: Device = std::ptr::null_mut();
            if init() != 0 || by_index(index, &mut device) != 0 {
                return None;
            }
            Some(Nvml {
                device,
                memory: symbol!("nvmlDeviceGetMemoryInfo"),
                bar1: symbol!("nvmlDeviceGetBAR1MemoryInfo"),
                usage: symbol!("nvmlDeviceGetUtilizationRates"),
                temperature: symbol!("nvmlDeviceGetTemperature"),
                clock: symbol!("nvmlDeviceGetClockInfo"),
                power: symbol!("nvmlDeviceGetPowerUsage"),
                fan: symbol!("nvmlDeviceGetFanSpeed"),
                reasons: symbol!("nvmlDeviceGetCurrentClocksThrottleReasons"),
                driver: symbol!("nvmlSystemGetDriverVersion"),
                name: symbol!("nvmlDeviceGetName"),
            })
        }
    }

    fn number(&self, read: Option<ReadNumber>) -> Option<u32> {
        let mut value = 0;
        unsafe { (read?(self.device, &mut value) == 0).then_some(value) }
    }

    fn kind(&self, read: Option<ReadKind>, kind: u32) -> Option<u32> {
        let mut value = 0;
        unsafe { (read?(self.device, kind, &mut value) == 0).then_some(value) }
    }

    pub fn read(&self) -> Reading {
        let mut memory = Memory::default();
        let mut usage = Utilization::default();
        let mut reasons = 0u64;
        unsafe {
            if let Some(read) = self.memory {
                read(self.device, &mut memory);
            }
            if let Some(read) = self.reasons {
                read(self.device, &mut reasons);
            }
        }
        let usage = unsafe { self.usage.is_some_and(|read| read(self.device, &mut usage) == 0) }.then_some(usage.gpu);
        Reading {
            temperature: self.kind(self.temperature, 0),
            usage,
            power_w: self.number(self.power).map(|mw| mw / 1000),
            clock_mhz: self.kind(self.clock, 0),
            fan: self.number(self.fan),
            vram_used: memory.used,
            vram_total: memory.total,
            // spowolnienie sprzętowe i oba termiczne
            too_hot: reasons & (0x8 | 0x20 | 0x40) != 0,
        }
    }

    pub fn name(&self) -> Option<String> {
        let mut text = [0u8; 96];
        unsafe {
            if self.name?(self.device, text.as_mut_ptr().cast(), text.len() as u32) != 0 {
                return None;
            }
        }
        let end = text.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&text[..end]).into_owned())
    }

    /// Rozmiar okna BAR1 w MB (256 bez Resizable BAR).
    pub fn bar1_mb(&self) -> Option<u64> {
        let mut memory = Memory::default();
        unsafe { (self.bar1?(self.device, &mut memory) == 0).then_some(memory.total / 1_048_576) }
    }

    /// Wersja sterownika, np. „582.78”.
    pub fn driver(&self) -> Option<String> {
        let mut text = [0u8; 80];
        unsafe {
            if self.driver?(text.as_mut_ptr().cast(), text.len() as u32) != 0 {
                return None;
            }
        }
        let end = text.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&text[..end]).into_owned())
    }
}
