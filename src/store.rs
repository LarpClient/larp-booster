//! Małe pliki z ustawieniami leżące obok programu.
//!
//! Czyta je też proces nakładki, więc zapis idzie przez plik tymczasowy i podmianę:
//! drugi proces nigdy nie zobaczy połowy pliku.

use std::path::PathBuf;

pub fn path(name: &str) -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join(name))
}

pub fn read(name: &str) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(path(name)?).ok()?).ok()
}

pub fn write(name: &str, contents: &str) {
    let Some(file) = path(name) else { return };
    let temp = file.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&temp, contents).is_ok() && std::fs::rename(&temp, &file).is_err() {
        // ktoś trzyma plik otwarty: lepiej zapisać zwyczajnie niż wcale
        let _ = std::fs::write(&file, contents);
        let _ = std::fs::remove_file(&temp);
    }
}
