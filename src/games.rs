//! Wykrywanie zainstalowanych gier: tylko czyta pliki i rejestr.

use std::path::{Path, PathBuf};

use eframe::egui;

#[derive(Clone)]
pub struct Game {
    pub name: String,
    pub source: &'static str,
    pub path: PathBuf,
    /// okładka z pamięci podręcznej Steama, już zmniejszona
    pub cover: Option<egui::ColorImage>,
    /// adres `steam://…`, jeśli grę da się uruchomić
    pub launch: Option<String>,
    /// czas ostatniego uruchomienia (sekundy od 1970), 0 = nie wiadomo
    pub played: u64,
}

/// Same małe litery i cyfry, żeby „DARK SOULS™: REMASTERED” pasowało do `DarkSoulsRemastered.exe`.
fn plain(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// „Counter-Strike 2” → „cs2”.
fn acronym(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter_map(|word| if word.chars().all(|c| c.is_ascii_digit()) { Some(word.to_string()) } else { word.chars().next().map(|c| c.to_lowercase().to_string()) })
        .collect()
}

/// Na ile nazwa pliku wygląda na samą grę (więcej = bardziej).
fn likeness(game: &str, dir: &Path, exe: &Path) -> u8 {
    let stem = plain(&exe.file_stem().unwrap_or_default().to_string_lossy());
    let names = [plain(game), plain(&dir.file_name().unwrap_or_default().to_string_lossy())];
    let tools = ["vconsole", "server", "editor", "studio", "launcher", "installer", "bootstrap", "benchmark", "cefprocess", "subprocess", "webhelper", "tool", "viewer", "uploader", "python", "dotnet"];
    // gry, których plik nazywa się zupełnie inaczej niż one same
    let known = [("garrysmod", "gmod"), ("thebindingofisaacrebirth", "isaacng")];
    let in_tools = exe.strip_prefix(dir).is_ok_and(|p| p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("tools")));
    if in_tools || tools.iter().any(|t| stem.contains(t) && !names[0].contains(t)) {
        0
    } else if names.contains(&stem) || (stem.len() >= 2 && stem == acronym(game)) || known.contains(&(names[0].as_str(), stem.as_str())) {
        4
    } else if stem.ends_with("win64shipping") || names.iter().any(|n| stem.len() >= 4 && n.len() >= 4 && (n.starts_with(&stem) || stem.starts_with(n))) {
        3
    } else {
        1
    }
}

/// Kandydaci na plik gry, od najbardziej prawdopodobnego; instalatory i pomocnicze pliki odpadają.
/// `played`: plik, który licznik FPS widział w tej grze (to na pewno ona).
pub fn executables(game: &str, dir: &Path, played: Option<&str>) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, found: &mut Vec<(u64, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() && depth < 4 {
                walk(&path, depth + 1, found);
            } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
                let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                let helper = ["unins", "crash", "setup", "redist", "dxwebsetup", "helper", "easyanticheat", "battleye", "report"];
                if !helper.iter().any(|h| name.contains(h)) {
                    found.push((entry.metadata().map(|m| m.len()).unwrap_or(0), path));
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, 0, &mut found);
    found.sort_by_key(|(size, path)| {
        let seen = played.is_some_and(|p| path.to_string_lossy().to_lowercase() == p);
        std::cmp::Reverse((seen, likeness(game, dir, path), *size))
    });
    found.into_iter().take(12).map(|f| f.1).collect()
}

pub fn detect() -> Vec<Game> {
    let mut games = Vec::new();
    steam(&mut games);
    epic(&mut games);
    others(&mut games);
    games.sort_by_key(|g| g.name.to_lowercase());
    games.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    games
}

/// Wartości klucza z plików VDF/ACF Steama: `"klucz"  "wartość"`.
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('"');
            let found = parts.nth(1)?;
            let value = parts.nth(1)?;
            found.eq_ignore_ascii_case(key).then(|| value.replace(r"\\", r"\"))
        })
        .collect()
}

