//! Odczyty na żywo (procesor, karta, pamięć, ping) i licznik FPS ze zdarzeń Windowsa (ETW).
//!
//! Licznik FPS działa w osobnym procesie administratora, który tylko zlicza
//! zdarzenia „Present” (nic nie wstrzykuje do gry) i oddaje je przez pamięć współdzieloną.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, FILETIME, GetLastError, HANDLE, INVALID_HANDLE_VALUE, RECT};
use windows::Win32::NetworkManagement::IpHelper::{ICMP_ECHO_REPLY, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho};
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD, EVENT_TRACE_CONTROL_STOP,
    EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2, OpenTraceW,
    PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME, ProcessTrace, StartTraceW, TRACE_LEVEL_INFORMATION,
    WNODE_FLAG_TRACED_GUID,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE,
};
use windows::Win32::System::Performance::{
    PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{CreateMutexW, GetSystemTimes, OpenMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetForegroundWindow, GetShellWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    SM_CXSCREEN, SM_CYSCREEN, WS_CAPTION, WS_MAXIMIZE,
};
use windows::core::{GUID, PCWSTR, PWSTR, w};

use crate::nvml::{Nvml, Reading};
use crate::reg::{self, Hive, Value};

const MUTEX: PCWSTR = w!("Local\\LarpBoosterOverlay");
// „2”: inny układ pamięci niż w poprzedniej wersji, stary licznik nie może się w to wpisać
const MAPPING: PCWSTR = w!("Local\\LarpBoosterFps2");
const HELPER: PCWSTR = w!("Local\\LarpBoosterFpsHelper2");
const SESSION: PCWSTR = w!("LarpBoosterFps");
const SLOTS: usize = 64;

/// `None`, gdy nakładka już działa. Uchwyt żyje tak długo jak proces.
pub fn single_overlay() -> Option<HANDLE> {
    unsafe {
        let handle = CreateMutexW(None, false, MUTEX).ok()?;
        (GetLastError() != ERROR_ALREADY_EXISTS).then_some(handle)
    }
}

fn overlay_alive() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX).map(|h| CloseHandle(h)).is_ok() }
}

/// Czy proces licznika działa. Należy do administratora, więc „brak dostępu” też znaczy, że jest.
pub fn fps_helper_running() -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, HELPER) {
            Ok(handle) => CloseHandle(handle).is_ok(),
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

/// Układ pamięci: licznik odświeżeń, potem trójki (pid, fps, 1% low).
#[repr(C)]
struct Shared {
    beat: AtomicU32,
    slots: [[AtomicU32; 3]; SLOTS],
}

fn shared(create: bool) -> Option<&'static Shared> {
    unsafe {
        let size = size_of::<Shared>() as u32;
        let mapping = if create {
            CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size, MAPPING).ok()?
        } else {
            OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, MAPPING).ok()?
        };
        // celowo nie zamykamy: widok jest potrzebny do końca procesu
        let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, size as usize);
        view.Value.cast::<Shared>().as_ref()
    }
}

/// FPS okna na wierzchu.
#[derive(Clone, Copy)]
pub struct Frames {
    pub fps: u32,
    /// 1% najwolniejszych klatek (0, gdy jeszcze za mało danych)
    pub low: u32,
}

pub struct FpsReader {
    memory: Option<&'static Shared>,
    beat: (u32, Instant),
}

impl FpsReader {
    pub fn new() -> FpsReader {
        FpsReader { memory: shared(true), beat: (0, Instant::now()) }
    }

    /// `None`, gdy nie ma czego pokazać.
    pub fn foreground(&mut self) -> Option<Frames> {
        let memory = self.memory?;
        let beat = memory.beat.load(Ordering::Relaxed);
        if beat != self.beat.0 {
            self.beat = (beat, Instant::now());
        }
        if beat == 0 || self.beat.1.elapsed() > Duration::from_secs(3) {
            return None;
        }
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        }
        memory
            .slots
            .iter()
            .find(|s| s[0].load(Ordering::Relaxed) == pid)
            .map(|s| Frames { fps: s[1].load(Ordering::Relaxed), low: s[2].load(Ordering::Relaxed) })
    }
}

