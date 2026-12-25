//! Lista tweaków i ich włączanie / cofanie.

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    ANIMATIONINFO, HWND_BROADCAST, SMTO_ABORTIFHUNG, SPI_GETANIMATION, SPI_SETANIMATION, SPI_SETMOUSE, SPIF_SENDCHANGE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageTimeoutW, SystemParametersInfoW, WM_SETTINGCHANGE,
};
use windows::core::w;

use crate::reg::{self, Hive, Value};

#[derive(PartialEq, Clone, Copy)]
pub enum Risk {
    Safe,
    Careful,
}

#[derive(Clone, Copy)]
pub enum Val {
    D(u32),
    S(&'static str),
    /// wartości nie ma w rejestrze
    No,
}

impl Val {
    fn value(self) -> Option<Value> {
        match self {
            Val::D(n) => Some(Value::Dword(n)),
            Val::S(s) => Some(Value::Text(s.into())),
            Val::No => None,
        }
    }
}

pub enum Op {
    /// `on`: po włączeniu tweaka, `off`: domyślna wartość Windowsa
    Reg { path: &'static str, name: &'static str, on: Val, off: Val },
    /// jeden wpis `Klucz=wartość;` w dłuższym tekście, reszta zostaje
    Entry { path: &'static str, name: &'static str, key: &'static str, on: &'static str },
    /// aktywny plan zasilania
    PowerPlan(&'static str),
    /// ustawienie bieżącego planu zasilania (podgrupa, ustawienie, włączone, domyślne)
    Power { sub: &'static str, setting: &'static str, on: u32, off: u32 },
    /// klucz użytkownika `key\sub` z pustą wartością domyślną; wyłączenie usuwa cały `key`
    Key { key: &'static str, sub: &'static str },
}

pub struct Tweak {
    pub id: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    pub what: &'static str,
    pub gain: &'static str,
    pub group: &'static str,
    pub risk: Risk,
    /// HKLM: wymaga zgody administratora
    pub admin: bool,
    pub restart: bool,
    pub ops: &'static [Op],
}

pub const GROUPS: [&str; 8] = ["Gry", "Sterowanie", "Zasilanie", "Sieć i system", "Odchudzanie", "Prywatność", "Eksplorator i pasek", "Wygląd"];

/// Gotowe zestawy na jedno kliknięcie; tylko bezpieczne tweaki.
pub const PROFILES: [(&str, &[&str]); 5] = [
    ("Max FPS", &[
        "game_mode", "capture_off", "gamebar_popups", "windowed_opt", "core_parking", "cooling_active", "delivery_p2p",
        "widgets_off", "recall_off", "preinstalled", "svc_diagtrack", "ceip_off", "appcompat_off",
    ]),
    ("Lżejszy Windows", &[
        "svc_diagtrack", "svc_dmwap", "ceip_off", "appcompat_off", "recall_off", "widgets_off", "search_highlights",
        "maps_update", "device_meta", "preinstalled", "svc_maps", "paint_ai", "notepad_ai", "click_to_do", "ink_off", "svc_retail",
        "app_archive",
    ]),
    ("Gracz", &["game_mode", "capture_off", "gamebar_popups", "windowed_opt", "mouse_accel", "sticky_keys", "delivery_p2p", "no_auto_reboot", "accidental_keys"]),
    ("Prywatność", &["ad_id", "tailored", "suggestions", "silent_apps", "typing_data", "feedback_off", "lock_ads", "welcome_off", "activity_off", "telemetry_min",
        "search_history", "cloud_search", "typing_insights", "ad_policy", "cloud_clipboard"]),
    ("Czysty pulpit", &["sync_ads", "taskview", "snap_flyout", "shake_off", "end_task", "extensions", "snap_assist", "chat_icon", "gallery_off"]),
];

include!("tweak_list.rs");

/// Ile tweak może dać klatek. To ocena tego, na co wpływa, a nie pomiar na tym komputerze.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fps {
    Big,
    Medium,
    Small,
    None,
}

pub const FPS_TIERS: [Fps; 4] = [Fps::Big, Fps::Medium, Fps::Small, Fps::None];

impl Fps {
    pub fn label(self) -> &'static str {
        match self {
            Fps::Big => "Duży boost",
            Fps::Medium => "Średni boost",
            Fps::Small => "Mały boost",
            Fps::None => "Bez FPS",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Fps::Big => "Potrafią dać wyraźnie więcej klatek, o ile to, co wyłączają, było u ciebie włączone.",
            Fps::Medium => "Trochę więcej klatek albo wyraźnie mniej przycięć.",
            Fps::Small => "Zwalniają zasoby w tle; w średnim FPS różnica jest zwykle w granicach błędu.",
            Fps::None => "Wygoda, prywatność i wygląd. Na klatki nie wpływają.",
        }
    }
}

