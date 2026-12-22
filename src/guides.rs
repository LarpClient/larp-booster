//! Ustawienia do konkretnych gier, dopasowane do monitora i karty.

use crate::hardware::Pc;

pub struct Guide {
    /// (ustawienie, wartość)
    pub rows: Vec<(&'static str, String)>,
    pub launch: Option<String>,
    pub notes: Vec<String>,
}

/// Starsza lub słabsza karta w stosunku do liczby pikseli monitora.
fn heavy_for_gpu(pc: &Pc) -> bool {
    let gpu = pc.gpus.first().map(|g| g.0.to_uppercase()).unwrap_or_default();
    let strong = ["RTX 30", "RTX 40", "RTX 50", "RX 6", "RX 7", "RX 9"].iter().any(|n| gpu.contains(n));
    !strong && u64::from(pc.width) * u64::from(pc.height) > 2_500_000
}

/// Lżejsza rozdzielczość o tych samych proporcjach.
fn lighter(pc: &Pc) -> (u32, u32) {
    match (pc.width, pc.height) {
        (3440, 1440) => (2560, 1080),
        (2560, 1440) => (1920, 1080),
        (3840, 2160) => (2560, 1440),
        (w, h) => (w, h),
    }
}

/// `preset`: 0 maks FPS, 1 zbalansowany, 2 ładna grafika.
pub fn guide(game: &str, pc: &Pc, preset: usize) -> Option<Guide> {
    let name = game.to_lowercase();
    let cap = pc.max_hz.saturating_sub(3);
    let low = preset == 0;
    let size = if low && heavy_for_gpu(pc) { lighter(pc) } else { (pc.width, pc.height) };
    let res = format!("{} × {}", size.0, size.1);
    let pick = |values: [&str; 3]| values[preset].to_string();
    let mut notes = Vec::new();
    if size != (pc.width, pc.height) {
        notes.push(format!("Twoja karta w {} × {} ma dużo pikseli do liczenia, stąd niższa rozdzielczość w tym presecie.", pc.width, pc.height));
    }
    let (rows, launch) = if name.contains("counter-strike") {
        notes.push("Opcje uruchamiania wklej w Steam: prawy przycisk na grze, Właściwości, Ogólne.".into());
        notes.push("W konsoli gry: cl_showfps 1 pokaże FPS, gdy nie używasz overlaya.".into());
        (
            vec![
                ("Rozdzielczość", res),
                ("NVIDIA Reflex", "Włączone + boost".into()),
                ("Wielopróbkowanie (MSAA)", pick(["2x", "4x", "8x"])),
                ("Jakość cieni", pick(["Średnie (widać cienie graczy)", "Średnie", "Wysokie"])),
                ("Dynamiczne cienie", "Wszystkie".into()),
                ("Szczegóły modeli i tekstur", pick(["Niskie", "Średnie", "Wysokie"])),
                ("Szczegóły shaderów i cząsteczek", pick(["Niskie", "Niskie", "Wysokie"])),
                ("Okluzja otoczenia", pick(["Wyłączona", "Średnia", "Wysoka"])),
                ("Zwiększ kontrast graczy", "Włączone".into()),
                ("V-Sync", "Wyłączony".into()),
            ],
            Some(format!("-novid +fps_max {}", if low { 0 } else { cap })),
        )
    } else if name.contains("deadlock") {
        (
            vec![
                ("Rozdzielczość", res),
                ("NVIDIA Reflex", "Włączone".into()),
                ("Skalowanie obrazu (FSR)", pick(["Wydajność", "Jakość", "Wyłączone"])),
                ("Cienie", pick(["Niskie", "Średnie", "Wysokie"])),
                ("Efekty i mgła", pick(["Niskie", "Średnie", "Wysokie"])),
                ("Okluzja otoczenia", pick(["Wyłączona", "Wyłączona", "Włączona"])),
                ("Limit FPS", format!("{cap}")),
            ],
            Some("-novid".into()),
        )
    } else if name.contains("valorant") {
        (
            vec![
                ("Rozdzielczość", res),
                ("Jakość materiałów, detali i interfejsu", pick(["Niska", "Średnia", "Wysoka"])),
                ("Wielowątkowe renderowanie", "Włączone".into()),
                ("Poprawa wyrazistości", "Włączona".into()),
                ("NVIDIA Reflex", "Włączone + boost".into()),
                ("V-Sync", "Wyłączony".into()),
            ],
            None,
        )
    } else if name.contains("minecraft") {
        notes.push("Mody Sodium (Fabric) dają w Minecrafcie zwykle największy skok FPS.".into());
        (
            vec![
                ("Zasięg renderowania", pick(["8 chunków", "12 chunków", "20 chunków"])),
                ("Zasięg symulacji", pick(["5", "8", "12"])),
                ("Grafika", pick(["Szybka", "Szybka", "Ładna"])),
                ("Chmury i cząsteczki", pick(["Wyłączone / minimalne", "Szybkie / mniej", "Ładne / wszystkie"])),
                ("Przydział RAM", "4 GB (więcej zwykle nie pomaga)".into()),
                ("Limit FPS", format!("{cap}")),
            ],
            None,
        )
    } else if name.contains("roblox") {
        (
            vec![
                ("Tryb graficzny", "Ręczny".into()),
                ("Jakość grafiki", pick(["1–3 z 10", "5–7 z 10", "10 z 10"])),
                ("Maksymalna liczba klatek", format!("{}", pc.max_hz)),
                ("Tryb pełnoekranowy", "Włączony (F11)".into()),
            ],
            None,
        )
    } else {
        return None;
    };
    Some(Guide { rows, launch, notes })
}
