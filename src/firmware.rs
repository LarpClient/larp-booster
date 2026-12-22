//! Płyta, BIOS i pamięć z tabel SMBIOS oraz to, co Windows wie o ustawieniach z BIOS-u.
//! Wszystko tylko do odczytu: BIOS-u z systemu nie zmieniamy.

use windows::Win32::System::SystemInformation::{
    FIRMWARE_TYPE, FirmwareTypeUefi, GetFirmwareType, GetSystemFirmwareTable, RSMB,
};
use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};
use windows::Win32::System::TpmBaseServices::{TPM_DEVICE_INFO, Tbsi_GetDeviceInfo};

use crate::hardware::Pc;
use crate::reg::{self, Hive, Value};

#[derive(Clone, Default, Debug)]
pub struct Module {
    pub gb: u32,
    /// ile potrafi według płyty (MT/s)
    pub speed: u32,
    /// z jaką prędkością chodzi teraz
    pub configured: u32,
    pub part: String,
    pub slot: String,
    pub ddr: u8,
}

#[derive(Clone, Default)]
pub struct Firmware {
    pub maker: String,
    pub board: String,
    pub bios: String,
    /// data BIOS-u jako (rok, miesiąc, dzień)
    pub date: Option<(u32, u32, u32)>,
    pub uefi: bool,
    pub secure_boot: bool,
    /// 1 = TPM 1.2, 2 = TPM 2.0
    pub tpm: Option<u32>,
    pub virtualization: bool,
    pub modules: Vec<Module>,
}

/// Struktura SMBIOS: typ, część stała i teksty po niej.
struct Table<'a> {
    kind: u8,
    data: &'a [u8],
    strings: Vec<String>,
}

impl Table<'_> {
    fn byte(&self, at: usize) -> u8 {
        self.data.get(at).copied().unwrap_or(0)
    }

    fn word(&self, at: usize) -> u32 {
        u32::from(self.byte(at)) | u32::from(self.byte(at + 1)) << 8
    }

    fn text(&self, at: usize) -> String {
        match self.byte(at) {
            0 => String::new(),
            n => self.strings.get(n as usize - 1).map_or_else(String::new, |s| s.trim().to_string()),
        }
    }
}

fn parse(data: &[u8]) -> Vec<Table<'_>> {
    let mut tables = Vec::new();
    let mut at = 0;
    while at + 4 <= data.len() {
        let length = data[at + 1] as usize;
        if length < 4 || at + length > data.len() {
            break;
        }
        // po części stałej idą teksty zakończone zerem, a całość kończy drugie zero
        let mut end = at + length;
        let mut strings = Vec::new();
        while end < data.len() && data[end] != 0 {
            let stop = data[end..].iter().position(|&b| b == 0).map_or(data.len(), |p| end + p);
            strings.push(String::from_utf8_lossy(&data[end..stop]).into_owned());
            end = stop + 1;
        }
        tables.push(Table { kind: data[at], data: &data[at..at + length], strings });
        if data[at] == 127 {
            break;
        }
        at = end + if tables.last().is_some_and(|t| t.strings.is_empty()) { 2 } else { 1 };
    }
    tables
}

fn module(table: &Table) -> Option<Module> {
    let size = table.word(0x0C);
    if size == 0 || size == 0xFFFF {
        return None;
    }
    // 0x7FFF: właściwy rozmiar (w MB) jest w polu rozszerzonym
    let megabytes = if size == 0x7FFF {
        table.word(0x1C) | table.word(0x1E) << 16
    } else if size & 0x8000 != 0 {
        (size & 0x7FFF) / 1024
    } else {
        size
    };
    let ddr = match table.byte(0x12) {
        0x18 => 3,
        0x1A | 0x1E => 4,
        0x22 | 0x23 => 5,
        _ => 0,
    };
    Some(Module {
        gb: megabytes / 1024,
        speed: table.word(0x15),
        configured: table.word(0x20),
        part: table.text(0x1A),
        slot: table.text(0x10),
        ddr,
    })
}