const BIG: &[&str] = &["vbs_off", "hvci_off", "high_perf"];
const MEDIUM: &[&str] = &[
    "game_mode", "capture_off", "hags", "core_parking", "cpu_boost", "energy_pref", "power_throttling", "bg_apps", "edge_bg",
    "chrome_bg", "maintenance_off",
];
const SMALL: &[&str] = &[
    "windowed_opt", "fse_global", "mm_games", "responsiveness", "foreground_boost", "cpu_min", "cooling_active", "usb_suspend",
    "pcie_power", "timer_global", "svc_sysmain", "svc_search", "svc_diagtrack", "ceip_off", "appcompat_off", "store_updates",
    "delivery_p2p", "preinstalled", "silent_apps", "onedrive_off", "phone_link", "xbox_services", "edge_extras", "widgets_off",
    "recall_off", "copilot_off", "nv_telemetry", "transparency", "window_anim",
];

pub fn fps(id: &str) -> Fps {
    if BIG.contains(&id) {
        Fps::Big
    } else if MEDIUM.contains(&id) {
        Fps::Medium
    } else if SMALL.contains(&id) {
        Fps::Small
    } else {
        Fps::None
    }
}

/// Co może popsuć albo zmienić tweak z etykietą „Przeczytaj najpierw”.
pub fn caveat(id: &str) -> Option<&'static str> {
    Some(match id {
        "hags" => "Na części starszych kart powoduje przycinanie. Po restarcie sprawdź grę.",
        "mm_games" => "Zmienia ustawienia harmonogramu systemu; efekt bywa żaden.",
        "responsiveness" => "Muzyka i nagrywanie mogą trzeszczeć przy mocno obciążonym procesorze.",
        "high_perf" => "Więcej prądu, ciepła i hałasu wentylatorów.",
        "pcie_power" => "Karta graficzna pobiera trochę więcej prądu w spoczynku.",
        "fast_startup" => "Komputer będzie uruchamiał się kilka sekund dłużej.",
        "net_throttle" => "Przy starych kartach sieciowych dźwięk może przerywać w trakcie pobierania.",
        "bg_apps" => "Aplikacje ze Sklepu mogą przestać wysyłać powiadomienia.",
        "foreground_boost" => "Programy w tle, np. nagrywanie, dostają mniej czasu procesora.",
        "power_throttling" => "Na laptopie bateria schodzi wyraźnie szybciej.",
        "mpo_off" => "Bez problemu z miganiem nic nie da, a wideo może brać więcej GPU.",
        "cpu_min" => "Procesor cały czas na wysokich obrotach: cieplej i głośniej.",
        "hybrid_sleep" => "Zanik prądu w uśpieniu oznacza utratę niezapisanej pracy.",
        "hung_apps" => "Program może nie zdążyć zapisać danych przy zamykaniu systemu.",
        "service_timeout" => "Serwery i bazy danych mogą nie zdążyć zamknąć się poprawnie.",
        "wer_off" => "Po awariach trudniej znaleźć przyczynę.",
        "speech_off" => "Dyktowanie (Win+H) przestanie działać.",
        "edge_bg" => "Edge pokaże „zarządzane przez organizację” i wolniej się otworzy.",
        "store_updates" => "Aplikacje ze Sklepu trzeba aktualizować ręcznie, inaczej zostaną stare.",
        "wu_drivers" => "Nowe urządzenie może wymagać ręcznej instalacji sterownika.",
        "svc_sysmain" => "Programy i gry z dysku HDD mogą otwierać się wolniej.",
        "svc_search" => "Wyszukiwanie plików w Start i Eksploratorze będzie bardzo wolne.",
        "svc_wer" => "Windows nie zbierze informacji o awariach.",
        "svc_spooler" => "Drukowanie przestanie działać, także do PDF.",
        "svc_trkwks" => "Skrót do przeniesionego pliku sam się nie naprawi.",
        "svc_pca" => "Stare gry nie dostaną podpowiedzi trybu zgodności.",
        "location_off" => "Mapy, pogoda i „znajdź moje urządzenie” przestaną znać położenie.",
        "fse_global" => "Alt+Tab będzie wolniejszy, a w nowych grach DirectX 12 nic to nie zmienia.",
        "tdr_delay" => "Gdy sterownik naprawdę się zawiesi, czarny ekran potrwa kilka sekund dłużej.",
        "hvci_off" => "Słabsza ochrona przed złośliwymi sterownikami. Niektóre anty-cheaty wymagają, żeby było włączone.",
        "timer_global" => "Trochę większy pobór prądu; nowe gry i tak same o to dbają.",
        "ipv4_first" => "W nietypowych sieciach tylko z IPv6 coś może przestać działać.",
        "ntfs_short" => "Bardzo stare instalatory mogą przestać działać.",
        "auto_end" => "Niezapisana praca przepadnie przy wyłączaniu komputera.",
        "xbox_services" => "Gry z Game Pass, zapisy w chmurze Xbox i bezprzewodowe pady Xbox mogą przestać działać.",
        "edge_extras" => "Edge pokaże „zarządzane przez organizację”.",
        "onedrive_off" => "Pliki trzymane tylko w chmurze nie otworzą się, dopóki tego nie cofniesz.",
        "phone_link" => "Aplikacja „Łącze z telefonem” przestanie działać.",
        "edge_telemetry" => "Edge pokaże „zarządzane przez organizację”.",
        "find_device" => "Zgubionego laptopa nie namierzysz z konta.",
        "vbs_off" => "Słabsza ochrona systemu. WSL2, maszyny wirtualne i niektóre anty-cheaty mogą przestać działać.",
        "cpu_boost" => "Więcej ciepła i hałasu; na laptopie krótsza bateria.",
        "energy_pref" => "Procesor bierze więcej prądu także przy zwykłej pracy.",
        "maintenance_off" => "Dyski nie będą same optymalizowane (TRIM, defragmentacja). Rób to czasem ręcznie.",
        "chrome_bg" => "Chrome pokaże „zarządzane przez organizację”, a rozszerzenia nie działają po zamknięciu.",
        "toasts_off" => "Nie zobaczysz powiadomień z komunikatorów, poczty ani alarmów z aplikacji.",
        _ => return None,
    })
}