/// Prosi o zgodę administratora i uruchamia licznik (w tle, żeby nie blokować okna).
pub fn start_fps_helper() {
    if fps_helper_running() {
        return;
    }
    std::thread::spawn(|| {
        if let Ok(process) = crate::system::run_as_admin("--fps") {
            unsafe {
                let _ = CloseHandle(process);
            }
        }
    });
}

/// (ścieżka exe, rozmiar ekranu), gdy okno na wierzchu zajmuje cały główny ekran.
pub fn fullscreen_app() -> Option<(String, (i32, i32))> {
    unsafe {
        let window = GetForegroundWindow();
        // pulpit i zmaksymalizowane okno (przy chowanym pasku) też zajmują cały ekran, a grą nie są
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        if window == GetShellWindow() || (style & WS_CAPTION.0 == WS_CAPTION.0 && style & WS_MAXIMIZE.0 != 0) {
            return None;
        }
        let mut rect = RECT::default();
        GetWindowRect(window, &mut rect).ok()?;
        let screen = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if rect.left > 0 || rect.top > 0 || rect.right < screen.0 || rect.bottom < screen.1 {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        (!is_shell(&path)).then_some((path, screen))
    }
}

/// Programy Windowsa (i my sami), które bywają na cały ekran.
fn is_shell(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
    ["explorer.exe", "searchhost.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "lockapp.exe", "larpbooster.exe", "larp-booster.exe"]
        .contains(&name.as_str())
}

/// Klatki jednego procesu od ostatniego odczytu.
#[derive(Default)]
struct Presents {
    count: u32,
    /// znacznik czasu poprzedniej klatki (w 100 ns)
    last: i64,
    /// czasy klatek w ms
    times: Vec<f32>,
}

static FRAMES: Mutex<Option<HashMap<u32, Presents>>> = Mutex::new(None);

const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let header = unsafe { &(*record).EventHeader };
    let id = header.EventDescriptor.Id;
    // Present::Start: 42 (i 55 dla łańcuchów z nakładaniem) w DXGI, 1 w D3D9
    let present = (header.ProviderId == DXGI && (id == 42 || id == 55)) || (header.ProviderId == D3D9 && id == 1);
    if present && let Ok(mut frames) = FRAMES.lock() {
        let process = frames.get_or_insert_default().entry(header.ProcessId).or_default();
        process.count += 1;
        let ms = (header.TimeStamp - process.last) as f32 / 10_000.0;
        // przerwy (ekran ładowania, Alt+Tab) nie są klatkami
        if process.last != 0 && ms > 0.0 && ms < 1000.0 {
            process.times.push(ms);
        }
        process.last = header.TimeStamp;
    }
}

/// FPS wynikający z 1% najdłuższych klatek; 0, gdy próbek jest za mało.
fn one_percent_low(times: &VecDeque<f32>) -> u32 {
    if times.len() < 100 {
        return 0;
    }
    let mut sorted: Vec<f32> = times.iter().copied().collect();
    sorted.sort_by(f32::total_cmp);
    let slow = sorted[sorted.len() - 1 - sorted.len() / 100];
    (1000.0 / slow).round() as u32
}

#[repr(C)]
struct Properties {
    base: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut p: Properties = unsafe { std::mem::zeroed() };
    p.base.Wnode.BufferSize = size_of::<Properties>() as u32;
    p.base.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.base.Wnode.ClientContext = 1;
    p.base.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.base.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
    p
}

fn stop_session() {
    let mut p = properties();
    unsafe {
        let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), SESSION, &mut p.base, EVENT_TRACE_CONTROL_STOP);
    }
}

