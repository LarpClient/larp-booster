//! Wykonywanie zmian, podniesienie uprawnień, narzędzia i ustawienia per gra.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use windows::core::PWSTR;
use windows::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{IsUserAnAdmin, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHEmptyRecycleBinW, ShellExecuteExW, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

use crate::reg::{self, Hive, Value};
use crate::startup::Source;
use crate::tweaks;

const GPU: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const IFEO: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";

#[derive(Clone, Copy, PartialEq)]
pub enum GameOption {
    StrongGpu,
    NoFullscreenOpt,
    DpiOverride,
    HighPriority,
}

pub enum Change {
    Tweak(&'static str, bool),
    Game(PathBuf, GameOption, bool),
    RestorePoint,
    Startup(Source, String, bool),
    CleanTemp,
    CleanShaders,
    FlushDns,
    /// restart prosto do BIOS-u (UEFI)
    FirmwareRestart,
    CleanThumbnails,
    CleanDumps,
    EmptyRecycleBin,
    Hibernate(bool),
    /// numer w `tools::DNS`; `None` przywraca poprzednie ustawienie
    Dns(Option<usize>),
}

fn needs_admin(change: &Change) -> bool {
    match change {
        Change::Tweak(id, _) => tweaks::find(id).is_some_and(|t| t.admin),
        Change::Game(_, option, _) => *option == GameOption::HighPriority,
        Change::RestorePoint | Change::FirmwareRestart | Change::Hibernate(_) | Change::Dns(_) => true,
        Change::Startup(source, ..) => source.admin(),
        _ => false,
    }
}

fn exe_name(exe: &Path) -> String {
    exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn priority_path(name: &str) -> String {
    format!(r"{IFEO}\{name}\PerfOptions")
}

fn layer_flag(option: GameOption) -> &'static str {
    if option == GameOption::DpiOverride { "HIGHDPIAWARE" } else { "DISABLEDXMAXIMIZEDWINDOWEDMODE" }
}

fn layers(exe: &str) -> Vec<String> {
    match reg::read(Hive::User, LAYERS, exe) {
        Some(Value::Text(s)) => s.split_whitespace().filter(|f| *f != "~").map(String::from).collect(),
        _ => Vec::new(),
    }
}

pub fn game_option_on(exe: &Path, option: GameOption) -> bool {
    let full = exe.to_string_lossy();
    match option {
        GameOption::StrongGpu => tweaks::has_entry(GPU, &full, "GpuPreference", "2"),
        GameOption::NoFullscreenOpt | GameOption::DpiOverride => layers(&full).iter().any(|f| f == layer_flag(option)),
        GameOption::HighPriority => reg::read(Hive::Machine, &priority_path(&exe_name(exe)), "CpuPriorityClass") == Some(Value::Dword(3)),
    }
}

fn set_game_option(exe: &Path, option: GameOption, on: bool) -> Result<(), String> {
    let full = exe.to_string_lossy();
    match option {
        GameOption::StrongGpu if on => tweaks::set_entry(GPU, &full, "GpuPreference", "2"),
        GameOption::StrongGpu => {
            tweaks::restore_entry(GPU, &full, "GpuPreference")?;
            // ktoś ustawił to wcześniej w Windowsie: wyłączenie ma i tak zadziałać
            if game_option_on(exe, option) { tweaks::restore_entry(GPU, &full, "GpuPreference") } else { Ok(()) }
        }
        GameOption::NoFullscreenOpt | GameOption::DpiOverride => {
            let flag = layer_flag(option);
            let mut flags = layers(&full);
            flags.retain(|f| f != flag);
            if on {
                flags.push(flag.into());
            }
            let value = (!flags.is_empty()).then(|| Value::Text(format!("~ {}", flags.join(" "))));
            reg::write(Hive::User, LAYERS, &full, value.as_ref())
        }
        GameOption::HighPriority => {
            let path = priority_path(&exe_name(exe));
            if on {
                reg::change(Hive::Machine, &path, "CpuPriorityClass", &Value::Dword(3))
            } else {
                reg::restore(Hive::Machine, &path, "CpuPriorityClass", None)?;
                if game_option_on(exe, option) {
                    reg::write(Hive::Machine, &path, "CpuPriorityClass", None)?;
                }
                Ok(())
            }
        }
    }
}

/// Pełna ścieżka programu Windowsa, żeby nie uruchomić podstawionego pliku o tej samej nazwie.
pub fn windows_tool(name: &str) -> PathBuf {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let system = windows.join("System32");
    match name {
        "powershell" => system.join(r"WindowsPowerShell\v1.0\powershell.exe"),
        _ => system.join(format!("{name}.exe")),
    }
}

fn hidden(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(windows_tool(program)).args(args).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(format!("{program} zakończył się błędem")) }
}

/// Typ uruchamiania usługi przez menedżera usług (2 auto, 3 ręcznie, 4 wyłączona).
pub fn set_service_start(service: &str, start: u32) -> Result<(), String> {
    let kind = match start {
        2 => "auto",
        3 => "demand",
        4 => "disabled",
        _ => return Err("nieznany typ uruchamiania usługi".into()),
    };
    hidden("sc", &["config", service, "start=", kind])
}

/// Okno wyboru pliku gry; skrót z pulpitu od razu zamienia się w plik, na który wskazuje.
pub fn pick_game() -> Option<PathBuf> {
    let mut file = [0u16; 1024];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: unsafe { GetActiveWindow() },
        lpstrFilter: w!("Gry i skróty (*.exe, *.lnk)\0*.exe;*.lnk\0"),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: w!("Wybierz plik gry albo jej skrót z pulpitu"),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return None;
    }
    let end = file.iter().position(|&c| c == 0)?;
    Some(PathBuf::from(String::from_utf16_lossy(&file[..end])))
}