fn steam(games: &mut Vec<Game>) {
    let Ok(root) = windows_registry::CURRENT_USER.open(r"Software\Valve\Steam").and_then(|k| k.get_string("SteamPath")) else {
        return;
    };
    let root = PathBuf::from(root.replace('/', r"\"));
    let mut libraries = vec![root.clone()];
    if let Ok(text) = std::fs::read_to_string(root.join(r"steamapps\libraryfolders.vdf")) {
        libraries.extend(vdf_values(&text, "path").into_iter().map(PathBuf::from));
    }
    for library in libraries {
        let apps = library.join("steamapps");
        let Ok(entries) = std::fs::read_dir(&apps) else { continue };
        for file in entries.flatten().map(|e| e.path()) {
            if file.extension().is_none_or(|e| e != "acf") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let (Some(name), Some(dir)) = (vdf_values(&text, "name").pop(), vdf_values(&text, "installdir").pop()) else {
                continue;
            };
            // narzędzia Steama to nie gry
            if ["Steamworks", "Proton", "Steam Linux", "SteamVR"].iter().any(|t| name.starts_with(t)) {
                continue;
            }
            // zostają po nich wpisy, choć gry nie ma: brak folderu albo jeszcze nic nie pobrane
            let path = apps.join("common").join(dir);
            if !path.is_dir() || vdf_values(&text, "SizeOnDisk").pop().is_some_and(|size| size == "0") {
                continue;
            }
            let id = vdf_values(&text, "appid").pop();
            let cover = id.as_ref().and_then(|id| cover(&root.join(r"appcache\librarycache").join(id)));
            let launch = id.map(|id| format!("steam://rungameid/{id}"));
            let played = vdf_values(&text, "LastPlayed").pop().and_then(|v| v.parse().ok()).unwrap_or(0);
            games.push(Game { name, source: "Steam", path, cover, launch, played });
        }
    }
}

/// Poziomy baner gry; Steam trzyma go wprost w folderze gry albo w podfolderze.
fn cover(dir: &Path) -> Option<egui::ColorImage> {
    let mut folders = vec![dir.to_path_buf()];
    folders.extend(std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    let file = ["header.jpg", "library_header.jpg"]
        .iter()
        .find_map(|name| folders.iter().map(|f| f.join(name)).find(|p| p.is_file()))?;
    let image = image::open(file).ok()?.thumbnail(460, 215).to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

fn program_data() -> PathBuf {
    std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| r"C:\ProgramData".into())
}

fn epic(games: &mut Vec<Game>) {
    let Ok(entries) = std::fs::read_dir(program_data().join(r"Epic\EpicGamesLauncher\Data\Manifests")) else { return };
    for file in entries.flatten().map(|e| e.path()) {
        if file.extension().is_none_or(|e| e != "item") {
            continue;
        }
        let Some(json) = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else {
            continue;
        };
        let (Some(name), Some(path)) = (json["DisplayName"].as_str(), json["InstallLocation"].as_str()) else { continue };
        if Path::new(path).is_dir() {
            games.push(Game { name: name.into(), source: "Epic", path: path.into(), cover: None, launch: None, played: 0 });
        }
    }
}

fn others(games: &mut Vec<Game>) {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut add = |name: &str, source: &'static str, path: Option<PathBuf>| {
        if let Some(path) = path.filter(|p| p.is_dir()) {
            games.push(Game { name: name.into(), source, path, cover: None, launch: None, played: 0 });
        }
    };
    add("Roblox", "Roblox", env("LOCALAPPDATA").map(|p| p.join(r"Roblox\Versions")));
    add("Minecraft", "Mojang", env("APPDATA").map(|p| p.join(".minecraft")));
    add("VALORANT", "Riot", Some(r"C:\Riot Games\VALORANT".into()));
    add("League of Legends", "Riot", Some(r"C:\Riot Games\League of Legends".into()));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_game_beats_its_tools() {
        let score = |game: &str, file: &str| super::likeness(game, std::path::Path::new(r"D:\Gry\Folder"), std::path::Path::new(file));
        assert!(score("Counter-Strike 2", "cs2.exe") > score("Counter-Strike 2", "vconsole2.exe"));
        assert!(score("DARK SOULS™: REMASTERED", "DarkSoulsRemastered.exe") > score("DARK SOULS™: REMASTERED", "other.exe"));
        assert!(score("Roblox", "RobloxPlayerBeta.exe") > score("Roblox", "RobloxStudioBeta.exe"));
        assert!(score("Gra", "Gra-Win64-Shipping.exe") > score("Gra", "Gra-Launcher.exe"));
        assert!(score("Garry's Mod", "gmod.exe") > score("Garry's Mod", "elementviewer.exe"));
    }

    #[test]
    fn reads_vdf_values() {
        let text = "\"0\"\n{\n\t\"path\"\t\t\"D:\\\\Gry\\\\Steam\"\n}\n";
        assert_eq!(super::vdf_values(text, "path"), [r"D:\Gry\Steam"]);
    }
}