/// Proces `--fps` (administrator): liczy klatki, dopóki działa nakładka.
pub fn fps_helper() {
    let _only = unsafe {
        let Ok(handle) = CreateMutexW(None, false, HELPER) else { return };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        handle
    };
    // nakładka startuje równolegle: daj jej chwilę na utworzenie pamięci
    let ready = (0..60).any(|_| {
        let ready = overlay_alive() && shared(false).is_some();
        if !ready {
            std::thread::sleep(Duration::from_millis(500));
        }
        ready
    });
    let Some(memory) = shared(false).filter(|_| ready) else { return };
    // sesja potrafi zostać po poprzednim razie
    stop_session();
    let mut session = CONTROLTRACE_HANDLE::default();
    let mut p = properties();
    unsafe {
        if StartTraceW(&mut session, SESSION, &mut p.base).is_err() {
            return;
        }
        for provider in [DXGI, D3D9] {
            let _ = EnableTraceEx2(session, &provider, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0, TRACE_LEVEL_INFORMATION as u8, 0, 0, 0, None);
        }
    }
    let reader = std::thread::spawn(|| unsafe {
        let mut log = EVENT_TRACE_LOGFILEW::default();
        let mut name: Vec<u16> = "LarpBoosterFps\0".encode_utf16().collect();
        log.LoggerName = PWSTR(name.as_mut_ptr());
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(on_event);
        let trace = OpenTraceW(&mut log);
        if trace.Value != u64::MAX {
            // wraca dopiero po zatrzymaniu sesji
            let _ = ProcessTrace(&[trace], None, None);
            let _ = CloseTrace(trace);
        }
    });

    let mut last = Instant::now();
    // ostatnie kilkanaście sekund czasów klatek, na proces
    let mut recent: HashMap<u32, VecDeque<f32>> = HashMap::new();
    while overlay_alive() {
        std::thread::sleep(Duration::from_secs(1));
        let seconds = last.elapsed().as_secs_f64();
        last = Instant::now();
        let mut busiest: Vec<(u32, u32, Vec<f32>)> = match FRAMES.lock() {
            Ok(mut frames) => frames
                .get_or_insert_default()
                .iter_mut()
                .filter(|(_, p)| p.count > 0)
                .map(|(pid, p)| (*pid, std::mem::take(&mut p.count), std::mem::take(&mut p.times)))
                .collect(),
            Err(_) => Vec::new(),
        };
        busiest.sort_by(|a, b| b.1.cmp(&a.1));
        busiest.truncate(SLOTS);
        recent.retain(|pid, _| busiest.iter().any(|b| b.0 == *pid));
        for (i, slot) in memory.slots.iter().enumerate() {
            let (pid, fps, low) = match busiest.get(i) {
                Some((pid, count, times)) => {
                    let window = recent.entry(*pid).or_default();
                    window.extend(times);
                    let extra = window.len().saturating_sub(2000);
                    window.drain(..extra);
                    (*pid, (f64::from(*count) / seconds).round() as u32, one_percent_low(window))
                }
                None => (0, 0, 0),
            };
            slot[0].store(pid, Ordering::Relaxed);
            slot[1].store(fps, Ordering::Relaxed);
            slot[2].store(low, Ordering::Relaxed);
        }
        memory.beat.fetch_add(1, Ordering::Relaxed);
    }
    stop_session();
    let _ = reader.join();
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// (bezczynność, całość) wszystkich rdzeni
fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        let _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user));
    }
    (ticks(idle), ticks(kernel) + ticks(user))
}

/// Liczby „double”, także powyżej 100% (taktowanie z Turbo).
const FORMAT: PDH_FMT = PDH_FMT(0x200 | 0x8000);

/// Liczniki wydajności Windowsa w jednym zapytaniu.
pub struct Counters {
    query: PDH_HQUERY,
    /// silniki 3D karty, tak jak liczy je Menedżer zadań
    gpu: Option<PDH_HCOUNTER>,
    /// każdy wątek procesora osobno
    threads: Option<PDH_HCOUNTER>,
    /// taktowanie względem bazowego, w procentach
    speed: Option<PDH_HCOUNTER>,
    /// zajęta pamięć kart graficznych
    vram: Option<PDH_HCOUNTER>,
    base_mhz: u32,
}

impl Counters {
    pub fn open() -> Option<Counters> {
        let mut query = PDH_HQUERY::default();
        unsafe {
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
        }
        let add = |path: PCWSTR| {
            let mut counter = PDH_HCOUNTER::default();
            unsafe { (PdhAddEnglishCounterW(query, path, 0, &mut counter) == 0).then_some(counter) }
        };
        let base_mhz = match reg::read(Hive::Machine, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz") {
            Some(Value::Dword(n)) => n,
            _ => 0,
        };
        let counters = Counters {
            query,
            gpu: add(w!(r"\GPU Engine(*engtype_3D)\Utilization Percentage")),
            threads: add(w!(r"\Processor Information(*)\% Processor Time")),
            speed: add(w!(r"\Processor Information(_Total)\% Processor Performance")),
            vram: add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage")),
            base_mhz,
        };
        counters.collect();
        Some(counters)
    }

