<div align="center">

# ◆ Larp Booster

**Booster Windowsa dla graczy, w którym wiadomo, co się klika.**<br>
Tweaki z wyjaśnieniami, nakładka z FPS, test komputera i porządki. Napisany w Rust, czarno-złoty.

![Windows 10 i 11](https://img.shields.io/badge/Windows-10%20%7C%2011-d6af5f?style=flat-square&labelColor=111111)
![Rust](https://img.shields.io/badge/Rust-egui-d6af5f?style=flat-square&labelColor=111111)
![Wersja 0.3.1 beta](https://img.shields.io/badge/wersja-0.3.1%20beta-d6af5f?style=flat-square&labelColor=111111)

### [Strona](https://larpclient.github.io/larp-booster/) · [⬇ Pobierz LarpBooster.exe](https://github.com/LarpClient/larp-booster/releases/latest/download/LarpBooster.exe)

![Ekran startowy](docs/img/start.png)

</div>

## Co potrafi

| | |
|---|---|
| **148 tweaków** | Gry, sterowanie, zasilanie, sieć, odchudzanie, prywatność, pasek i wygląd. Każdy opisany i oznaczony jako bezpieczny albo „przeczytaj najpierw”. |
| **Gry** | Wykrywa gry ze Steama, Epica, GOG-a, Ubisoftu, EA, Battle.neta, Rockstara, Xboxa i Riotu oraz Robloxa i Minecrafta. Resztę dodasz ręcznie. |
| **Boosty** | Presety ustawień (maks FPS, zbalansowany, ładna grafika) i opcje Windowsa dla pliku gry. |
| **Overlay** | FPS, 1% low, procesor, karta, temperatury, VRAM, moc, RAM, ping, zegar, wykres i celownik. `Ctrl+Shift+O` chowa. |
| **Obraz** | Soczystość (NVIDIA Digital Vibrance), jasność, kontrast, gamma i ciepło barw. |
| **Mój PC** | Procesor, karty graficzne (także dwie w SLI), RAM, monitor i wszystkie dyski z podziałem na SSD i HDD. |
| **Test komputera** | Mierzy procesor, RAM i dysk, potem mówi, co włączyć. Część naprawia jednym kliknięciem. |
| **Wykresy** | Zużycie, temperatury i taktowania na żywo. „Nagraj granie” powie, co ogranicza FPS. |
| **BIOS** | Czyta płytę, wersję BIOS-u i pamięć. Pokazuje, co sprawdzić i gdzie to kliknąć. |
| **Narzędzia** | Sprzątanie z podglądem rozmiaru, naprawa Windowsa, szybszy DNS, wyłącznik czasowy, test myszki i martwych pikseli. |

## Wygląd

<table>
<tr>
<td><img src="docs/img/tweaki.png" alt="Tweaki"><br><sub>Tweaki z opisami</sub></td>
<td><img src="docs/img/pc.png" alt="Mój PC"><br><sub>Mój PC</sub></td>
</tr>
<tr>
<td><img src="docs/img/wykresy.png" alt="Wykresy"><br><sub>Wykresy i nagrywanie grania</sub></td>
<td><img src="docs/img/overlay.png" alt="Overlay"><br><sub>Ustawienia overlaya</sub></td>
</tr>
<tr>
<td><img src="docs/img/bios.png" alt="BIOS"><br><sub>BIOS po ludzku</sub></td>
<td></td>
</tr>
</table>

## Nie bój się klikać

- Przed zmianą tweak zapisuje poprzednią wartość, a ten sam przełącznik ją przywraca.
- Punkt przywracania Windowsa robisz jednym przyciskiem.
- Sprzątanie najpierw pokazuje, ile zwolni, i pyta przed usunięciem.
- Bez kont i telemetrii. Sama apka łączy się z siecią tylko po to, żeby zmierzyć ping i przetestować DNS.

Aplikacja prosi o administratora raz, przy starcie, bo część tweaków i licznik FPS go wymagają.
Zamknięcie okna chowa ją do ikony przy zegarze. Prawy klik → **Zamknij całkowicie**.

## Uruchomienie

Włóż `LarpBooster.exe` do własnego folderu i odpal. Plik nie jest podpisany, więc Windows może ostrzec: „Więcej informacji” → „Uruchom mimo to”.

## Budowanie

Potrzebny jest [Rust](https://rustup.rs) (aktualny stable) na Windowsie.

```powershell
git clone https://github.com/LarpClient/larp-booster
cd larp-booster
cargo build --release
```

Gotowy plik: `target\release\larp-booster.exe`. Testy: `cargo test`.

## Stan projektu

To **beta**. Sprawdzana na jednym komputerze (Windows 11, i7-8700K, 2× GTX 1070), a nie każdy tweak był tam włączany.
Czujniki karty (temperatura, moc, VRAM) działają na kartach NVIDIA. Przed większymi zmianami zrób punkt przywracania.

---

<div align="center">

Część **[Larp Ecosystem](https://larpclient.github.io/projects/)**

</div>