/// Okno „Optymalizuj dyski” (defragmentacja HDD, TRIM dla SSD).
pub fn optimize_drives() {
    let _ = Command::new(windows_tool("dfrgui")).spawn();
}

/// Czy aplikacja działa z uprawnieniami administratora.
pub fn elevated() -> bool {
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Pliki w folderze starsze niż `min_age`: liczy je, a z `delete` usuwa. Zwraca (liczbę, bajty).
fn sweep(dir: &Path, depth: u32, min_age: Duration, delete: bool) -> (u32, u64) {
    let mut total = (0, 0);
    let Ok(entries) = std::fs::read_dir(dir) else { return total };
    for entry in entries.flatten() {
        // typ bez podążania za skrótami i junction: nigdy nie wychodzimy poza TEMP
        let Ok(kind) = entry.file_type() else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if depth < 12 {
                let inner = sweep(&entry.path(), depth + 1, min_age, delete);
                total = (total.0 + inner.0, total.1 + inner.1);
            }
        } else {
            let old = |t: std::io::Result<SystemTime>| {
                t.ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= min_age)
            };
            if old(meta.modified()) && old(meta.created()) && (!delete || std::fs::remove_file(entry.path()).is_ok()) {
                total = (total.0 + 1, total.1 + meta.len());
            }
        }
    }
    total
}

fn local(path: &str) -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join(path))
}

pub fn temp_files(delete: bool) -> (u32, u64) {
    sweep(&std::env::temp_dir(), 0, Duration::from_secs(86_400), delete)
}

pub fn shader_cache(delete: bool) -> u64 {
    ["D3DSCache", r"NVIDIA\DXCache", r"NVIDIA\GLCache", r"AMD\DxCache", r"AMD\DxcCache"]
        .iter()
        // pliki w użyciu zostają same; wiek nie ma tu znaczenia
        .filter_map(|d| local(d))
        .map(|d| sweep(&d, 0, Duration::ZERO, delete).1)
        .sum()
}