    pub fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.query) == 0 }
    }

    /// (nazwa instancji, wartość) dla licznika.
    fn values(&self, counter: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
        let Some(counter) = counter else { return Vec::new() };
        unsafe {
            let (mut bytes, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(counter, FORMAT, &mut bytes, &mut count, None);
            let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if bytes == 0 || PdhGetFormattedCounterArrayW(counter, FORMAT, &mut bytes, &mut count, Some(items)) != 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(items, count as usize)
                .iter()
                .map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue))
                .collect()
        }
    }

    fn gpu(&self) -> Option<u32> {
        let values = self.values(self.gpu);
        (!values.is_empty()).then(|| values.iter().map(|v| v.1).sum::<f64>().round().min(100.0) as u32)
    }

    fn busiest_thread(&self) -> Option<u32> {
        self.values(self.threads)
            .iter()
            .filter(|v| !v.0.contains("_Total"))
            .map(|v| v.1.round().min(100.0) as u32)
            .max()
    }

    /// Obecne taktowanie procesora w MHz.
    pub fn mhz(&self) -> Option<u32> {
        let percent = self.values(self.speed).first()?.1;
        (self.base_mhz > 0 && percent > 0.0).then(|| (f64::from(self.base_mhz) * percent / 100.0).round() as u32)
    }

    fn vram(&self) -> u64 {
        self.values(self.vram).iter().map(|v| v.1).fold(0.0, f64::max) as u64
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

fn ping(icmp: HANDLE, address: [u8; 4]) -> Option<u32> {
    let payload = [0u8; 16];
    let mut reply = [0u64; 32];
    // w kolejności sieciowej
    let address = u32::from_ne_bytes(address);
    unsafe {
        let size = size_of_val(&reply) as u32;
        let n = IcmpSendEcho(icmp, address, payload.as_ptr().cast(), payload.len() as u16, None, reply.as_mut_ptr().cast(), size, 1000);
        let echo = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (n > 0 && echo.Status == 0).then_some(echo.RoundTripTime)
    }
}

/// Jeden odczyt stanu komputera.
#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub cpu: Option<u32>,
    /// najbardziej obciążony wątek
    pub thread: Option<u32>,
    pub cpu_mhz: Option<u32>,
    pub gpu: Option<u32>,
    pub temperature: Option<u32>,
    /// druga karta, jeśli jest
    pub gpu2: Option<u32>,
    pub temperature2: Option<u32>,
    pub power_w: Option<u32>,
    pub gpu_mhz: Option<u32>,
    /// obroty wentylatora karty w procentach
    pub fan: Option<u32>,
    pub vram_used: u64,
    pub vram_total: u64,
    /// karta zwalnia z powodu temperatury
    pub too_hot: bool,
    pub ram_used: u64,
    pub ram_total: u64,
    pub ping: Option<u32>,
    /// na pełnym ekranie działa gra
    pub in_game: bool,
}

/// Trzyma liczniki otwarte między odczytami (żyje w jednym wątku).
struct Sampler {
    counters: Option<Counters>,
    nvidia: Vec<Nvml>,
    icmp: Option<HANDLE>,
    before: (u64, u64),
}

impl Sampler {
    fn new() -> Sampler {
        Sampler { counters: Counters::open(), nvidia: Nvml::all(), icmp: unsafe { IcmpCreateFile() }.ok(), before: cpu_times() }
    }

    fn read(&mut self) -> Sample {
        let now = cpu_times();
        let (idle, total) = (now.0 - self.before.0, now.1 - self.before.1);
        self.before = now;
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let memory = unsafe { GlobalMemoryStatusEx(&mut memory) }.ok().map(|_| memory);
        let counters = self.counters.as_ref().filter(|c| c.collect());
        let card = self.nvidia.first().map(Nvml::read).unwrap_or_else(Reading::default);
        let second = self.nvidia.get(1).map(Nvml::read);
        Sample {
            cpu: (total > 0).then(|| (100 - idle * 100 / total) as u32),
            thread: counters.and_then(Counters::busiest_thread),
            cpu_mhz: counters.and_then(Counters::mhz),
            // licznik Windowsa sumuje wszystkie karty, więc przy dwóch pytamy sterownik o każdą osobno
            gpu: if second.is_some() { card.usage } else { counters.and_then(Counters::gpu).or(card.usage) },
            gpu2: second.and_then(|c| c.usage),
            temperature2: second.and_then(|c| c.temperature),
            temperature: card.temperature,
            power_w: card.power_w,
            gpu_mhz: card.clock_mhz,
            fan: card.fan,
            vram_used: if card.vram_total > 0 { card.vram_used } else { counters.map_or(0, Counters::vram) },
            vram_total: card.vram_total,
            too_hot: card.too_hot || second.is_some_and(|c| c.too_hot),
            ram_used: memory.map_or(0, |m| m.ullTotalPhys - m.ullAvailPhys),
            ram_total: memory.map_or(0, |m| m.ullTotalPhys),
            ping: self.icmp.and_then(|icmp| ping(icmp, [1, 1, 1, 1])),
            in_game: fullscreen_app().is_some(),
        }
    }
}