fn date(text: &str) -> Option<(u32, u32, u32)> {
    // SMBIOS podaje miesiąc/dzień/rok
    let mut parts = text.split('/').map(|p| p.trim().parse::<u32>().ok());
    let (month, day, year) = (parts.next()??, parts.next()??, parts.next()??);
    Some((if year < 100 { 1900 + year } else { year }, month, day))
}

fn smbios(into: &mut Firmware) {
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut raw = vec![0u8; size as usize];
    if size < 8 || unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut raw)) } != size {
        return;
    }
    // nagłówek Windowsa ma 8 bajtów, dalej czyste tabele
    for table in parse(&raw[8..]) {
        match table.kind {
            0 => {
                into.bios = table.text(0x05);
                into.date = date(&table.text(0x08));
            }
            2 if into.board.is_empty() => {
                into.maker = table.text(0x04);
                into.board = table.text(0x05);
            }
            17 => into.modules.extend(module(&table)),
            _ => {}
        }
    }
}

fn virtualization() -> bool {
    // gdy działa hiperwizor Windowsa, flaga z płyty znika, ale wtedy wirtualizacja na pewno jest włączona
    #[allow(unused_unsafe)]
    let hypervisor = unsafe { std::arch::x86_64::__cpuid(1) }.ecx & (1 << 31) != 0;
    hypervisor || unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) }.as_bool()
}

fn tpm() -> Option<u32> {
    let mut info = TPM_DEVICE_INFO::default();
    let result = unsafe { Tbsi_GetDeviceInfo(size_of::<TPM_DEVICE_INFO>() as u32, (&raw mut info).cast()) };
    (result == 0).then_some(info.tpmVersion)
}