pub fn find(id: &str) -> Option<&'static Tweak> {
    TWEAKS.iter().find(|t| t.id == id)
}

fn hive(tweak: &Tweak) -> Hive {
    if tweak.admin { Hive::Machine } else { Hive::User }
}

const NO_WINDOW: u32 = 0x0800_0000;

fn powercfg(args: &[&str]) -> Result<String, String> {
    let out = Command::new(crate::system::windows_tool("powercfg")).args(args).creation_flags(NO_WINDOW).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("powercfg: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn active_plan() -> Option<String> {
    let text = powercfg(&["/getactivescheme"]).ok()?;
    text.split_whitespace().find(|w| w.len() == 36 && w.matches('-').count() == 4).map(str::to_lowercase)
}

/// Wartość dla zasilacza; opisy powercfg są tłumaczone, więc liczą się tylko liczby 0x….
fn power_value(sub: &str, setting: &str) -> Option<u32> {
    let text = powercfg(&["/qh", "SCHEME_CURRENT", sub, setting]).ok()?;
    let numbers: Vec<u32> = text
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("0x").and_then(|h| u32::from_str_radix(h, 16).ok()))
        .collect();
    numbers.len().checked_sub(2).map(|i| numbers[i])
}

fn set_power(sub: &str, setting: &str, value: u32) -> Result<(), String> {
    powercfg(&["/setacvalueindex", "SCHEME_CURRENT", sub, setting, &value.to_string()])?;
    powercfg(&["/setactive", "SCHEME_CURRENT"]).map(drop)
}

/// Podmienia albo usuwa (`value = None`) wpis `key=…;`.
fn with_entry(text: &str, key: &str, value: Option<&str>) -> String {
    let mut parts: Vec<String> =
        text.split(';').filter(|p| !p.is_empty() && p.split('=').next() != Some(key)).map(String::from).collect();
    if let Some(value) = value {
        parts.push(format!("{key}={value}"));
    }
    parts.iter().map(|p| format!("{p};")).collect()
}