/// Ile sekund historii trzymają wykresy.
pub const HISTORY: usize = 300;
/// Najdłuższe nagranie: dwie godziny.
const LONGEST: usize = 7200;

#[derive(Default)]
struct Store {
    history: VecDeque<Sample>,
    recording: Option<Vec<Sample>>,
}

/// Odczyty z ostatnich minut; mierzy tylko wtedy, gdy okno jest widoczne albo trwa nagrywanie.
pub struct Monitor {
    store: Arc<Mutex<Store>>,
    watching: Arc<AtomicBool>,
}

impl Monitor {
    pub fn start() -> Monitor {
        let monitor = Monitor { store: Default::default(), watching: Arc::new(AtomicBool::new(false)) };
        let (store, watching) = (monitor.store.clone(), monitor.watching.clone());
        std::thread::spawn(move || {
            let mut sampler = Sampler::new();
            let mut paused = false;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let recording = store.lock().is_ok_and(|s| s.recording.is_some());
                if !watching.load(Ordering::Relaxed) && !recording {
                    paused = true;
                    continue;
                }
                if std::mem::take(&mut paused) {
                    // pierwszy odczyt po przerwie uśredniałby całą przerwę, a stare próbki kłamałyby o czasie
                    sampler.read();
                    if let Ok(mut store) = store.lock() {
                        store.history.clear();
                    }
                    continue;
                }
                let sample = sampler.read();
                if let Ok(mut store) = store.lock() {
                    store.history.push_back(sample);
                    if store.history.len() > HISTORY {
                        store.history.pop_front();
                    }
                    if let Some(recording) = store.recording.as_mut().filter(|r| r.len() < LONGEST) {
                        recording.push(sample);
                    }
                }
            }
        });
        monitor
    }

    pub fn watch(&self, on: bool) {
        self.watching.store(on, Ordering::Relaxed);
    }

    pub fn history(&self) -> Vec<Sample> {
        self.store.lock().map(|s| s.history.iter().copied().collect()).unwrap_or_default()
    }

    pub fn record(&self) {
        if let Ok(mut store) = self.store.lock() {
            store.recording = Some(Vec::new());
        }
    }

    pub fn stop(&self) -> Vec<Sample> {
        self.store.lock().ok().and_then(|mut s| s.recording.take()).unwrap_or_default()
    }

    /// Ile sekund już nagrano; `None`, gdy nie nagrywa.
    pub fn recorded(&self) -> Option<usize> {
        self.store.lock().ok().and_then(|s| s.recording.as_ref().map(Vec::len))
    }
}

/// Wnioski z nagrania: co ogranicza i co poprawić.
pub struct Report {
    pub seconds: usize,
    /// ile z nich z grą na pełnym ekranie (i tylko te są liczone, gdy jest ich dość)
    pub in_game: usize,
    pub gpu: u32,
    pub cpu: u32,
    pub thread: u32,
    pub hottest: Option<u32>,
    pub verdict: &'static str,
    pub advice: Vec<String>,
}

