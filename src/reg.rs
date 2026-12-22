//! Zmiany w rejestrze z kopią poprzedniej wartości, żeby wszystko dało się cofnąć.

use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hive {
    User,
    Machine,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Dword(u32),
    Text(String),
}

pub const BACKUP: &str = r"Software\LarpBooster\Backup";

fn root(hive: Hive) -> &'static Key {
    match hive {
        Hive::User => CURRENT_USER,
        Hive::Machine => LOCAL_MACHINE,
    }
}

pub fn read(hive: Hive, path: &str, name: &str) -> Option<Value> {
    let key = root(hive).open(path).ok()?;
    key.get_u32(name).map(Value::Dword).or_else(|_| key.get_string(name).map(Value::Text)).ok()
}

/// `None` usuwa wartość.
pub fn write(hive: Hive, path: &str, name: &str, value: Option<&Value>) -> Result<(), String> {
    let fail = |e: windows::core::Error| format!("rejestr {path}\\{name}: {}", e.message());
    if value.is_none() && read(hive, path, name).is_none() {
        return Ok(());
    }
    let written = root(hive).create(path).and_then(|key| match value {
        Some(Value::Dword(n)) => key.set_u32(name, *n),
        Some(Value::Text(s)) => key.set_string(name, s),
        None => key.remove_value(name),
    });
    match written {
        Ok(()) => Ok(()),
        // niektóre usługi mają klucz zamknięty nawet dla administratora, ale przyjmują `sc config`
        Err(e) => match (path.strip_prefix(SERVICES), name, value) {
            (Some(service), "Start", Some(Value::Dword(start))) if hive == Hive::Machine => {
                crate::system::set_service_start(service, *start).map_err(|_| fail(e))
            }
            _ => Err(fail(e)),
        },
    }
}

const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services\";

/// Usuwa klucz razem z zawartością; brak klucza to też sukces.
pub fn delete_key(hive: Hive, path: &str) -> Result<(), String> {
    if root(hive).open(path).is_err() {
        return Ok(());
    }
    root(hive).remove_tree(path).map_err(|e| format!("rejestr {path}: {}", e.message()))
}

fn encode(value: Option<&Value>) -> String {
    match value {
        Some(Value::Dword(n)) => format!("d:{n}"),
        Some(Value::Text(s)) => format!("s:{s}"),
        None => "-".into(),
    }
}

fn decode(text: &str) -> Option<Value> {
    match text.split_once(':') {
        Some(("d", n)) => n.parse().ok().map(Value::Dword),
        Some(("s", s)) => Some(Value::Text(s.into())),
        _ => None,
    }
}

/// Zapamiętuje stan sprzed pierwszej zmiany (kolejne już go nie nadpisują).
pub fn remember(hive: Hive, id: &str, value: Option<&Value>) -> Result<(), String> {
    if recall(hive, id).is_some() {
        return Ok(());
    }
    write(hive, BACKUP, id, Some(&Value::Text(encode(value))))
}

/// `Some(None)`: kopia mówi, że wartości wcześniej nie było.
pub fn recall(hive: Hive, id: &str) -> Option<Option<Value>> {
    match read(hive, BACKUP, id)? {
        Value::Text(text) => Some(decode(&text)),
        Value::Dword(_) => None,
    }
}

pub fn forget(hive: Hive, id: &str) {
    let _ = write(hive, BACKUP, id, None);
}

/// Zmienia wartość, najpierw robiąc kopię.
pub fn change(hive: Hive, path: &str, name: &str, value: &Value) -> Result<(), String> {
    remember(hive, &format!("{path}|{name}"), read(hive, path, name).as_ref())?;
    write(hive, path, name, Some(value))
}

/// Przywraca kopię, a gdy jej nie ma, wartość domyślną Windowsa.
pub fn restore(hive: Hive, path: &str, name: &str, default: Option<&Value>) -> Result<(), String> {
    let id = format!("{path}|{name}");
    match recall(hive, &id) {
        Some(old) => write(hive, path, name, old.as_ref())?,
        None => write(hive, path, name, default)?,
    }
    forget(hive, &id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_and_restore() {
        let path = r"Software\LarpBoosterTest";
        let old = Value::Text("stare".into());
        write(Hive::User, path, "a", Some(&old)).unwrap();
        change(Hive::User, path, "a", &Value::Dword(1)).unwrap();
        change(Hive::User, path, "a", &Value::Dword(2)).unwrap();
        change(Hive::User, path, "b", &Value::Dword(3)).unwrap();
        restore(Hive::User, path, "a", None).unwrap();
        restore(Hive::User, path, "b", Some(&Value::Dword(9))).unwrap();
        assert_eq!(read(Hive::User, path, "a"), Some(old));
        assert_eq!(read(Hive::User, path, "b"), None);
        CURRENT_USER.remove_tree(path).unwrap();
    }
}