pub fn thumbnails(delete: bool) -> u64 {
    let Some(entries) = local(r"Microsoft\Windows\Explorer").and_then(|d| std::fs::read_dir(d).ok()) else { return 0 };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            (name.starts_with("thumbcache_") || name.starts_with("iconcache_")) && name.ends_with(".db")
        })
        .filter_map(|e| {
            let size = e.metadata().ok()?.len();
            (!delete || std::fs::remove_file(e.path()).is_ok()).then_some(size)
        })
        .sum()
}

pub fn crash_dumps(delete: bool) -> u64 {
    local("CrashDumps").map_or(0, |d| sweep(&d, 0, Duration::ZERO, delete).1)
}

fn freed(what: &str, bytes: u64) -> String {
    format!("{what}: zwolniono {} MB.", bytes / 1_048_576)
}

/// Uruchamia polecenie w widocznym oknie administratora, które zostaje po zakończeniu.
pub fn admin_console(command: &'static str) {
    let params = HSTRING::from(format!("/k title Larp Booster & {command}"));
    let shell = HSTRING::from(windows_tool("cmd").as_os_str());
    unsafe {
        ShellExecuteW(Some(HWND::default()), w!("runas"), &shell, &params, None, SW_SHOWNORMAL);
    }
}

fn powershell(script: &str) -> Result<(), String> {
    let script = format!("$ErrorActionPreference='Stop'; {script}");
    hidden("powershell", &["-NoProfile", "-Command", &script])
}

/// Ustawia DNS na kartach sieciowych, pamiętając poprzedni (z rejestru interfejsu).
fn set_dns(choice: Option<usize>) -> Result<(), String> {
    const BACKUP: &str = r"HKLM:\SOFTWARE\LarpBooster\Backup";
    let script = match choice {
        Some(i) => {
            let (_, servers) = crate::tools::DNS.get(i).ok_or("nieznany serwer DNS")?;
            format!(
                "$b='{BACKUP}'; if(-not (Test-Path $b)){{ New-Item $b -Force | Out-Null }}; \
                 Get-NetAdapter -Physical | Where-Object Status -eq 'Up' | ForEach-Object {{ \
                 $k='HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\'+$_.InterfaceGuid; \
                 $n='dns|'+$_.InterfaceGuid; \
                 if($null -eq (Get-ItemProperty $b).$n){{ New-ItemProperty $b -Name $n -Value ('s:'+[string](Get-ItemProperty $k).NameServer) | Out-Null }}; \
                 Set-DnsClientServerAddress -InterfaceIndex $_.ifIndex -ServerAddresses {},{} }}",
                servers[0], servers[1]
            )
        }
        None => format!(
            "$b='{BACKUP}'; Get-NetAdapter -Physical | ForEach-Object {{ \
             $n='dns|'+$_.InterfaceGuid; $old=(Get-ItemProperty $b -ErrorAction SilentlyContinue).$n; \
             if($old){{ $s=@($old.Substring(2) -split '[ ,]+' | Where-Object {{ $_ }}); \
             if($s.Count){{ Set-DnsClientServerAddress -InterfaceIndex $_.ifIndex -ServerAddresses $s }} \
             else{{ Set-DnsClientServerAddress -InterfaceIndex $_.ifIndex -ResetServerAddresses }}; \
             Remove-ItemProperty $b -Name $n }} }}"
        ),
    };
    powershell(&script).map_err(|_| "Nie udało się zmienić DNS. Zrób to w ustawieniach sieci.".to_string())?;
    hidden("ipconfig", &["/flushdns"])
}

