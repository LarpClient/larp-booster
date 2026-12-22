//! Programy startujące z Windowsem. Włączanie i wyłączanie działa tak jak w Menedżerze zadań
//! (klucz `StartupApproved`): wpisu nie usuwamy, więc zawsze można go przywrócić.

use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Source {
    User,
    Machine,
    Machine32,
    Folder,
    /// folder autostartu wszystkich użytkowników
    CommonFolder,
}

impl Source {
    fn root(self) -> &'static Key {
        match self {
            Source::User | Source::Folder => CURRENT_USER,
            _ => LOCAL_MACHINE,
        }
    }

    fn approved(self) -> String {
        let leaf = match self {
            Source::User | Source::Machine => "Run",
            Source::Machine32 => "Run32",
            Source::Folder | Source::CommonFolder => "StartupFolder",
        };
        format!(r"{APPROVED}\{leaf}")
    }

    pub fn admin(self) -> bool {
        matches!(self, Source::Machine | Source::Machine32 | Source::CommonFolder)
    }

    pub fn code(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Machine => "machine",
            Source::Machine32 => "machine32",
            Source::Folder => "folder",
            Source::CommonFolder => "common",
        }
    }

    pub fn from_code(code: &str) -> Option<Source> {
        [Source::User, Source::Machine, Source::Machine32, Source::Folder, Source::CommonFolder].into_iter().find(|s| s.code() == code)
    }
}

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub command: String,
    pub source: Source,
    pub enabled: bool,
}

impl Entry {
    /// Nazwa do pokazania (skróty bez „.lnk”).
    pub fn title(&self) -> &str {
        self.name.strip_suffix(".lnk").unwrap_or(&self.name)
    }
}

/// Pierwszy bajt parzysty znaczy „włączone”; brak wpisu też.
fn enabled(source: Source, name: &str) -> bool {
    source
        .root()
        .open(source.approved())
        .and_then(|k| k.get_value(name))
        .map(|v| v.first().is_none_or(|b| b % 2 == 0))
        .unwrap_or(true)
}

fn run_values(source: Source, path: &str, list: &mut Vec<Entry>) {
    let Ok(key) = source.root().open(path) else { return };
    let Ok(values) = key.values() else { return };
    for (name, _) in values {
        let Ok(command) = key.get_string(&name) else { continue };
        if !name.is_empty() {
            list.push(Entry { enabled: enabled(source, &name), name, command, source });
        }
    }
}

pub fn list() -> Vec<Entry> {
    let mut list = Vec::new();
    run_values(Source::User, RUN, &mut list);
    run_values(Source::Machine, RUN, &mut list);
    run_values(Source::Machine32, RUN32, &mut list);
    for (base, source) in [("APPDATA", Source::Folder), ("ProgramData", Source::CommonFolder)] {
        let folder = std::env::var_os(base).map(|p| std::path::PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs\Startup"));
        let Some(entries) = folder.and_then(|f| std::fs::read_dir(f).ok()) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let command = entry.path().display().to_string();
            list.push(Entry { enabled: enabled(source, &name), name, command, source });
        }
    }
    list.sort_by_key(|e| e.name.to_lowercase());
    list
}

/// Zmienia tylko wpisy, które naprawdę są na liście autostartu.
pub fn set(source: Source, name: &str, on: bool) -> Result<(), String> {
    if !list().iter().any(|e| e.source == source && e.name == name) {
        return Err(format!("nie ma takiego programu w autostarcie: {name}"));
    }
    let mut data = [0u8; 12];
    data[0] = if on { 2 } else { 3 };
    source
        .root()
        .create(source.approved())
        .and_then(|k| k.set_bytes(name, Type::Bytes, &data))
        .map_err(|e| format!("autostart {name}: {}", e.message()))
}