fn entry_of(text: &str, key: &str) -> Option<String> {
    text.split(';').find_map(|p| p.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v.to_string()))
}

fn text_at(hive: Hive, path: &str, name: &str) -> String {
    match reg::read(hive, path, name) {
        Some(Value::Text(s)) => s,
        _ => String::new(),
    }
}

/// Zmienia wpis w tekście, pamiętając poprzedni stan tego jednego wpisu.
pub fn set_entry(path: &str, name: &str, key: &str, value: &str) -> Result<(), String> {
    let text = text_at(Hive::User, path, name);
    let id = format!("{path}|{name}|{key}");
    reg::remember(Hive::User, &id, entry_of(&text, key).map(Value::Text).as_ref())?;
    reg::write(Hive::User, path, name, Some(&Value::Text(with_entry(&text, key, Some(value)))))
}

pub fn restore_entry(path: &str, name: &str, key: &str) -> Result<(), String> {
    let id = format!("{path}|{name}|{key}");
    let old = match reg::recall(Hive::User, &id) {
        Some(Some(Value::Text(s))) => Some(s),
        _ => None,
    };
    let text = with_entry(&text_at(Hive::User, path, name), key, old.as_deref());
    let value = (!text.is_empty()).then_some(Value::Text(text));
    reg::write(Hive::User, path, name, value.as_ref())?;
    reg::forget(Hive::User, &id);
    Ok(())
}

pub fn has_entry(path: &str, name: &str, key: &str, value: &str) -> bool {
    entry_of(&text_at(Hive::User, path, name), key).as_deref() == Some(value)
}

/// Czy sprawdzenie stanu wymaga uruchomienia `powercfg` (wolne).
pub fn asks_powercfg(tweak: &Tweak) -> bool {
    tweak.ops.iter().any(|op| matches!(op, Op::Power { .. } | Op::PowerPlan(_)))
}

/// Czy tweak jest teraz włączony w systemie (niezależnie od tego, kto go włączył).
pub fn is_on(tweak: &Tweak) -> bool {
    tweak.ops.iter().all(|op| match op {
        Op::Reg { path, name, on, off } => {
            let now = reg::read(hive(tweak), path, name);
            // brak wartości znaczy to samo co domyślna
            // brak wartości: liczy się zachowanie domyślne (Tryb gry jest wtedy włączony)
            let default_on = tweak.id == "game_mode" || matches!((on, off), (Val::D(a), Val::D(b)) if a == b);
            now == on.value() || (now.is_none() && default_on)
        }
        Op::Entry { path, name, key, on } => has_entry(path, name, key, on),
        Op::PowerPlan(plan) => active_plan().as_deref() == Some(*plan),
        Op::Power { sub, setting, on, .. } => power_value(sub, setting) == Some(*on),
        Op::Key { key, sub } => reg::read(Hive::User, &format!(r"{key}\{sub}"), "") == Some(Value::Text(String::new())),
    })
}

/// Czy ten Windows ma to, co tweak zmienia (nie zakładamy kluczy usług, których nie ma).
pub fn available(tweak: &Tweak) -> bool {
    tweak.ops.iter().all(|op| !matches!(op, Op::Reg { path, name: "Start", .. } if reg::read(hive(tweak), path, "Start").is_none()))
}

pub const UNAVAILABLE: &str = "tej usługi nie ma w twoim Windowsie";