/// Jedna zmiana w bieżącym procesie. `Ok(Some(..))` to komunikat dla użytkownika.
fn perform(change: &Change) -> Result<Option<String>, String> {
    match change {
        Change::Tweak(id, on) => {
            let tweak = tweaks::find(id).ok_or("nieznany tweak")?;
            tweaks::set(tweak, *on).map_err(|e| format!("{}: {e}", tweak.name))?;
            Ok(None)
        }
        Change::Game(exe, option, on) => set_game_option(exe, *option, *on).map(|_| None),
        Change::RestorePoint => hidden(
            "powershell",
            &["-NoProfile", "-Command", "Checkpoint-Computer -Description 'Larp Booster' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop"],
        )
        .map(|_| Some("Punkt przywracania gotowy (Windows tworzy najwyżej jeden na dobę).".into()))
        .map_err(|_| "Nie udało się utworzyć punktu. Włącz „Ochronę systemu” dla dysku C:.".into()),
        Change::Startup(source, name, on) => crate::startup::set(*source, name, *on).map(|_| None),
        Change::CleanTemp => {
            let (files, bytes) = temp_files(true);
            let word = crate::theme::plural(files as usize, "plik", "pliki", "plików");
            Ok(Some(format!("Usunięto {files} {word}, zwolniono {} MB.", bytes / 1_048_576)))
        }
        Change::CleanShaders => Ok(Some(freed("Cache shaderów wyczyszczony", shader_cache(true)))),
        Change::CleanThumbnails => Ok(Some(freed("Miniatury i ikony", thumbnails(true)))),
        Change::CleanDumps => Ok(Some(freed("Zrzuty po awariach", crash_dumps(true)))),
        Change::EmptyRecycleBin => {
            // bez pytań i animacji; pusty kosz zwraca błąd, który nas nie obchodzi
            let _ = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), 0x7) };
            Ok(Some("Kosz opróżniony.".into()))
        }
        Change::Hibernate(on) => hidden("powercfg", &["/h", if *on { "on" } else { "off" }]).map(|_| None),
        Change::Dns(choice) => set_dns(*choice).map(|_| None),
        Change::FlushDns => hidden("ipconfig", &["/flushdns"]).map(|_| Some("Pamięć DNS wyczyszczona.".into())),
        // /t 0 nie wymusza zamykania: programy z niezapisaną pracą mogą zatrzymać restart
        Change::FirmwareRestart => hidden("shutdown", &["/r", "/fw", "/t", "0"]).map(|_| None),
    }
}

