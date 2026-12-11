//! Process statistics for the benchmark: RSS now, peak RSS, physical footprint (macOS).

/// Peak resident set size in bytes (`getrusage`; macOS reports bytes, Linux KiB).
pub fn peak_rss() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return 0;
    }
    let raw = usage.ru_maxrss as u64;
    if cfg!(target_os = "macos") { raw } else { raw * 1024 }
}

/// CPU time this process has consumed so far, as `(user, system)` seconds summed over all its
/// threads (`getrusage`). Two readings bracket a run: the difference over the wall time is the
/// number of cores the process kept busy, which exposes a thread that spins while it waits.
pub fn cpu_times() -> (f64, f64) {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return (0.0, 0.0);
    }
    let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    (secs(usage.ru_utime), secs(usage.ru_stime))
}

/// `(resident_size, phys_footprint)` of this process in bytes via mach `task_info`.
#[cfg(target_os = "macos")]
pub fn memory() -> (u64, u64) {
    // task_vm_info_data_t: only the leading fields we need; the kernel fills up to the count we pass.
    #[repr(C)]
    #[derive(Default)]
    struct TaskVmInfo {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
        _rest: [u64; 24],
    }
    const TASK_VM_INFO: u32 = 22;
    let mut info = TaskVmInfo::default();
    let mut count = (std::mem::size_of::<TaskVmInfo>() / 4) as u32;
    #[allow(deprecated)]
    let kr = unsafe {
        libc::task_info(libc::mach_task_self(), TASK_VM_INFO, &mut info as *mut _ as *mut i32, &mut count)
    };
    if kr != 0 { (0, 0) } else { (info.resident_size, info.phys_footprint) }
}

#[cfg(not(target_os = "macos"))]
pub fn memory() -> (u64, u64) {
    let rss = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|p| p.parse::<u64>().ok()))
        .map_or(0, |pages| pages * 4096);
    (rss, rss)
}
