//! Skan podzespołów i dobór ustawień pod ten komputer.

use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{
    CDS_TEST, CDS_TYPE, CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH,
    ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplaySettingsW,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GlobalMemoryStatusEx, MEMORYSTATUSEX, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::core::{PCWSTR, w};

use crate::disks::{self, Disk};
use crate::nvml::Nvml;
use crate::reg::{self, Hive, Value};

#[derive(Clone, Default)]
pub struct Pc {
    pub cpu: String,
    pub amd: bool,
    pub intel: bool,
    /// Intel z rdzeniami P i E
    pub hybrid: bool,
    pub cores: usize,
    pub threads: usize,
    pub ram_gb: u32,
    pub gpus: Vec<(String, u32)>,
    pub sli: bool,
    pub disks: Vec<Disk>,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub max_hz: u32,
    pub disk_free_gb: u64,
    pub disk_total_gb: u64,
    pub windows: String,
    pub board: String,
    pub laptop: bool,
}

fn text(path: &str, name: &str) -> String {
    match reg::read(Hive::Machine, path, name) {
        Some(Value::Text(s)) => s.trim().to_string(),
        _ => String::new(),
    }
}

/// (liczba rdzeni fizycznych, czy są dwa rodzaje rdzeni)
fn cores() -> (usize, bool) {
    let mut len = 0;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut len);
        let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
        let start = buffer.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
        if GetLogicalProcessorInformationEx(RelationProcessorCore, Some(start), &mut len).is_err() {
            return (0, false);
        }
        let (mut offset, mut count, mut classes) = (0usize, 0, Vec::new());
        while offset < len as usize {
            let item = &*buffer.as_ptr().cast::<u8>().add(offset).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
            classes.push(item.Anonymous.Processor.EfficiencyClass);
            count += 1;
            offset += item.Size as usize;
        }
        classes.sort();
        classes.dedup();
        (count, classes.len() > 1)
    }
}

fn gpus() -> Vec<(String, u32)> {
    let mut found: Vec<(String, u32)> = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return found };
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let Ok(desc) = adapter.GetDesc1() else { continue };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end]);
            let vram = (desc.DedicatedVideoMemory as f64 / 1_073_741_824.0).round() as u32;
            if !found.iter().any(|g| g.0 == name) {
                found.push((name, vram));
            }
        }
    }
    // Windows pokazuje dwie takie same karty albo parę w SLI jako jedną; sterownik NVIDIA zna wszystkie
    let cards: Vec<(String, u32)> = Nvml::all()
        .iter()
        .filter_map(|c| Some((c.name()?, (c.read().vram_total as f64 / 1_073_741_824.0).round() as u32)))
        .collect();
    if !cards.is_empty() {
        let at = found.iter().position(|g| g.0.contains("NVIDIA")).unwrap_or(0);
        found.retain(|g| !g.0.contains("NVIDIA"));
        let at = at.min(found.len());
        found.splice(at..at, cards);
    }
    found
}

impl Pc {
    /// Takie same karty w jednej pozycji: (ile, nazwa, pamięć w GB).
    fn grouped(&self) -> Vec<(usize, &str, u32)> {
        let mut groups: Vec<(usize, &str, u32)> = Vec::new();
        for (name, vram) in &self.gpus {
            match groups.iter_mut().find(|g| g.1 == name && g.2 == *vram) {
                Some(group) => group.0 += 1,
                None => groups.push((1, name, *vram)),
            }
        }
        groups
    }

