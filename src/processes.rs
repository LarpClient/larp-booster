//! Programy z oknem i ile RAM-u biorą. Zamykanie jest łagodne (jak kliknięcie X), nic nie zabijamy.

use std::collections::{HashMap, HashSet};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::BOOL;

#[derive(Clone)]
pub struct Program {
    pub name: String,
    pub mb: u64,
}

fn processes() -> Vec<(u32, String)> {
    let mut list = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return list };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            list.push((entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..end])));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    list
}

unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let list = &mut *(data.0 as *mut Vec<(HWND, u32)>);
        let owned = GetWindow(window, GW_OWNER).is_ok_and(|o| !o.0.is_null());
        if IsWindowVisible(window).as_bool() && !owned && GetWindowTextLengthW(window) > 0 {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            list.push((window, pid));
        }
        true.into()
    }
}

fn windows() -> Vec<(HWND, u32)> {
    let mut list: Vec<(HWND, u32)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

fn memory(pid: u32) -> u64 {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return 0 };
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let ok = GetProcessMemoryInfo(process, &mut counters, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok();
        let _ = CloseHandle(process);
        if ok { counters.WorkingSetSize as u64 } else { 0 }
    }
}

/// Czego nie proponujemy zamykać: system i my sami.
fn protected(name: &str) -> bool {
    let name = name.to_lowercase();
    ["explorer.exe", "larpbooster", "larp-booster", "applicationframehost", "textinputhost", "systemsettings", "shellexperiencehost"]
        .iter()
        .any(|p| name.starts_with(p))
}

/// Największe programy z oknem; pamięć liczona razem ze wszystkimi procesami o tej nazwie.
pub fn heavy() -> Vec<Program> {
    let all = processes();
    let with_window: HashSet<u32> = windows().into_iter().map(|w| w.1).collect();
    let names: HashSet<&str> =
        all.iter().filter(|p| with_window.contains(&p.0) && !protected(&p.1)).map(|p| p.1.as_str()).collect();
    let mut total: HashMap<&str, u64> = HashMap::new();
    for (pid, name) in &all {
        if names.contains(name.as_str()) {
            *total.entry(name).or_default() += memory(*pid);
        }
    }
    let mut list: Vec<Program> = total.into_iter().map(|(n, bytes)| Program { name: n.into(), mb: bytes / 1_048_576 }).collect();
    list.sort_by_key(|p| std::cmp::Reverse(p.mb));
    list.truncate(10);
    list
}

pub fn close(name: &str) {
    if protected(name) {
        return;
    }
    let ids: HashSet<u32> = processes().into_iter().filter(|p| p.1 == name).map(|p| p.0).collect();
    for (window, pid) in windows() {
        if ids.contains(&pid) {
            unsafe {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}
