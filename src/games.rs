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
    // dodane ręcznie idą pierwsze, żeby przy powtórce wygrały
    added(&mut games);
    steam(&mut games);
    epic(&mut games);
    gog(&mut games);
    ubisoft(&mut games);
    installed(&mut games);
    others(&mut games);
    // ten sam folder znaleziony dwiema drogami to jedna gra
    let mut seen = std::collections::HashSet::new();
    games.retain(|g| seen.insert((g.path.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string(), g.source == "Dodane")));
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

/// Litery dysków, które istnieją.
fn drives() -> impl Iterator<Item = PathBuf> {
    (b'C'..=b'Z').map(|l| PathBuf::from(format!("{}:\\", l as char))).filter(|p| p.is_dir())
}

/// Foldery, w których może siedzieć Steam albo jego biblioteka. Sam wpis w rejestrze nie wystarcza:
/// po uruchomieniu jako inne konto administratora go tam nie ma.
fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(path) = windows_registry::CURRENT_USER.open(r"Software\Valve\Steam").and_then(|k| k.get_string("SteamPath")) {
        roots.push(PathBuf::from(path.replace('/', r"\")));
    }
    for key in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
        if let Ok(path) = windows_registry::LOCAL_MACHINE.open(key).and_then(|k| k.get_string("InstallPath")) {
            roots.push(path.into());
        }
    }
    for drive in drives() {
        for folder in ["Steam", "SteamLibrary", r"Program Files (x86)\Steam", r"Program Files\Steam", r"Games\Steam", r"Gry\Steam"] {
            roots.push(drive.join(folder));
        }
    }
    roots
}

fn steam(games: &mut Vec<Game>) {
    let roots: Vec<PathBuf> = steam_roots().into_iter().filter(|r| r.join("steamapps").is_dir()).collect();
    let Some(root) = roots.first().cloned() else { return };
    let mut libraries = Vec::new();
    for folder in &roots {
        libraries.push(folder.clone());
        if let Ok(text) = std::fs::read_to_string(folder.join(r"steamapps\libraryfolders.vdf")) {
            libraries.extend(vdf_values(&text, "path").into_iter().map(PathBuf::from));
        }
    }
    let mut seen = std::collections::HashSet::new();
    libraries.retain(|l| seen.insert(l.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string()));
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

fn found(games: &mut Vec<Game>, name: impl Into<String>, source: &'static str, path: PathBuf) {
    let name = name.into();
    if !name.is_empty() && path.is_dir() && path.parent().is_some() {
        games.push(Game { name, source, path, cover: None, launch: None, played: 0 });
    }
}

/// Podklucze w HKLM, w obu widokach rejestru i u użytkownika.
fn subkeys(path: &str) -> Vec<windows_registry::Key> {
    let mut list = Vec::new();
    for root in [windows_registry::LOCAL_MACHINE, windows_registry::CURRENT_USER] {
        for prefix in ["SOFTWARE\\WOW6432Node\\", "SOFTWARE\\"] {
            let Ok(key) = root.open(format!("{prefix}{path}")) else { continue };
            let Ok(names) = key.keys() else { continue };
            list.extend(names.filter_map(|name| key.open(name).ok()));
        }
    }
    list
}

fn folder_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn gog(games: &mut Vec<Game>) {
    for key in subkeys(r"GOG.com\Games") {
        if let (Ok(name), Ok(path)) = (key.get_string("gameName"), key.get_string("path")) {
            found(games, name, "GOG", path.into());
        }
    }
}

fn ubisoft(games: &mut Vec<Game>) {
    for key in subkeys(r"Ubisoft\Launcher\Installs") {
        if let Ok(path) = key.get_string("InstallDir") {
            let path = PathBuf::from(path.replace('/', r"\").trim_end_matches('\\'));
            found(games, folder_name(&path), "Ubisoft", path);
        }
    }
}

/// Gry EA, Blizzarda, Rockstara i spółki widać na liście zainstalowanych programów po wydawcy.
fn installed(games: &mut Vec<Game>) {
    let publishers = [
        ("electronic arts", "EA"),
        ("blizzard", "Battle.net"),
        ("activision", "Battle.net"),
        ("rockstar", "Rockstar"),
        ("wargaming", "Wargaming"),
        ("mihoyo", "HoYoverse"),
        ("cognosphere", "HoYoverse"),
        ("gameforge", "Gameforge"),
        ("facepunch", "Inne"),
        ("mojang", "Mojang"),
    ];
    for key in subkeys(r"Microsoft\Windows\CurrentVersion\Uninstall") {
        let (Ok(name), Ok(publisher), Ok(path)) = (key.get_string("DisplayName"), key.get_string("Publisher"), key.get_string("InstallLocation")) else {
            continue;
        };
        let publisher = publisher.to_lowercase();
        let Some((_, source)) = publishers.iter().find(|p| publisher.contains(p.0)) else { continue };
        if !is_tool(&name) {
            found(games, name, source, PathBuf::from(path.trim_matches('"').trim_end_matches('\\')));
        }
    }
}

/// Launchery i dodatki, które nie są grami.
fn is_tool(name: &str) -> bool {
    let name = name.to_lowercase();
    let parts = ["launcher", "redistributable", "social club", "updater", "runtime", " sdk", "anti-cheat", "anticheat", "game center"];
    let exact = ["ea app", "ea desktop", "origin", "battle.net", "ubisoft connect", "gog galaxy", "riot client", "hoyoplay"];
    parts.iter().any(|p| name.contains(p)) || exact.contains(&name.as_str())
}

fn others(games: &mut Vec<Game>) {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if let Some(versions) = env("LOCALAPPDATA").map(|p| p.join(r"Roblox\Versions")).filter(|p| p.is_dir()) {
        found(games, "Roblox", "Roblox", versions);
    } else if let Some(versions) = env("ProgramFiles(x86)").map(|p| p.join(r"Roblox\Versions")) {
        found(games, "Roblox", "Roblox", versions);
    }
    if let Some(path) = env("APPDATA").map(|p| p.join(".minecraft")) {
        found(games, "Minecraft", "Mojang", path);
    }
    let folders = |dir: PathBuf| {
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>()
    };
    for drive in drives() {
        for name in ["VALORANT", "League of Legends"] {
            found(games, name, "Riot", drive.join("Riot Games").join(name));
        }
        // Game Pass i aplikacja Xbox
        for path in folders(drive.join("XboxGames")) {
            let name = folder_name(&path);
            if name != "GameSave" {
                found(games, name, "Xbox", path);
            }
        }
        // gry wrzucone do zwykłego folderu, bez żadnego launchera
        for path in ["Games", "Gry"].iter().flat_map(|f| folders(drive.join(f))) {
            let name = folder_name(&path);
            let launchers = ["steam", "steamlibrary", "epic games", "riot games", "gog galaxy", "ubisoft", "ea games", "battle.net"];
            if !launchers.contains(&name.to_lowercase().as_str()) && !is_tool(&name) && !executables(&name, &path, None).is_empty() {
                found(games, name, "Folder", path);
            }
        }
    }
}

const ADDED: &str = "games.json";

/// Pliki gier wskazane ręcznie.
fn added_files() -> Vec<PathBuf> {
    let Some(serde_json::Value::Array(list)) = crate::store::read(ADDED) else { return Vec::new() };
    list.iter().filter_map(|v| v.as_str()).map(PathBuf::from).collect()
}

fn save_added(files: &[PathBuf]) {
    let list: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    crate::store::write(ADDED, &serde_json::json!(list).to_string());
}

pub fn add(file: PathBuf) {
    let mut files = added_files();
    if !files.contains(&file) {
        files.push(file);
        save_added(&files);
    }
}

pub fn remove(game: &Game) {
    let mut files = added_files();
    files.retain(|f| game.launch.as_deref() != f.to_str());
    save_added(&files);
}

fn added(games: &mut Vec<Game>) {
    for file in added_files().into_iter().filter(|f| f.is_file()) {
        let (Some(name), Some(dir), Some(launch)) = (file.file_stem(), file.parent(), file.to_str()) else { continue };
        games.push(Game {
            name: name.to_string_lossy().into_owned(),
            source: "Dodane",
            path: dir.into(),
            cover: None,
            launch: Some(launch.into()),
            played: 0,
        });
    }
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
