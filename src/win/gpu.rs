//! Graphics card use per process, from the same counters Task Manager shows.
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RRF_RT_REG_QWORD, RRF_RT_REG_SZ};

const MB: f64 = 1024.0 * 1024.0;

#[derive(Default)]
pub struct Reading {
    /// Percent of the busiest engine, per process and for the whole card.
    pub busy: HashMap<u32, f32>,
    pub total: f32,
    /// Video memory in MB, per process and for the whole PC.
    pub memory: HashMap<u32, f32>,
    pub memory_total: f32,
}

pub struct Gpu {
    query: isize,
    engines: isize,
    own: isize,
    shared: isize,
    all_own: isize,
    all_shared: isize,
    /// Memory of the largest card in MB. 0 when graphics only borrow the memory of the PC.
    pub card_memory: f32,
}

/// `pid_1234_luid_..._engtype_3D` -> (1234, "luid_..._engtype_3D").
fn parse(instance: &str) -> Option<(u32, &str)> {
    let (pid, engine) = instance.strip_prefix("pid_")?.split_once('_')?;
    Some((pid.parse().ok()?, engine))
}

/// The memory of one graphics card in MB, or 0 when it only borrows from the PC. Intel's built-in
/// graphics can report up to 2 GB "of their own"; real cards with 1 or 2 GB exist from the others.
fn own_memory(device: &str, mb: f32) -> f32 {
    let least = if device.to_lowercase().contains("ven_8086") { 3000.0 } else { 900.0 };
    if mb >= least { mb } else { 0.0 }
}

/// The largest graphics card memory the drivers report, in MB.
fn largest_card() -> f32 {
    let mut best = 0f32;
    for i in 0..16 {
        let key = super::wide(&format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{i:04}"));
        let read = |name: &str, kind: u32, to: *mut c_void, mut size: u32| unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), super::wide(name).as_ptr(), kind, null_mut(), to, &mut size) == 0
        };
        let (mut bytes, mut device) = (0u64, [0u16; 200]);
        if read("HardwareInformation.qwMemorySize", RRF_RT_REG_QWORD | RRF_RT_REG_BINARY, &mut bytes as *mut u64 as *mut c_void, 8) {
            read("MatchingDeviceId", RRF_RT_REG_SZ, device.as_mut_ptr() as *mut c_void, 400);
            best = best.max(own_memory(&String::from_utf16_lossy(&device), (bytes as f64 / MB) as f32));
        }
    }
    best
}

impl Gpu {
    /// `None` when this PC has no such counters.
    pub fn open() -> Option<Gpu> {
        let mut query = 0isize;
        unsafe {
            if PdhOpenQueryW(null(), 0, &mut query) != 0 {
                return None;
            }
            let add = |path: &str| {
                let mut c = 0isize;
                if PdhAddEnglishCounterW(query, super::wide(path).as_ptr(), 0, &mut c) == 0 { c } else { 0 }
            };
            let g = Gpu {
                query,
                engines: add("\\GPU Engine(*)\\Utilization Percentage"),
                own: add("\\GPU Process Memory(*)\\Dedicated Usage"),
                shared: add("\\GPU Process Memory(*)\\Shared Usage"),
                all_own: add("\\GPU Adapter Memory(*)\\Dedicated Usage"),
                all_shared: add("\\GPU Adapter Memory(*)\\Shared Usage"),
                card_memory: largest_card(),
            };
            if g.engines == 0 {
                return None;
            }
            PdhCollectQueryData(query);
            Some(g)
        }
    }

    fn each(&self, counter: isize, mut f: impl FnMut(&str, f64)) {
        if counter == 0 {
            return;
        }
        unsafe {
            let (mut size, mut n) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut n, null_mut());
            if size == 0 {
                return;
            }
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut n, items) != 0 {
                return;
            }
            for it in std::slice::from_raw_parts(items, n as usize) {
                let v = it.FmtValue.Anonymous.doubleValue;
                if it.FmtValue.CStatus <= 1 && v.is_finite() && v > 0.0 {
                    f(&super::from_wide_ptr(it.szName), v);
                }
            }
        }
    }

    pub fn read(&mut self) -> Reading {
        let mut r = Reading::default();
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return r;
        }
        let mut engines: HashMap<String, f32> = HashMap::new();
        self.each(self.engines, |name, v| {
            if let Some((pid, engine)) = parse(name) {
                let e = r.busy.entry(pid).or_default();
                *e = e.max(v.min(100.0) as f32);
                *engines.entry(engine.to_string()).or_default() += v as f32;
            }
        });
        r.total = engines.values().fold(0.0f32, |a, b| a.max(*b)).min(100.0);
        // A card with its own memory: count that. Built-in graphics: what they borrow from the PC.
        let (each, all) = if self.card_memory > 0.0 { (self.own, self.all_own) } else { (self.shared, self.all_shared) };
        self.each(each, |name, v| {
            if let Some((pid, _)) = parse(name) {
                *r.memory.entry(pid).or_default() += (v / MB) as f32;
            }
        });
        self.each(all, |_, v| r.memory_total += (v / MB) as f32);
        r
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

#[test]
fn reads_the_process_out_of_a_counter_name() {
    assert_eq!(parse("pid_1234_luid_0x0_0xA_phys_0_eng_0_engtype_3D").unwrap().0, 1234);
    assert!(parse("other").is_none());
}

#[test]
fn small_cards_are_not_built_in_graphics() {
    assert_eq!(own_memory("pci\\ven_10de&dev_1d01", 2048.0), 2048.0);
    assert_eq!(own_memory("PCI\\VEN_8086&DEV_A7A0", 2048.0), 0.0);
    assert_eq!(own_memory("PCI\\VEN_8086&DEV_56A0", 16384.0), 16384.0);
    assert_eq!(own_memory("PCI\\VEN_1002&DEV_1638", 512.0), 0.0);
}
