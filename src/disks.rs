//! Dyski w komputerze: model, HDD czy SSD, litery i wolne miejsce. Tylko odczyt.

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DEVICE_TRIM_DESCRIPTOR, DISK_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
    IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
    StorageDeviceTrimProperty,
};
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Default)]
pub struct Disk {
    pub name: String,
    /// `None`: Windows nie mówi, jaki to rodzaj
    pub hdd: Option<bool>,
    pub bus: &'static str,
    pub size_gb: u64,
    /// (litera, wolne GB)
    pub volumes: Vec<(char, u64)>,
}

impl Disk {
    pub fn kind(&self) -> &'static str {
        match (self.hdd, self.bus) {
            (Some(true), _) => "HDD (talerzowy)",
            (Some(false), "NVMe") => "SSD NVMe",
            (Some(false), _) => "SSD",
            (None, _) => "nieznany rodzaj",
        }
    }

    pub fn has(&self, letter: char) -> bool {
        self.volumes.iter().any(|v| v.0 == letter.to_ascii_uppercase())
    }

    pub fn letters(&self) -> String {
        self.volumes.iter().map(|v| format!("{}:", v.0)).collect::<Vec<_>>().join(", ")
    }

    /// Dwa dyski spięte bez kopii: awaria jednego kasuje wszystko.
    pub fn striped(&self) -> bool {
        self.name.to_lowercase().contains("raid 0")
    }
}

/// Uchwyt do samego pytania o dane: bez prawa odczytu i zapisu.
fn open(path: &str) -> Option<HANDLE> {
    unsafe {
        CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()
    }
}

fn control(device: HANDLE, code: u32, input: Option<&STORAGE_PROPERTY_QUERY>, output: *mut c_void, size: usize) -> bool {
    let mut returned = 0;
    unsafe {
        DeviceIoControl(
            device,
            code,
            input.map(|q| std::ptr::from_ref(q).cast()),
            input.map_or(0, |_| size_of::<STORAGE_PROPERTY_QUERY>() as u32),
            Some(output),
            size as u32,
            Some(&mut returned),
            None,
        )
        .is_ok()
    }
}

fn property(device: HANDLE, id: STORAGE_PROPERTY_ID, output: *mut c_void, size: usize) -> bool {
    let query = STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, ..Default::default() };
    control(device, IOCTL_STORAGE_QUERY_PROPERTY, Some(&query), output, size)
}

fn text_at(buffer: &[u8], offset: u32) -> String {
    let start = offset as usize;
    if start == 0 || start >= buffer.len() {
        return String::new();
    }
    let end = buffer[start..].iter().position(|&c| c == 0).map_or(buffer.len(), |n| start + n);
    String::from_utf8_lossy(&buffer[start..end]).trim().to_string()
}

fn describe(device: HANDLE) -> Option<Disk> {
    let mut geometry = DISK_GEOMETRY_EX::default();
    let size = size_of::<DISK_GEOMETRY_EX>() + 64;
    let mut raw = vec![0u64; size.div_ceil(8)];
    if control(device, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, raw.as_mut_ptr().cast(), raw.len() * 8) {
        geometry = unsafe { raw.as_ptr().cast::<DISK_GEOMETRY_EX>().read() };
    }
    let size_gb = geometry.DiskSize as u64 / 1_073_741_824;
    // puste czytniki kart
    if size_gb == 0 {
        return None;
    }

    let mut buffer = vec![0u32; 256];
    let bytes = buffer.len() * 4;
    let (mut name, mut bus) = (String::new(), "");
    if property(device, StorageDeviceProperty, buffer.as_mut_ptr().cast(), bytes) {
        let header = unsafe { buffer.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>().read() };
        let data = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), bytes) };
        let vendor = text_at(data, header.VendorIdOffset);
        let product = text_at(data, header.ProductIdOffset);
        name = if vendor.is_empty() || vendor == "ATA" || vendor == "NVMe" { product } else { format!("{vendor} {product}") };
        bus = match header.BusType.0 {
            3 => "ATA",
            7 => "USB",
            8 => "RAID",
            11 => "SATA",
            12 | 13 => "karta SD",
            17 => "NVMe",
            _ => "",
        };
    }

    let mut seek = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut trim = DEVICE_TRIM_DESCRIPTOR::default();
    let hdd = if property(device, StorageDeviceSeekPenaltyProperty, (&raw mut seek).cast(), size_of_val(&seek)) {
        Some(seek.IncursSeekPenalty)
    } else if property(device, StorageDeviceTrimProperty, (&raw mut trim).cast(), size_of_val(&trim)) && trim.TrimEnabled {
        Some(false)
    } else if bus == "NVMe" {
        Some(false)
    } else {
        None
    };
    Some(Disk { name, hdd, bus, size_gb, volumes: Vec::new() })
}

pub fn scan() -> Vec<Disk> {
    let mut found: Vec<(u32, Disk)> = Vec::new();
    for number in 0..32 {
        let Some(device) = open(&format!(r"\\.\PhysicalDrive{number}")) else { continue };
        if let Some(disk) = describe(device) {
            found.push((number, disk));
        }
        unsafe {
            let _ = CloseHandle(device);
        }
    }
    let present = unsafe { GetLogicalDrives() };
    for letter in (b'A'..=b'Z').filter(|l| present & (1 << (l - b'A')) != 0).map(char::from) {
        let root = HSTRING::from(format!("{letter}:\\"));
        // tylko dyski stałe i wymienne; sieciowe i płyty pomijamy
        if !matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3) {
            continue;
        }
        let Some(device) = open(&format!(r"\\.\{letter}:")) else { continue };
        let mut number = STORAGE_DEVICE_NUMBER::default();
        let known = control(device, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, (&raw mut number).cast(), size_of_val(&number));
        unsafe {
            let _ = CloseHandle(device);
        }
        if !known {
            continue;
        }
        let mut free = 0u64;
        unsafe {
            let _ = GetDiskFreeSpaceExW(&root, Some(&mut free), None, None);
        }
        if let Some((_, disk)) = found.iter_mut().find(|d| d.0 == number.DeviceNumber) {
            disk.volumes.push((letter, free / 1_073_741_824));
        }
    }
    let mut disks: Vec<Disk> = found.into_iter().map(|d| d.1).collect();
    // najpierw ten z Windowsem
    disks.sort_by_key(|d| !d.has('C'));
    disks
}

/// Dysk, na którym leży ścieżka.
pub fn of<'a>(disks: &'a [Disk], path: &std::path::Path) -> Option<&'a Disk> {
    let letter = path.to_str()?.chars().next()?;
    disks.iter().find(|d| d.has(letter))
}
