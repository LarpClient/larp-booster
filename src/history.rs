//! Prawdziwe FPS z gier: nakładka zbiera próbki, zakładka Boosty je pokazuje.
//! Plik leży obok programu i nigdzie nie jest wysyłany.

use std::collections::BTreeMap;
use std::path::Path;

use crate::store;

const FILE: &str = "fps_history.json";

/// Liczba próbek (sekund) o każdej wartości FPS, na rozdzielczość, na plik gry.
#[derive(Default)]
pub struct History(BTreeMap<String, BTreeMap<String, BTreeMap<u32, u32>>>);

pub struct Summary {
    pub resolution: String,
    pub average: u32,
    /// 5% najsłabszych sekund było poniżej tej wartości
    pub low: u32,
    pub seconds: u32,
}

impl History {
    pub fn load() -> History {
        store::read(FILE).and_then(|j| serde_json::from_value(j).ok()).map(History).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string(&self.0) {
            store::write(FILE, &json);
        }
    }

    pub fn add(&mut self, exe: &str, resolution: (i32, i32), fps: u32) {
        let key = format!("{}x{}", resolution.0, resolution.1);
        *self.0.entry(exe.to_lowercase()).or_default().entry(key).or_default().entry(fps).or_default() += 1;
    }

    /// Plik z folderu gry, który najdłużej był na pełnym ekranie (małymi literami).
    pub fn main_exe(&self, folder: &Path) -> Option<&str> {
        let prefix = format!("{}\\", folder.to_string_lossy().to_lowercase());
        let seconds = |r: &BTreeMap<String, BTreeMap<u32, u32>>| r.values().flat_map(|s| s.values()).sum::<u32>();
        self.0.iter().filter(|(exe, _)| exe.starts_with(&prefix)).max_by_key(|(_, r)| seconds(r)).map(|(exe, _)| exe.as_str())
    }

    /// Wyniki ze wszystkich plików w folderze gry.
    pub fn for_folder(&self, folder: &Path) -> Vec<Summary> {
        let prefix = format!("{}\\", folder.to_string_lossy().to_lowercase());
        let mut merged: BTreeMap<&str, BTreeMap<u32, u32>> = BTreeMap::new();
        for (_, resolutions) in self.0.iter().filter(|(exe, _)| exe.starts_with(&prefix)) {
            for (resolution, samples) in resolutions {
                let into = merged.entry(resolution).or_default();
                for (fps, count) in samples {
                    *into.entry(*fps).or_default() += count;
                }
            }
        }
        merged.into_iter().filter_map(|(r, samples)| summarize(r, &samples)).collect()
    }
}

fn summarize(resolution: &str, samples: &BTreeMap<u32, u32>) -> Option<Summary> {
    let seconds: u32 = samples.values().sum();
    if seconds == 0 {
        return None;
    }
    let total: u64 = samples.iter().map(|(f, c)| u64::from(*f) * u64::from(*c)).sum();
    let mut passed = 0;
    let low = samples.iter().find(|(_, c)| {
        passed += **c;
        passed * 20 >= seconds
    });
    Some(Summary {
        resolution: resolution.replace('x', " × "),
        average: (total / u64::from(seconds)) as u32,
        low: low.map_or(0, |(f, _)| *f),
        seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn averages_and_lows_per_game_folder() {
        let mut h = History::default();
        for _ in 0..19 {
            h.add(r"D:\Gry\A\bin\a.exe", (1920, 1080), 100);
        }
        h.add(r"D:\Gry\A\bin\a.exe", (1920, 1080), 20);
        h.add(r"D:\Gry\AB\b.exe", (1920, 1080), 500);
        let s = &h.for_folder(Path::new(r"D:\Gry\A"))[0];
        assert_eq!((s.average, s.low, s.seconds), (96, 20, 20));
    }
}