    /// „2 × NVIDIA GeForce GTX 1070 (po 8 GB)”.
    pub fn gpu_label(&self) -> String {
        self.grouped()
            .into_iter()
            .map(|(count, name, vram)| {
                let memory = match (vram, count) {
                    (0, _) => String::new(),
                    (v, 1) => format!(" ({v} GB)"),
                    (v, _) => format!(" (po {v} GB)"),
                };
                if count > 1 { format!("{count} × {name}{memory}") } else { format!("{name}{memory}") }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Krótko, na kafelek: „2× GTX 1070”.
    pub fn gpu_short(&self) -> String {
        let Some((count, name, _)) = self.grouped().into_iter().next() else { return String::new() };
        let name = name.replace("NVIDIA GeForce ", "").replace("AMD Radeon ", "");
        if count > 1 { format!("{count}× {name}") } else { name }
    }

    /// Dwie karty NVIDIA (albo więcej).
    pub fn two_cards(&self) -> bool {
        self.gpus.iter().filter(|g| g.0.contains("NVIDIA")).count() > 1
    }
}

/// (szerokość, wysokość, obecne Hz, najwyższe Hz w tej rozdzielczości)
fn monitor() -> (u32, u32, u32, u32) {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe {
        if !EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return (0, 0, 0, 0);
        }
        let (w, h, hz) = (mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency);
        let mut max = hz;
        for i in 0.. {
            if !EnumDisplaySettingsW(PCWSTR::null(), ENUM_DISPLAY_SETTINGS_MODE(i), &mut mode).as_bool() {
                break;
            }
            if mode.dmPelsWidth == w && mode.dmPelsHeight == h {
                max = max.max(mode.dmDisplayFrequency);
            }
        }
        (w, h, hz, max)
    }
}

/// Zmienia odświeżanie głównego monitora (rozdzielczość zostaje). Zwraca poprzednie.
/// Bez `save` zmiana jest tymczasowa: cofa ją `restore_display` albo restart komputera.
pub fn set_refresh(hz: u32, save: bool) -> Result<u32, String> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    let fail = || format!("Windows nie przyjął {hz} Hz. Zmień to w ustawieniach ekranu albo sprawdź kabel.");
    unsafe {
        if !EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return Err(fail());
        }
        let previous = mode.dmDisplayFrequency;
        mode.dmDisplayFrequency = hz;
        mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
        let flags = if save { CDS_UPDATEREGISTRY } else { CDS_TYPE(0) };
        if ChangeDisplaySettingsExW(PCWSTR::null(), Some(&mode), None, CDS_TEST, None) != DISP_CHANGE_SUCCESSFUL
            || ChangeDisplaySettingsExW(PCWSTR::null(), Some(&mode), None, flags, None) != DISP_CHANGE_SUCCESSFUL
        {
            return Err(fail());
        }
        Ok(previous)
    }
}

/// Wraca do zapisanych ustawień ekranu po zmianie tymczasowej.
pub fn restore_display() {
    unsafe {
        ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None);
    }
}

pub fn scan() -> Pc {
    let cpu_key = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    let vendor = text(cpu_key, "VendorIdentifier");
    let (cores, hybrid) = cores();
    let (width, height, hz, max_hz) = monitor();
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let mut power = SYSTEM_POWER_STATUS::default();
    let (mut free, mut total) = (0u64, 0u64);
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut memory);
        let _ = GetSystemPowerStatus(&mut power);
        let _ = GetDiskFreeSpaceExW(w!("C:\\"), Some(&mut free), Some(&mut total), None);
    }
    let version = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build: u32 = text(version, "CurrentBuild").parse().unwrap_or(0);
    Pc {
        cpu: text(cpu_key, "ProcessorNameString"),
        amd: vendor == "AuthenticAMD",
        intel: vendor == "GenuineIntel",
        hybrid,
        cores,
        threads: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        ram_gb: (memory.ullTotalPhys as f64 / 1_073_741_824.0).round() as u32,
        gpus: gpus(),
        sli: crate::picture::sli_active(),
        disks: disks::scan(),
        width,
        height,
        hz,
        max_hz,
        disk_free_gb: free / 1_073_741_824,
        disk_total_gb: total / 1_073_741_824,
        windows: format!("Windows {} (kompilacja {build})", if build >= 22000 { 11 } else { 10 }),
        board: text(r"HARDWARE\DESCRIPTION\System\BIOS", "BaseBoardProduct"),
        // flaga 128 = brak baterii
        laptop: power.BatteryFlag != 128 && power.BatteryFlag != 255,
    }
}