pub fn analyze(samples: &[Sample]) -> Option<Report> {
    let playing: Vec<Sample> = samples.iter().copied().filter(|s| s.in_game).collect();
    let in_game = playing.len();
    // przy krótkim czasie w grze liczymy wszystko, żeby w ogóle coś powiedzieć
    let used = if in_game >= 30 { playing.as_slice() } else { samples };
    if used.len() < 10 {
        return None;
    }
    let average = |pick: fn(&Sample) -> Option<u32>| {
        let values: Vec<u32> = used.iter().filter_map(pick).collect();
        values.iter().sum::<u32>() / (values.len() as u32).max(1)
    };
    let (gpu, cpu, thread) = (average(|s| s.gpu.max(s.gpu2)), average(|s| s.cpu), average(|s| s.thread));
    let hottest = used.iter().filter_map(|s| s.temperature.max(s.temperature2)).max();
    let full = |used_of: fn(&Sample) -> (u64, u64)| {
        used.iter().map(used_of).filter(|v| v.1 > 0).map(|(a, b)| a as f64 / b as f64).fold(0.0, f64::max)
    };
    let (verdict, first) = if gpu >= 90 {
        ("FPS ogranicza karta graficzna", "Obniż cienie, efekty i oświetlenie albo włącz DLSS / FSR. To tu jest zapas FPS.")
    } else if thread >= 90 || cpu >= 85 {
        ("FPS ogranicza procesor", "Niższa grafika niewiele da. Zamknij przeglądarkę i programy w tle, zmniejsz odległość rysowania i liczbę postaci.")
    } else {
        ("Nic nie pracuje na maksa", "Pewnie trzyma cię limit FPS albo V-Sync w grze (to w porządku) albo gra akurat stała w menu.")
    };
    let mut advice = vec![first.to_string()];
    if used.iter().any(|s| s.gpu2.is_some()) && average(|s| s.gpu.min(s.gpu2)) < 20 {
        advice.push("Druga karta prawie nic nie robiła: ta gra nie korzysta z SLI.".into());
    }
    if let Some(t) = hottest.filter(|t| *t >= 83) {
        advice.push(format!("Karta doszła do {t}°C. Wyczyść kurz i ustaw ostrzejszą krzywę wentylatorów."));
    }
    if used.iter().any(|s| s.too_hot) {
        advice.push("Karta zwalniała z gorąca: popraw przewiew w obudowie.".into());
    }
    if full(|s| (s.ram_used, s.ram_total)) > 0.9 {
        advice.push("Pamięć RAM była prawie pełna. Zamknij przeglądarkę przed graniem.".into());
    }
    if full(|s| (s.vram_used, s.vram_total)) > 0.95 {
        advice.push("Pamięć karty była pełna. Obniż jakość tekstur o jeden stopień, to usunie przycięcia.".into());
    }
    let lost = used.iter().filter(|s| s.ping.is_none()).count();
    // same braki to brak internetu albo zablokowany ping, a nie gubienie pakietów
    if lost * 50 > used.len() && lost < used.len() {
        advice.push(format!("Sieć gubiła pakiety ({lost} razy). Spróbuj kabla zamiast Wi-Fi."));
    }
    Some(Report { seconds: samples.len(), in_game, gpu, cpu, thread, hottest, verdict, advice })
}

#[derive(Clone, Copy, Debug)]
pub struct NetResult {
    pub sent: u32,
    pub received: u32,
    pub average: f32,
    /// średnia różnica między kolejnymi pingami
    pub jitter: f32,
    pub worst: u32,
}

impl NetResult {
    /// zgubione pakiety w procentach
    pub fn loss(&self) -> f32 {
        if self.sent == 0 { 0.0 } else { (self.sent - self.received) as f32 * 100.0 / self.sent as f32 }
    }

    fn from_times(sent: u32, times: &[u32]) -> NetResult {
        let count = times.len().max(1) as f32;
        let steps: u32 = times.windows(2).map(|w| w[0].abs_diff(w[1])).sum();
        NetResult {
            sent,
            received: times.len() as u32,
            average: times.iter().sum::<u32>() as f32 / count,
            jitter: steps as f32 / (times.len().saturating_sub(1)).max(1) as f32,
            worst: times.iter().copied().max().unwrap_or(0),
        }
    }
}

/// Seria 20 pingów (trwa kilka sekund, więc wołać w tle).
pub fn net_test(address: [u8; 4]) -> NetResult {
    const COUNT: u32 = 20;
    let Ok(icmp) = (unsafe { IcmpCreateFile() }) else { return NetResult::from_times(COUNT, &[]) };
    let times: Vec<u32> = (0..COUNT)
        .filter_map(|_| {
            std::thread::sleep(Duration::from_millis(100));
            ping(icmp, address)
        })
        .collect();
    unsafe {
        let _ = IcmpCloseHandle(icmp);
    }
    NetResult::from_times(COUNT, &times)
}