/// Jedno zdanie o udanych tweakach (przy wielu naraz zbiorcze).
fn summary(done: &[(&'static str, bool)]) -> Option<String> {
    let text = match done {
        [] => return None,
        [(id, on)] => format!("{}: {}", if *on { "Włączono" } else { "Cofnięto" }, tweaks::find(id)?.name),
        many => {
            let on = many.iter().filter(|d| d.1).count();
            let verb = if on == many.len() { "Włączono" } else if on == 0 { "Cofnięto" } else { "Zmieniono" };
            format!("{verb} {} {}", many.len(), crate::theme::plural(many.len(), "tweak", "tweaki", "tweaków"))
        }
    };
    let restart = done.iter().any(|(id, _)| tweaks::find(id).is_some_and(|t| t.restart));
    Some(if restart { format!("{text}. Zadziała po restarcie.") } else { format!("{text}.") })
}

/// Potwierdzenie dla pozostałych zmian.
fn confirmation(change: &Change) -> Option<String> {
    match change {
        Change::Game(..) => Some("Zapisane. Zadziała przy następnym uruchomieniu gry.".into()),
        Change::FirmwareRestart => Some("Komputer zaraz uruchomi się ponownie prosto do BIOS-u.".into()),
        Change::Hibernate(on) => Some(if *on { "Hibernacja włączona.".into() } else { "Hibernacja wyłączona, miejsce na dysku zwolnione.".into() }),
        Change::Dns(Some(i)) => crate::tools::DNS.get(*i).map(|(name, _)| format!("DNS ustawiony na {name}.")),
        Change::Dns(None) => Some("Przywrócony poprzedni DNS.".into()),
        Change::Startup(_, name, on) => {
            let name = name.strip_suffix(".lnk").unwrap_or(name);
            Some(if *on { format!("{name} znów rusza z Windowsem.") } else { format!("{name} nie będzie ruszać z Windowsem.") })
        }
        _ => None,
    }
}

/// Wykonuje zmiany; te dla administratora zbiera w jedno okienko UAC.
/// Zwraca (potwierdzenia, błędy).
pub fn apply(changes: Vec<Change>) -> (Vec<String>, Vec<String>) {
    let mut notes = Vec::new();
    let mut errors = Vec::new();
    let mut done: Vec<(&'static str, bool)> = Vec::new();
    let (mut admin, mut normal) = (Vec::new(), Vec::new());
    for change in changes {
        // o braku usługi mówimy od razu, bez pytania o administratora
        if let Change::Tweak(id, _) = change
            && let Some(tweak) = tweaks::find(id)
            && !tweaks::available(tweak)
        {
            errors.push(format!("{}: {}", tweak.name, tweaks::UNAVAILABLE));
        } else if elevated() || !needs_admin(&change) {
            // jako administrator robimy wszystko na miejscu i widać, co dokładnie się nie udało
            normal.push(change);
        } else if encode(&change).is_some() {
            admin.push(change);
        } else {
            errors.push("Tej nazwy nie mogę przekazać do procesu administratora. Zmień to w Menedżerze zadań.".into());
        }
    }
    for change in &normal {
        match perform(change) {
            Ok(note) => {
                notes.extend(note.or_else(|| confirmation(change)));
                if let Change::Tweak(id, on) = change {
                    done.push((id, *on));
                }
            }
            Err(e) => errors.push(e),
        }
    }
    if !admin.is_empty() {
        let result = elevate(&admin);
        // co naprawdę weszło, widać w rejestrze: przy błędzie części reszta i tak się udała
        for change in &admin {
            if let Change::Tweak(id, on) = change
                && tweaks::find(id).is_some_and(|t| tweaks::is_on(t) == *on)
            {
                done.push((id, *on));
            }
        }
        match result {
            Ok(()) => {
                for change in &admin {
                    if matches!(change, Change::RestorePoint) {
                        notes.push("Punkt przywracania gotowy (Windows tworzy najwyżej jeden na dobę).".into());
                    } else {
                        notes.extend(confirmation(change));
                    }
                }
            }
            Err(e) => errors.push(e),
        }
    }
    notes.extend(summary(&done));
    (notes, errors)
}

fn encode(change: &Change) -> Option<String> {
    let state = |on: &bool| if *on { "on" } else { "off" };
    match change {
        Change::Tweak(id, on) => Some(format!("tweak|{id}|{}", state(on))),
        Change::Game(exe, GameOption::HighPriority, on) => Some(format!("priority|{}|{}", exe_name(exe), state(on))),
        Change::RestorePoint => Some("restore-point".into()),
        Change::FirmwareRestart => Some("fw-restart".into()),
        Change::Hibernate(on) => Some(format!("hibernate|{}", state(on))),
        Change::Dns(choice) => Some(format!("dns|{}", choice.map_or_else(|| "back".into(), |i| i.to_string()))),
        // cudzysłów albo kreska w nazwie zepsułyby przekazanie argumentu
        Change::Startup(source, name, on) => {
            (!name.contains(['"', '|'])).then(|| format!("startup|{}|{name}|{}", source.code(), state(on)))
        }
        _ => None,
    }
}

/// Proces z uprawnieniami przyjmuje tylko znane tweaki i samą nazwę pliku exe.
fn decode(arg: &str) -> Option<Change> {
    let parts: Vec<&str> = arg.split('|').collect();
    match parts.as_slice() {
        ["tweak", id, state] => tweaks::find(id).filter(|t| t.admin).map(|t| Change::Tweak(t.id, *state == "on")),
        ["priority", name, state] => (name.to_lowercase().ends_with(".exe") && !name.contains(['\\', '/']))
            .then(|| Change::Game(PathBuf::from(name), GameOption::HighPriority, *state == "on")),
        ["restore-point"] => Some(Change::RestorePoint),
        ["fw-restart"] => Some(Change::FirmwareRestart),
        ["hibernate", state] => Some(Change::Hibernate(*state == "on")),
        ["dns", "back"] => Some(Change::Dns(None)),
        ["dns", i] => i.parse().ok().filter(|i| *i < crate::tools::DNS.len()).map(|i| Change::Dns(Some(i))),
        // `startup::set` i tak przyjmie tylko wpis, który istnieje
        ["startup", source, name, state] => Source::from_code(source)
            .filter(|s| s.admin())
            .map(|s| Change::Startup(s, name.to_string(), *state == "on")),
        _ => None,
    }
}

/// Uruchamia samego siebie jako administrator. Zwraca uchwyt procesu.
pub fn run_as_admin(params: &str) -> Result<HANDLE, String> {
    start_elevated(params, SW_HIDE.0)
}

/// Uruchamia okno aplikacji jeszcze raz, już jako administrator.
pub fn relaunch_as_admin(args: &[String]) -> bool {
    let params: Vec<String> = args.iter().map(|a| format!("\"{a}\"")).collect();
    start_elevated(&params.join(" "), SW_SHOWNORMAL.0)
        .map(|process| unsafe {
            let _ = CloseHandle(process);
        })
        .is_ok()
}

fn start_elevated(params: &str, show: i32) -> Result<HANDLE, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: show,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).map_err(|_| "Nie dostałem zgody administratora, te zmiany pominięte.".to_string())?;
        Ok(info.hProcess)
    }
}

