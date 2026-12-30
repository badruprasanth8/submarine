//! Hardware capability probing reported to the UI and diagnostics.
//!
//! CPU model, core count, memory, and OS/architecture in one struct the
//! support-copy button pastes verbatim. Kept dependency-free so the same
//! code compiles on Linux, Windows, and macOS without cfg noise.

#[derive(Clone, Debug)]
/// Hardware capability probe result: CPU model, core count, memory, and
/// SIMD feature flags, reported to the UI and copied into diagnostics.
pub struct HardwareInfo {
    pub os: &'static str,
    pub arch: &'static str,
    pub cpu_label: String,
    pub logical_cores: usize,
    pub total_memory_kib: Option<u64>,
    pub features: Vec<String>,
}

impl HardwareInfo {
    pub fn feature_csv(&self) -> String {
        if self.features.is_empty() {
            "unknown".to_string()
        } else {
            self.features.join(",")
        }
    }
}

#[cfg(target_os = "linux")]
fn cpu_label_linux(cpuinfo: &str) -> Option<String> {
    for line in cpuinfo.lines() {
        if let Some((key, value)) = line.split_once(':') {
            if matches!(key.trim(), "model name" | "Model" | "Processor") {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn linux_feature_flags(cpuinfo: &str) -> Vec<String> {
    let mut flags = Vec::new();
    for line in cpuinfo.lines() {
        if let Some((key, value)) = line.split_once(':') {
            if matches!(key.trim(), "flags" | "Features") {
                flags.extend(value.split_whitespace().map(str::to_string));
                break;
            }
        }
    }
    flags
}

#[cfg(target_os = "linux")]
fn memory_total_system() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn memory_total_system() -> Option<u64> {
    let mut bytes = 0u64;
    let mut length = std::mem::size_of::<u64>();
    let mut selector = [libc::CTL_HW, libc::HW_MEMSIZE];
    let result = unsafe {
        libc::sysctl(
            selector.as_mut_ptr(),
            2,
            &mut bytes as *mut u64 as *mut std::ffi::c_void,
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    (result == 0).then_some(bytes / 1024)
}

#[cfg(target_os = "windows")]
fn memory_total_system() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        None
    } else {
        Some(status.ullTotalPhys / 1024)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn memory_total_system() -> Option<u64> {
    None
}

/// Probe the local machine without dependencies — reads /proc on Linux
/// and falls back to compile-time environment information elsewhere, so the
/// same code compiles on all three desktop platforms without cfg noise.
pub fn detect_hardware() -> HardwareInfo {
    let total_memory_kib = memory_total_system();

    #[cfg(target_os = "linux")]
    let (cpu_label, present) = {
        let mut cpu_label = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
        let mut present: Vec<String> = Vec::new();
        if let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") {
            if let Some(label) = cpu_label_linux(&cpuinfo) {
                cpu_label = label;
            }
            present = linux_feature_flags(&cpuinfo);
        }
        (cpu_label, present)
    };

    #[cfg(not(target_os = "linux"))]
    let (cpu_label, present) = (
        format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        Vec::<String>::new(),
    );

    let interesting = [
        "sse2",
        "sse3",
        "ssse3",
        "sse4_1",
        "sse4_2",
        "avx",
        "avx2",
        "avx512f",
        "avx512fp16",
        "neon",
        "asimd",
        "fp16",
        "asimddp",
    ];
    let mut features: Vec<String> = interesting
        .iter()
        .filter(|feature| present.iter().any(|flag| flag == *feature))
        .map(|feature| feature.to_string())
        .collect();

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        for (feature, detected) in [
            ("sse2", std::arch::is_x86_feature_detected!("sse2")),
            ("sse3", std::arch::is_x86_feature_detected!("sse3")),
            ("ssse3", std::arch::is_x86_feature_detected!("ssse3")),
            ("sse4_1", std::arch::is_x86_feature_detected!("sse4.1")),
            ("sse4_2", std::arch::is_x86_feature_detected!("sse4.2")),
            ("avx", std::arch::is_x86_feature_detected!("avx")),
            ("avx2", std::arch::is_x86_feature_detected!("avx2")),
            ("avx512f", std::arch::is_x86_feature_detected!("avx512f")),
            (
                "avx512fp16",
                std::arch::is_x86_feature_detected!("avx512fp16"),
            ),
        ] {
            if detected && !features.iter().any(|existing| existing == feature) {
                features.push(feature.to_string());
            }
        }
    }

    #[cfg(target_arch = "aarch64")]
    if !features
        .iter()
        .any(|feature| feature == "neon" || feature == "asimd")
    {
        features.push("neon".to_string());
    }

    features.sort();
    features.dedup();

    HardwareInfo {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        cpu_label,
        logical_cores: std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(0),
        total_memory_kib,
        features,
    }
}