pub fn read() -> Firmware {
    let mut firmware = Firmware::default();
    smbios(&mut firmware);
    let mut kind = FIRMWARE_TYPE::default();
    firmware.uefi = unsafe { GetFirmwareType(&mut kind) }.is_ok() && kind == FirmwareTypeUefi;
    let secure = reg::read(Hive::Machine, r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled");
    firmware.secure_boot = secure == Some(Value::Dword(1));
    firmware.tpm = tpm();
    firmware.virtualization = virtualization();
    firmware
}

/// Prędkość, na którą kość jest sprzedawana, odczytana z numeru części (gdy da się rozpoznać).
pub fn rated_speed(part: &str) -> Option<u32> {
    const KNOWN: [u32; 27] = [
        2133, 2400, 2666, 2933, 3000, 3200, 3333, 3466, 3600, 3733, 3866, 4000, 4133, 4266, 4400, 4600, 4800, 5200, 5600, 6000, 6200,
        6400, 6600, 6800, 7200, 7600, 8000,
    ];
    let standard = |speed: u32| KNOWN.iter().copied().min_by_key(|k| k.abs_diff(speed)).filter(|k| k.abs_diff(speed) <= 70);
    let part = part.trim().to_uppercase();
    // Kingston i jego wersje dla producentów: HX432…, KF560…, KVR26…, MSI24D4…
    for prefix in ["HX4", "KF4", "KF5", "KVR", "MSI"] {
        if let Some(rest) = part.strip_prefix(prefix) {
            let two: String = rest.chars().take(2).collect();
            if two.len() == 2 && two.chars().all(|c| c.is_ascii_digit()) {
                return standard(two.parse::<u32>().ok()? * 100);
            }
        }
    }
    // Corsair, G.Skill, TeamGroup: cztery cyfry w środku, np. …B3200C16 albo F4-3600C18
    part.split(|c: char| !c.is_ascii_digit())
        .filter(|run| run.len() == 4)
        .filter_map(|run| run.parse::<u32>().ok())
        .find_map(standard)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// ustawione dobrze
    Good,
    /// warto to zmienić
    Fix,
    /// z Windowsa nie widać, trzeba zajrzeć
    Check,
    /// tylko do wiadomości
    Info,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Risk {
    Safe,
    Careful,
    Leave,
}

pub struct Setting {
    pub id: &'static str,
    pub name: &'static str,
    pub state: State,
    pub status: String,
    pub risk: Risk,
    pub gain: String,
    pub path: String,
    pub warning: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Vendor {
    Msi,
    Asus,
    Gigabyte,
    Asrock,
    Other,
}

impl Firmware {
    pub fn vendor(&self) -> Vendor {
        let maker = self.maker.to_lowercase();
        if maker.contains("micro-star") || maker.contains("msi") {
            Vendor::Msi
        } else if maker.contains("asus") {
            Vendor::Asus
        } else if maker.contains("gigabyte") {
            Vendor::Gigabyte
        } else if maker.contains("asrock") {
            Vendor::Asrock
        } else {
            Vendor::Other
        }
    }

    /// Klawisz, który zaraz po włączeniu otwiera BIOS.
    pub fn key(&self) -> &'static str {
        match self.vendor() {
            Vendor::Msi | Vendor::Gigabyte => "DEL",
            Vendor::Asus | Vendor::Asrock => "DEL albo F2",
            Vendor::Other => "DEL albo F2",
        }
    }

    pub fn support_page(&self) -> &'static str {
        match self.vendor() {
            Vendor::Msi => "https://www.msi.com/support",
            Vendor::Asus => "https://www.asus.com/support/",
            Vendor::Gigabyte => "https://www.gigabyte.com/Support",
            Vendor::Asrock => "https://www.asrock.com/support/",
            Vendor::Other => "https://support.microsoft.com/pl-pl/windows",
        }
    }

    /// Menu w kolejności: MSI, ASUS, Gigabyte, ASRock, inne.
    fn menu(&self, paths: [&str; 5]) -> String {
        paths[self.vendor() as usize].to_string()
    }
}

/// Czy karta w ogóle zna Resizable BAR (RTX 30+, RX 5000+, Intel Arc).
fn rebar_capable(gpu: &str) -> bool {
    let name = gpu.to_uppercase();
    ["RTX 30", "RTX 40", "RTX 50", "RX 5", "RX 6", "RX 7", "RX 9", "ARC A", "ARC B"].iter().any(|n| name.contains(n))
        && !name.contains("RX 570")
        && !name.contains("RX 580")
        && !name.contains("RX 590")
        && !name.contains("RX 550")
        && !name.contains("RX 560")
}

fn memory_speed(fw: &Firmware) -> (State, String, String) {
    let Some(slowest) = fw.modules.iter().min_by_key(|m| m.configured) else {
        return (State::Check, "Nie odczytałem pamięci".into(), "Włącza prędkość, za którą zapłaciłeś przy zakupie pamięci.".into());
    };
    let now = slowest.configured;
    let rated = rated_speed(&slowest.part);
    match rated {
        Some(rated) if now + 70 < rated => (
            State::Fix,
            format!("Działa {now}, a potrafi {rated}"),
            format!("Pamięć chodzi poniżej prędkości z pudełka. Po włączeniu profilu zwykle kilka-kilkanaście % więcej FPS w grach."),
        ),
        Some(rated) => (State::Good, format!("{now} MT/s (kość na {rated})"), "Pamięć chodzi z pełną prędkością, nie ma nic do zrobienia.".into()),
        None if slowest.speed > now + 70 => (State::Fix, format!("Działa {now} z {}", slowest.speed), "Włącz profil, żeby pamięć chodziła pełną prędkością.".into()),
        None => (State::Check, format!("Teraz {now} MT/s"), "Porównaj z liczbą na pudełku pamięci; jeśli tam jest więcej, włącz profil.".into()),
    }
}

/// Lista ustawień z BIOS-u z tym, co da się sprawdzić z Windowsa.
/// `bar1_mb`: okno pamięci karty NVIDIA (powyżej 512 MB znaczy, że Resizable BAR działa).
pub fn settings(fw: &Firmware, pc: &Pc, bar1_mb: Option<u64>) -> Vec<Setting> {
    let mut list = Vec::new();
    let mut add = |id, name, state, status: String, risk, gain: String, path: String, warning| {
        list.push(Setting { id, name, state, status, risk, gain, path, warning });
    };

    let (state, status, gain) = memory_speed(fw);
    add(
        "xmp", "Profil pamięci (XMP / EXPO)", state, status, Risk::Safe, gain,
        fw.menu([
            "Ekran startowy BIOS-u: przycisk XMP, albo menu OC → Extreme Memory Profile (na AMD: A-XMP / EXPO).",
            "Ai Tweaker → Ai Overclock Tuner → XMP I (na AMD: EXPO albo DOCP).",
            "Tweaker → Extreme Memory Profile (XMP) → Profile 1.",
            "OC Tweaker → Load XMP Setting.",
            "Menu podkręcania → XMP / EXPO / DOCP.",
        ]),
        "Gdyby komputer był niestabilny, wyłącz profil. Płyta sama wraca do ustawień domyślnych po kilku nieudanych startach.",
    );

    if !fw.modules.is_empty() {
        let total: u32 = fw.modules.iter().map(|m| m.gb).sum();
        let (state, status) = if fw.modules.len() == 1 {
            (State::Fix, format!("Jedna kość {total} GB"))
        } else {
            (State::Good, format!("{} kości, {total} GB", fw.modules.len()))
        };
        add(
            "channels", "Dwa kanały pamięci", state, status, Risk::Safe,
            "Dwie takie same kości dają procesorowi dwa razy szerszą drogę do pamięci. Przy jednej gry tracą nawet 20-30% FPS.".into(),
            if pc.laptop { "To nie ustawienie: druga kość w wolnym gnieździe (jeśli laptop je ma).".into() } else { "To nie ustawienie: przy dwóch kościach gniazda A2 i B2 (drugie i czwarte od procesora).".into() },
            "Kości przekładaj tylko przy wyłączonym i odłączonym komputerze.",
        );
    }

    let turbo_name = if pc.amd { "Core Performance Boost / PBO" } else { "Turbo Boost" };
    add(
        "turbo", turbo_name, State::Check, "Sprawdzi to test komputera".into(), Risk::Safe,
        "Procesor sam przyspiesza ponad bazowe taktowanie, gdy ma zapas temperatury. Ma być włączone.".into(),
        if pc.amd {
            fw.menu(["OC → CPU Features → Core Performance Boost: Enabled.", "Ai Tweaker → Core Performance Boost: Auto.", "Tweaker → CPU Clock Control → Core Performance Boost.", "OC Tweaker → CPU Configuration.", "Menu procesora → Core Performance Boost."])
        } else {
            fw.menu(["OC → CPU Features → Intel Turbo Boost: Enabled.", "Ai Tweaker → Turbo Mode: Enabled.", "Tweaker → Intel Turbo Boost Technology: Enabled.", "OC Tweaker → CPU Configuration → Intel Turbo Boost.", "Menu procesora → Turbo Boost."])
        },
        "Bez znaczenia dla gwarancji: to fabryczna funkcja procesora.",
    );

    let smt = if pc.amd { "SMT" } else { "Hyper-Threading" };
    let threaded = pc.threads > pc.cores;
    add(
        "smt", "Dwa wątki na rdzeń (HT / SMT)",
        if threaded { State::Good } else { State::Check },
        if threaded { format!("Włączone: {} wątków", pc.threads) } else { "Wyłączone albo procesor tego nie ma".into() },
        Risk::Safe,
        format!("{smt} pozwala rdzeniowi robić dwie rzeczy naraz. Pomaga w nowych grach i przy streamowaniu."),
        fw.menu(["OC → CPU Features → Hyper-Threading / SMT Mode.", "Advanced → CPU Configuration → Hyper-Threading / SMT.", "Tweaker → Advanced CPU Settings.", "Advanced → CPU Configuration.", "Menu procesora → Hyper-Threading / SMT."]),
        "Procesory bez tej funkcji po prostu nie mają takiej opcji.",
    );

    add(
        "virtualization", "Wirtualizacja",
        if fw.virtualization { State::Good } else { State::Info },
        if fw.virtualization { "Włączona".into() } else { "Wyłączona".into() },
        Risk::Safe,
        "Potrzebna do emulatorów Androida (BlueStacks, LDPlayer), WSL i maszyn wirtualnych. Do samych gier nie.".into(),
        if pc.amd {
            fw.menu(["OC → CPU Features → SVM Mode.", "Advanced → CPU Configuration → SVM Mode.", "Tweaker → Advanced CPU Settings → SVM Mode.", "Advanced → CPU Configuration → SVM Mode.", "Menu procesora → SVM."])
        } else {
            fw.menu(["OC → CPU Features → Intel Virtualization Tech.", "Advanced → CPU Configuration → Intel Virtualization Technology.", "Tweaker → Advanced CPU Settings → VT-d / Virtualization.", "Advanced → CPU Configuration → Intel Virtualization.", "Menu procesora → Intel VT-x."])
        },
        "Nie zmienia nic w grach ani w bezpieczeństwie plików.",
    );

    let (state, status) = match fw.tpm {
        Some(2) => (State::Good, "TPM 2.0 działa".to_string()),
        Some(_) => (State::Fix, "Stare TPM 1.2".to_string()),
        None => (State::Fix, "Brak albo wyłączone".to_string()),
    };
    add(
        "tpm", "TPM 2.0 (PTT / fTPM)", state, status, Risk::Careful,
        "Wymaga go Windows 11 i część anty-cheatów (np. Valorant, Battlefield 6).".into(),
        if pc.amd {
            fw.menu(["Settings → Security → Trusted Computing → Security Device Support, potem AMD fTPM.", "Advanced → AMD fTPM configuration → Firmware TPM.", "Settings → Miscellaneous → AMD CPU fTPM: Enabled.", "Advanced → CPU Configuration → AMD fTPM switch.", "Menu zabezpieczeń → fTPM."])
        } else {
            fw.menu(["Settings → Security → Trusted Computing → Security Device Support: Enable, TPM Device: PTT.", "Advanced → PCH-FW Configuration → PTT: Enable.", "Settings → Miscellaneous → Intel Platform Trust Technology (PTT).", "Security → Intel Platform Trust Technology.", "Menu zabezpieczeń → PTT / TPM."])
        },
        "Nie czyść TPM. Jeśli dysk szyfruje BitLocker, najpierw zapisz klucz odzyskiwania (account.microsoft.com/devices/recoverykey).",
    );

    add(
        "secureboot", "Bezpieczny rozruch (Secure Boot)",
        if fw.secure_boot { State::Good } else { State::Fix },
        if fw.secure_boot { "Włączony".into() } else { "Wyłączony".into() },
        Risk::Careful,
        "Płyta uruchamia tylko podpisany system. Wymagają go m.in. Battlefield 6, Call of Duty i Valorant na Windows 11.".into(),
        fw.menu(["Settings → Advanced → Windows OS Configuration → Secure Boot: Enabled.", "Boot → Secure Boot → OS Type: Windows UEFI mode.", "Boot → Secure Boot → Secure Boot Enable.", "Security → Secure Boot → Enabled.", "Menu rozruchu albo zabezpieczeń → Secure Boot."]),
        if fw.uefi { "Przed zmianą zapisz klucz BitLocker, jeśli używasz szyfrowania dysku." } else { "Masz rozruch Legacy: NIE włączaj w ciemno, bo Windows nie wstanie. Najpierw trzeba przerobić dysk na GPT (mbr2gpt)." },
    );

    add(
        "uefi", "Tryb rozruchu UEFI / CSM",
        if fw.uefi { State::Good } else { State::Info },
        if fw.uefi { "UEFI".into() } else { "Legacy (CSM)".into() },
        Risk::Leave,
        "Nowy sposób uruchamiania. Potrzebny do Secure Boot i Resizable BAR.".into(),
        fw.menu(["Settings → Advanced → Windows OS Configuration → BIOS UEFI/CSM Mode.", "Boot → CSM (Compatibility Support Module).", "Boot → CSM Support.", "Boot → CSM.", "Menu rozruchu → CSM."]),
        "Przełączenie przy zainstalowanym Windowsie może sprawić, że system się nie uruchomi. Jeśli działa, zostaw.",
    );

    let gpu = pc.gpus.first().map_or("", |g| g.0.as_str());
    let rebar_on = bar1_mb.is_some_and(|mb| mb > 512);
    let (state, status) = if !rebar_capable(gpu) {
        (State::Info, "Twoja karta tego nie obsługuje".to_string())
    } else if rebar_on {
        (State::Good, "Działa".to_string())
    } else if bar1_mb.is_some() {
        (State::Fix, "Wyłączony".to_string())
    } else {
        (State::Check, "Sprawdź w BIOS-ie".to_string())
    };
    add(
        "rebar", "Resizable BAR (Smart Access Memory)", state, status, Risk::Safe,
        "Procesor widzi całą pamięć karty naraz. W części gier kilka-kilkanaście % więcej FPS.".into(),
        fw.menu(["Settings → Advanced → PCIe Sub-system Settings → Above 4G memory i Re-Size BAR Support.", "Advanced → PCI Subsystem Settings → Above 4G Decoding i Re-Size BAR.", "Settings → IO Ports → Above 4G Decoding i Re-Size BAR Support.", "Advanced → PCI Configuration → Above 4G Decoding, Re-Size BAR.", "Menu PCIe → Above 4G + Resizable BAR."]),
        "Wymaga trybu UEFI (bez CSM).",
    );

    add(
        "fans", "Krzywa wentylatorów", State::Check, "Ustaw po swojemu".into(), Risk::Safe,
        "Ciszej na pulpicie, chłodniej w grze. Przykład: 30% do 40°C, 60% przy 65°C, 100% od 80°C.".into(),
        fw.menu(["Ekran startowy → Hardware Monitor (F6 w niektórych wersjach).", "F6: Q-Fan Control.", "F6: Smart Fan 6.", "H/W Monitor → Fan-Tastic Tuning.", "Hardware Monitor / Fan Control."]),
        "Nie ustawiaj 0% na wentylatorze procesora.",
    );

    add(
        "fastboot", "Szybki rozruch płyty (Fast Boot)", State::Check, "Twój wybór".into(), Risk::Safe,
        "Komputer startuje o kilka sekund szybciej.".into(),
        fw.menu(["Settings → Boot → Fast Boot (albo Advanced → Windows OS Configuration → MSI Fast Boot).", "Boot → Boot Configuration → Fast Boot.", "Boot → Fast Boot.", "Boot → Fast Boot.", "Menu rozruchu → Fast Boot."]),
        "Trudniej wtedy trafić w klawisz do BIOS-u; wejdziesz przyciskiem z tej zakładki.",
    );

    let intel_igpu = pc.intel && !pc.cpu.contains("KF ") && !pc.cpu.to_uppercase().split_whitespace().any(|w| w.ends_with('F'));
    if intel_igpu {
        add(
            "igpu", "Zintegrowana grafika procesora", State::Info, "Zwykle zostaw Auto".into(), Risk::Careful,
            "Wyłączenie zwalnia trochę pamięci, ale znika Quick Sync (nagrywanie, streamowanie) i obraz z wyjść płyty.".into(),
            fw.menu(["Settings → Advanced → Integrated Graphics Configuration.", "Advanced → System Agent → Graphics Configuration.", "Settings → IO Ports → Integrated Graphics.", "Advanced → Chipset Configuration.", "Menu grafiki → Primary Display / iGPU."]),
            "Monitor podłączaj zawsze do karty graficznej, nie do płyty.",
        );
    }

    add(
        "cstates", "Oszczędzanie energii procesora (C-States, EIST)", State::Info, "Zostaw włączone".into(), Risk::Leave,
        "Wyłączanie daje znikomy zysk w opóźnieniach, a komputer grzeje się i bierze prąd cały czas.".into(),
        fw.menu(["OC → CPU Features → Intel C-State / EIST.", "Advanced → CPU Configuration.", "Tweaker → Advanced CPU Settings.", "Advanced → CPU Configuration.", "Menu procesora."]),
        "Poradniki z internetu lubią to wyłączać; dla zwykłego grania nie warto.",
    );

    add(
        "sata", "Tryb dysków SATA (AHCI / RAID)", State::Info, "Nie ruszaj".into(), Risk::Leave,
        "Ma zostać tak, jak było przy instalacji Windowsa.".into(),
        fw.menu(["Settings → Advanced → Integrated Peripherals → SATA Mode.", "Advanced → PCH Storage Configuration.", "Settings → IO Ports → SATA Configuration.", "Advanced → Storage Configuration.", "Menu dysków."]),
        "Zmiana kończy się niebieskim ekranem przy starcie.",
    );

    let unlocked = pc.amd || pc.cpu.split_whitespace().any(|w| w.contains("-") && (w.ends_with('K') || w.ends_with("KF") || w.ends_with("KS")));
    if unlocked && !pc.laptop {
        add(
            "oc", "Podkręcanie procesora", State::Info, "Procesor to potrafi".into(), Risk::Careful,
            "Kilka-kilkanaście % mocy za więcej ciepła. Ma sens tylko z porządnym chłodzeniem.".into(),
            fw.menu(["Menu OC: CPU Ratio i CPU Core Voltage.", "Ai Tweaker: CPU Core Ratio.", "Tweaker: CPU Clock Ratio.", "OC Tweaker: CPU Ratio.", "Menu podkręcania."]),
            "Złe napięcie może trwale uszkodzić procesor. Bez doświadczenia zostaw na Auto.",
        );
    }

    let age_year = fw.date.map(|d| d.0);
    let old = age_year.is_some_and(|y| y + 3 <= crate::fx::today().year());
    let version = match fw.date {
        Some((year, month, day)) => format!("{} z {day:02}.{month:02}.{year}", fw.bios),
        None => fw.bios.clone(),
    };
    add(
        "update", "Aktualizacja BIOS-u", if old { State::Check } else { State::Info }, version, Risk::Careful,
        "Nowsze wersje poprawiają stabilność, obsługę pamięci i łatają dziury w procesorze.".into(),
        fw.menu(["Plik ze strony msi.com na pendrive (FAT32), potem w BIOS-ie M-Flash.", "Plik ze strony asus.com na pendrive, potem Tool → EZ Flash 3.", "Plik ze strony gigabyte.com na pendrive, potem Q-Flash (F8).", "Plik ze strony asrock.com na pendrive, potem Tool → Instant Flash.", "Narzędzie do aktualizacji w BIOS-ie, plik tylko od producenta płyty."]),
        "Tylko plik dokładnie do twojego modelu. Nie wyłączaj prądu w trakcie: przerwana aktualizacja może uszkodzić płytę.",
    );
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rated_speed_from_part_numbers() {
        for (part, speed) in [
            ("MSI24D4S7D8MB-16    ", Some(2400)),
            ("CMK16GX4M2B3200C16", Some(3200)),
            ("F4-3600C18-16GVK", Some(3600)),
            ("KF432C16BB/8", Some(3200)),
            ("KF560C36BBE-16", Some(6000)),
            ("KVR26N19S8/8", Some(2666)),
            ("M471A2K43CB1-CTD", None),
            ("", None),
        ] {
            assert_eq!(rated_speed(part), speed, "{part}");
        }
    }

    #[test]
    fn smbios_tables_are_split() {
        // typ 2 z dwoma tekstami, potem koniec (typ 127)
        let data = [2u8, 6, 0, 0, 1, 2, b'M', b'S', b'I', 0, b'Z', 0, 0, 127, 4, 1, 0, 0, 0];
        let tables = parse(&data);
        assert_eq!(tables.len(), 2);
        assert_eq!((tables[0].text(0x04), tables[0].text(0x05)), ("MSI".to_string(), "Z".to_string()));
        assert_eq!(date("11/16/2017"), Some((2017, 11, 16)));
    }

    #[test]
    fn slow_memory_is_reported() {
        let mut fw = Firmware { modules: vec![Module { gb: 16, speed: 2133, configured: 2133, part: "CMK16GX4M2B3200C16".into(), ..Default::default() }], ..Default::default() };
        let pc = Pc { intel: true, cores: 6, threads: 12, ..Default::default() };
        let state = |fw: &Firmware, id: &str| settings(fw, &pc, None).into_iter().find(|s| s.id == id).map(|s| s.state);
        assert_eq!(state(&fw, "xmp"), Some(State::Fix));
        assert_eq!(state(&fw, "channels"), Some(State::Fix));
        fw.modules[0].configured = 3200;
        assert_eq!(state(&fw, "xmp"), Some(State::Good));
    }
}