pub fn set(tweak: &Tweak, enable: bool) -> Result<(), String> {
    let hive = hive(tweak);
    if !available(tweak) {
        return Err(UNAVAILABLE.into());
    }
    for op in tweak.ops {
        match op {
            Op::Reg { path, name, on, off } => match (enable, on.value()) {
                (true, Some(value)) => reg::change(hive, path, name, &value)?,
                (true, None) => {
                    reg::remember(hive, &format!("{path}|{name}"), reg::read(hive, path, name).as_ref())?;
                    reg::write(hive, path, name, None)?;
                }
                (false, _) => reg::restore(hive, path, name, off.value().as_ref())?,
            },
            Op::Entry { path, name, key, on } => {
                if enable {
                    set_entry(path, name, key, on)?;
                } else {
                    restore_entry(path, name, key)?;
                }
            }
            Op::PowerPlan(plan) => {
                let id = "powerplan";
                if enable {
                    let before = active_plan().ok_or("nie udało się odczytać planu zasilania")?;
                    reg::remember(Hive::User, id, Some(&Value::Text(before)))?;
                    powercfg(&["/setactive", plan])?;
                } else {
                    // domyślnie: plan zrównoważony
                    let back = match reg::recall(Hive::User, id) {
                        Some(Some(Value::Text(s))) if s != *plan => s,
                        _ => "381b4222-f694-41f0-9685-ff5bb260df2e".into(),
                    };
                    powercfg(&["/setactive", &back])?;
                    reg::forget(Hive::User, id);
                }
            }
            Op::Power { sub, setting, on, off } => {
                let id = format!("power|{setting}");
                if enable {
                    let before = power_value(sub, setting).ok_or("ten komputer nie ma takiego ustawienia zasilania")?;
                    reg::remember(Hive::User, &id, Some(&Value::Dword(before)))?;
                    set_power(sub, setting, *on)?;
                } else {
                    let back = match reg::recall(Hive::User, &id) {
                        Some(Some(Value::Dword(n))) if n != *on => n,
                        _ => *off,
                    };
                    set_power(sub, setting, back)?;
                    reg::forget(Hive::User, &id);
                }
            }
            Op::Key { key, sub } => {
                let id = format!("key|{key}");
                if enable {
                    reg::remember(Hive::User, &id, None)?;
                    reg::write(Hive::User, &format!(r"{key}\{sub}"), "", Some(&Value::Text(String::new())))?;
                } else {
                    reg::delete_key(Hive::User, key)?;
                    reg::forget(Hive::User, &id);
                }
            }
        }
    }
    // po przywróceniu kopii dalej „włączone” (ktoś ustawił to przed nami): wtedy domyślne Windowsa
    if !enable && is_on(tweak) {
        for op in tweak.ops {
            match op {
                Op::Reg { path, name, off, .. } => reg::write(hive, path, name, off.value().as_ref())?,
                Op::Entry { path, name, key, .. } => restore_entry(path, name, key)?,
                _ => {}
            }
        }
    }
    refresh(tweak);
    Ok(())
}

/// Czy to my coś zmieniliśmy (jest kopia do przywrócenia).
pub fn changed_by_us(tweak: &Tweak) -> bool {
    tweak.ops.iter().any(|op| {
        let id = match op {
            Op::Reg { path, name, .. } => format!("{path}|{name}"),
            Op::Entry { path, name, key, .. } => format!("{path}|{name}|{key}"),
            Op::PowerPlan(_) => "powerplan".into(),
            Op::Power { setting, .. } => format!("power|{setting}"),
            Op::Key { key, .. } => format!("key|{key}"),
        };
        reg::recall(hive(tweak), &id).is_some()
    })
}