/// Teksty do nakładki (poza FPS i 1% low) i historia do jej wykresu.
#[derive(Clone)]
pub struct Overlay {
    /// kolejność jak w `pages::overlay::NAMES`
    pub text: [String; 10],
    pub cpu: VecDeque<f32>,
    pub gpu: VecDeque<f32>,
    pub temperature: VecDeque<f32>,
    pub hot: bool,
}

/// Odświeżane w tle co sekundę.
pub struct Readings(Arc<Mutex<Overlay>>);

impl Readings {
    pub fn start() -> Readings {
        let empty = Overlay {
            text: std::array::from_fn(|_| "—".to_string()),
            cpu: VecDeque::new(),
            gpu: VecDeque::new(),
            temperature: VecDeque::new(),
            hot: false,
        };
        let shared = Arc::new(Mutex::new(empty));
        let values = shared.clone();
        std::thread::spawn(move || {
            let mut sampler = Sampler::new();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let sample = sampler.read();
                let time = unsafe { GetLocalTime() };
                let clock = format!("{:02}:{:02}", time.wHour, time.wMinute);
                let dash = |v: Option<String>| v.unwrap_or_else(|| "—".into());
                let gigabytes = |bytes: u64| (bytes > 0).then(|| format!("{:.1} GB", bytes as f64 / 1_073_741_824.0).replace('.', ","));
                let Ok(mut out) = values.lock() else { continue };
                out.text = [
                    "—".into(),
                    dash(sample.cpu.map(|v| format!("{v}%"))),
                    dash(sample.gpu.map(|v| match sample.gpu2 {
                        Some(second) => format!("{v}% · {second}%"),
                        None => format!("{v}%"),
                    })),
                    dash(gigabytes(sample.ram_used)),
                    dash(sample.ping.map(|v| format!("{v} ms"))),
                    clock,
                    "—".into(),
                    dash(sample.temperature.map(|v| match sample.temperature2 {
                        Some(second) => format!("{v}° · {second}°C"),
                        None => format!("{v}°C"),
                    })),
                    dash(gigabytes(sample.vram_used)),
                    dash(sample.power_w.map(|v| format!("{v} W"))),
                ];
                out.hot = sample.too_hot || sample.temperature.max(sample.temperature2).is_some_and(|t| t >= 85);
                let push = |line: &mut VecDeque<f32>, value: Option<u32>| {
                    if let Some(value) = value {
                        line.push_back(value as f32);
                        if line.len() > 60 {
                            line.pop_front();
                        }
                    }
                };
                push(&mut out.cpu, sample.cpu);
                push(&mut out.gpu, sample.gpu);
                push(&mut out.temperature, sample.temperature);
            }
        });
        Readings(shared)
    }

    pub fn now(&self) -> Option<Overlay> {
        self.0.lock().ok().map(|v| v.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_statistics() {
        let r = NetResult::from_times(4, &[10, 20, 14]);
        assert_eq!((r.received, r.worst, r.jitter, r.loss()), (3, 20, 8.0, 25.0));
        let nothing = NetResult::from_times(20, &[]);
        assert_eq!((nothing.received, nothing.loss()), (0, 100.0));
    }

    #[test]
    fn slowest_frames_set_the_low() {
        let mut times: VecDeque<f32> = (0..990).map(|_| 5.0).collect();
        times.extend([20.0; 10]);
        assert_eq!(one_percent_low(&times), 200);
        times.extend([20.0; 5]);
        assert_eq!(one_percent_low(&times), 50);
        assert_eq!(one_percent_low(&VecDeque::from([5.0; 50])), 0);
    }

    #[test]
    fn recording_names_the_bottleneck() {
        let sample = |gpu, thread| Sample { gpu: Some(gpu), thread: Some(thread), cpu: Some(40), ping: Some(10), in_game: true, ..Default::default() };
        let verdict = |s: Sample| analyze(&vec![s; 60]).map(|r| r.verdict);
        assert_eq!(verdict(sample(98, 60)), Some("FPS ogranicza karta graficzna"));
        assert_eq!(verdict(sample(55, 97)), Some("FPS ogranicza procesor"));
        assert_eq!(verdict(sample(40, 40)), Some("Nic nie pracuje na maksa"));
        assert!(analyze(&[sample(1, 1); 5]).is_none());
    }
}