pub struct Plan {
    pub tweaks: Vec<(&'static str, String)>,
    pub tips: Vec<String>,
}

pub fn recommend(pc: &Pc) -> Plan {
    let mut tweaks: Vec<(&'static str, String)> = [
        ("game_mode", "Podstawa do grania na każdym sprzęcie."),
        ("capture_off", "Nagrywanie w tle zabiera zasoby."),
        ("gamebar_popups", "Nic nie wyskoczy w trakcie gry."),
        ("windowed_opt", "Mniejsze opóźnienie w grach w oknie."),
        ("mouse_accel", "Równe celowanie."),
        ("sticky_keys", "Shift nie wyrzuci cię z gry."),
        ("delivery_p2p", "Stabilniejszy ping."),
        ("startup_delay", "Szybszy start po zalogowaniu."),
        ("suggestions", "Mniej reklam."),
        ("silent_apps", "Mniej śmieci na dysku."),
        ("ad_id", "Prywatność."),
        ("extensions", "Łatwiej wyłapać fałszywe pliki."),
        ("accidental_keys", "Nic nie włączy się przypadkiem w meczu."),
        ("bsod_stay", "Po awarii zobaczysz kod błędu."),
    ]
    .into_iter()
    .map(|(id, why)| (id, why.to_string()))
    .collect();
    let mut add = |id, why: &str| tweaks.push((id, why.into()));
    let mut tips = Vec::new();
    let gpu_names = pc.gpus.iter().map(|g| g.0.to_uppercase()).collect::<Vec<_>>().join(" ");

    if ["RTX", "RX 6", "RX 7", "RX 9", "ARC"].iter().any(|n| gpu_names.contains(n)) {
        add("hags", "Twoja karta to obsługuje, a generowanie klatek tego wymaga.");
    }
    if pc.max_hz >= 100 {
        add("vrr", "Szybki monitor: przyda się, jeśli ma G-Sync albo FreeSync.");
    }
    if pc.laptop {
        tips.push("Laptop: nie zmieniam zasilania (grzanie i bateria). Graj na podłączonej ładowarce.".into());
    } else {
        add("usb_suspend", "Komputer stacjonarny: nie ma po co usypiać USB.");
        add("pcie_power", "Komputer stacjonarny: karta może mieć pełne łącze.");
        if pc.amd {
            tips.push("Procesor AMD: zostawiam plan „Zrównoważony”, Ryzen sam dobrze steruje taktowaniem.".into());
        } else if pc.hybrid {
            tips.push("Intel z rdzeniami P i E: zostawiam plan „Zrównoważony”, żeby Windows dobrze rozdzielał pracę.".into());
        } else {
            add("high_perf", "Starszy układ rdzeni na komputerze stacjonarnym: mniej wahań taktowania.");
        }
    }
    if pc.ram_gb > 0 && pc.ram_gb < 12 {
        add("bg_apps", "Masz mało RAM-u.");
        add("transparency", "Lżejszy pulpit dla słabszego sprzętu.");
        add("window_anim", "Lżejszy pulpit dla słabszego sprzętu.");
    }

    if pc.hz > 0 && pc.max_hz > pc.hz + 1 {
        tips.insert(0, format!("Monitor działa w {} Hz, a potrafi {} Hz. To największy darmowy zysk: zmień w ustawieniach ekranu.", pc.hz, pc.max_hz));
    }
    if pc.amd {
        tips.push("Zainstaluj najnowsze sterowniki chipsetu ze strony amd.com.".into());
        if pc.cpu.contains("X3D") {
            tips.push("Procesor X3D: zostaw włączony Tryb gry i Xbox Game Bar, pomagają dobrać właściwe rdzenie.".into());
        }
    }
    if pc.intel && ["i5-13", "i7-13", "i9-13", "i5-14", "i7-14", "i9-14"].iter().any(|n| pc.cpu.contains(n)) {
        tips.push("Intel 13./14. generacji: zaktualizuj BIOS płyty, nowe wersje poprawiają problemy ze stabilnością.".into());
    }
    if gpu_names.contains("NVIDIA") {
        tips.push("Panel NVIDIA, Ustawienia 3D: „Tryb zarządzania zasilaniem” na „Preferuj maksymalną wydajność” dla gier.".into());
        tips.push("Panel NVIDIA: „Tryb niskiego opóźnienia” na Włączone albo Ultra, w grach z Reflex zostaw włączony Reflex.".into());
        if pc.max_hz >= 100 {
            tips.push(format!(
                "Monitor z G-Sync: włącz G-Sync, V-Sync w panelu NVIDIA i limit {} FPS w grze. Zero rwania i małe opóźnienie.",
                pc.max_hz - 3
            ));
        }
        tips.push("Sterownik karty aktualizuj przez aplikację NVIDIA albo nvidia.com.".into());
    } else if gpu_names.contains("RADEON") {
        tips.push("Sterownik karty aktualizuj przez AMD Software albo amd.com.".into());
    }
    if !pc.laptop {
        tips.push("W BIOS-ie włącz profil XMP / EXPO, jeśli RAM działa poniżej prędkości z pudełka.".into());
    }
    if pc.disk_total_gb > 0 && pc.disk_free_gb * 10 < pc.disk_total_gb {
        tips.push("Na dysku C: zostało mniej niż 10% miejsca. Zwolnij trochę, Windows tego potrzebuje.".into());
    }
    Plan { tweaks, tips }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_depends_on_hardware_and_ids_exist() {
        let has = |p: &Plan, id: &str| p.tweaks.iter().any(|t| t.0 == id);
        let old = Pc { intel: true, ram_gb: 8, max_hz: 144, gpus: vec![("NVIDIA GeForce RTX 3060".into(), 12)], ..Default::default() };
        let plan = recommend(&old);
        assert!(has(&plan, "high_perf") && has(&plan, "bg_apps") && has(&plan, "hags"));
        assert!(plan.tweaks.iter().all(|t| crate::tweaks::find(t.0).is_some()));
        assert!(!has(&recommend(&Pc { amd: true, ..old.clone() }), "high_perf"));
        assert!(!has(&recommend(&Pc { laptop: true, ..old }), "usb_suspend"));
    }
}