/// Niektóre ustawienia Windows czyta od razu dopiero po powiadomieniu.
fn refresh(tweak: &Tweak) {
    unsafe {
        match tweak.id {
            "mouse_accel" => {
                let read = |name: &str| text_at(Hive::User, r"Control Panel\Mouse", name).parse::<i32>().unwrap_or(0);
                let mut values = [read("MouseThreshold1"), read("MouseThreshold2"), read("MouseSpeed")];
                let _ = SystemParametersInfoW(SPI_SETMOUSE, 0, Some(values.as_mut_ptr().cast()), SPIF_SENDCHANGE);
            }
            "window_anim" => {
                let size = size_of::<ANIMATIONINFO>() as u32;
                let mut info = ANIMATIONINFO { cbSize: size, iMinAnimate: 0 };
                let _ = SystemParametersInfoW(SPI_GETANIMATION, size, Some((&raw mut info).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                info.iMinAnimate = i32::from(!is_on(tweak));
                let _ = SystemParametersInfoW(SPI_SETANIMATION, size, Some((&raw mut info).cast()), SPIF_SENDCHANGE);
            }
            "transparency" | "dark_mode" | "taskbar_anim" | "extensions" | "hidden_files" | "taskbar_left" | "taskview" | "seconds"
            | "this_pc" | "sync_ads" | "end_task" | "never_combine" | "compact_view" | "chat_icon" | "icon_shadows" => {
                let _ = SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    WPARAM(0),
                    LPARAM(if matches!(tweak.id, "transparency" | "dark_mode") {
                        w!("ImmersiveColorSet").as_ptr() as isize
                    } else {
                        w!("TraySettings").as_ptr() as isize
                    }),
                    SMTO_ABORTIFHUNG,
                    200,
                    None,
                );
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_keep_their_neighbours() {
        assert_eq!(with_entry("A=1;B=0;", "B", Some("1")), "A=1;B=1;");
        assert_eq!(with_entry("A=1;B=0;", "B", None), "A=1;");
        assert_eq!(entry_of("A=1;B=0;", "B").as_deref(), Some("0"));
    }

    #[test]
    fn switching_off_brings_back_what_was_there() {
        const PATH: &str = r"Software\LarpBoosterTestTweak";
        static TEST: Tweak = Tweak {
            id: "test",
            name: "",
            short: "",
            what: "",
            gain: "",
            group: "Gry",
            risk: Risk::Safe,
            admin: false,
            restart: false,
            ops: &[
                Op::Reg { path: PATH, name: "a", on: Val::D(0), off: Val::D(1) },
                Op::Reg { path: PATH, name: "b", on: Val::D(0), off: Val::D(1) },
            ],
        };
        let read = |name| reg::read(Hive::User, PATH, name);
        // „a” było już wyłączone przez użytkownika, „b” nie
        reg::write(Hive::User, PATH, "a", Some(&Value::Dword(0))).unwrap();
        reg::write(Hive::User, PATH, "b", Some(&Value::Dword(5))).unwrap();
        set(&TEST, true).unwrap();
        assert!(is_on(&TEST));
        set(&TEST, false).unwrap();
        assert_eq!((read("a"), read("b")), (Some(Value::Dword(0)), Some(Value::Dword(5))));
        // gdy wszystko było włączone wcześniej, wyłączenie i tak działa
        reg::write(Hive::User, PATH, "b", Some(&Value::Dword(0))).unwrap();
        set(&TEST, false).unwrap();
        assert!(!is_on(&TEST));
        windows_registry::CURRENT_USER.remove_tree(PATH).unwrap();
    }

    #[test]
    fn fps_lists_name_real_tweaks_once() {
        let all: Vec<&str> = [BIG, MEDIUM, SMALL].concat();
        for (i, id) in all.iter().enumerate() {
            assert!(find(id).is_some(), "{id}");
            assert!(!all[i + 1..].contains(id), "{id}");
        }
    }

    #[test]
    fn every_careful_tweak_says_what_can_break() {
        for t in TWEAKS {
            assert_eq!(caveat(t.id).is_some(), t.risk == Risk::Careful, "{}", t.id);
        }
    }

    #[test]
    fn profiles_use_existing_safe_tweaks() {
        for (name, ids) in PROFILES {
            for id in ids {
                assert!(find(id).is_some_and(|t| t.risk == Risk::Safe), "{name}: {id}");
            }
        }
    }

    #[test]
    fn whole_keys_are_only_ours_to_remove() {
        for t in TWEAKS {
            for op in t.ops {
                if let Op::Key { key, .. } = op {
                    assert!(key.starts_with(r"Software\Classes\CLSID\{") && key.ends_with('}') && !t.admin, "{}", t.id);
                }
            }
        }
    }

    #[test]
    fn user_tweaks_stay_out_of_protected_policy_keys() {
        // bez administratora Windows nie pozwala pisać w gałęziach zasad
        for t in TWEAKS.iter().filter(|t| !t.admin) {
            for op in t.ops {
                if let Op::Reg { path, .. } = op {
                    assert!(!path.contains("Policies"), "{}", t.id);
                }
            }
        }
    }

    #[test]
    fn ids_are_unique_and_safe() {
        for (i, t) in TWEAKS.iter().enumerate() {
            assert!(TWEAKS[i + 1..].iter().all(|o| o.id != t.id), "{}", t.id);
            assert!(t.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
            assert!(GROUPS.contains(&t.group));
            // tweak z uprawnieniami administratora może zmieniać tylko rejestr
            assert!(!t.admin || t.ops.iter().all(|o| matches!(o, Op::Reg { .. })));
        }
    }
}