/// Zamyka Windowsa bez wymuszania: programy z niezapisaną pracą mogą to zatrzymać.
pub fn shut_down() {
    let _ = hidden("shutdown", &["/s", "/t", "0"]);
}

/// Zmiany wymagające administratora: jedno okienko UAC i czekanie na wynik.
fn elevate(changes: &[Change]) -> Result<(), String> {
    let args: String = changes.iter().filter_map(encode).map(|a| format!(" \"{a}\"")).collect();
    let process = run_as_admin(&format!("--admin{args}"))?;
    unsafe {
        WaitForSingleObject(process, INFINITE);
        let mut code = 1;
        let _ = GetExitCodeProcess(process, &mut code);
        let _ = CloseHandle(process);
        if code == 0 { Ok(()) } else { Err("Część zmian wymagających administratora się nie udała.".into()) }
    }
}

/// Tryb `--admin`: kod wyjścia 0 tylko, gdy wszystko się udało.
pub fn run_elevated(args: &[String]) -> i32 {
    let mut code = 0;
    for arg in args {
        match decode(arg) {
            Some(change) if perform(&change).is_ok() => {}
            _ => code = 1,
        }
    }
    code
}

/// Otwiera stronę Ustawień, adres albo grę.
pub fn open(target: &str) {
    // przez Eksploratora, żeby gry i przeglądarka nie dziedziczyły uprawnień administratora
    if elevated() {
        let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let _ = Command::new(windows.join("explorer.exe")).arg(target).spawn();
        return;
    }
    let target = HSTRING::from(target);
    unsafe {
        ShellExecuteW(Some(HWND::default()), w!("open"), &target, None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_args_are_strict() {
        assert!(decode("tweak|hags|on").is_some());
        assert!(decode("tweak|mouse_accel|on").is_none(), "nie wymaga administratora");
        assert!(decode("priority|cs2.exe|on").is_some());
        assert!(decode(r"priority|..\x.exe|on").is_none());
        assert!(decode("cokolwiek").is_none());
        assert!(decode("dns|0").is_some() && decode("dns|back").is_some());
        assert!(decode("dns|99").is_none() && decode("dns|1.2.3.4").is_none());
    }
}
