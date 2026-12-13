//! CPU topology, hardware profile, and thread pinning for inference.
//!
//! Hybrid CPUs (Apple Silicon P/E cores, ARM big.LITTLE phones like Google Tensor G4,
//! Intel P/E cores) make "all logical CPUs" the wrong default: a parallel matvec finishes
//! when its slowest chunk does, so efficiency cores drag every step down. On Android/Linux
//! we also pin rayon worker threads to the performance-core mask (`sched_setaffinity`) so
//! the scheduler does not migrate a worker onto a little core mid-step.

use serde::Serialize;

/// Detected CPU/accelerator profile exposed to Settings and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HardwareProfile {
    pub soc: String,
    pub arch: String,
    pub total_cores: usize,
    pub perf_cores: usize,
    pub perf_core_ids: Vec<usize>,
    pub neon_dotprod: bool,
    pub neon_i8mm: bool,
    pub neon_fp16: bool,
    pub affinity_supported: bool,
    pub backend: String,
    pub tpu_note: String,
}

/// Threads to use for inference: performance cores where the OS tells us, else all CPUs.
pub fn performance_cores() -> usize {
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    detect().map_or(all, |p| p.clamp(1, all))
}

/// CPU IDs of the performance cluster (prime + big cores on big.LITTLE phones).
/// Empty when the OS does not expose per-CPU max frequencies.
pub fn performance_core_ids() -> Vec<usize> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        fast_core_ids(&read_linux_cpu_freqs())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        Vec::new()
    }
}

/// Pins the current thread to the performance-core CPU mask on Android/Linux when a hybrid
/// cluster is detected. Returns `true` if affinity was applied.
pub fn pin_current_thread_to_performance_cores() -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let ids = performance_core_ids();
        let all = std::thread::available_parallelism().map_or(1, |n| n.get());
        if ids.is_empty() || ids.len() >= all {
            return false;
        }
        set_thread_affinity(&ids)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        false
    }
}

/// Probes the current device's CPU topology and ARM64/SIMD capabilities.
pub fn hardware_profile() -> HardwareProfile {
    let total_cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let perf_cores = performance_cores();
    let perf_core_ids = performance_core_ids();
    let (neon_dotprod, neon_i8mm, neon_fp16) = detect_arm_features();
    let soc = detect_soc();
    let affinity_supported = cfg!(any(target_os = "linux", target_os = "android"))
        && !perf_core_ids.is_empty()
        && perf_core_ids.len() < total_cores;

    let simd = if neon_i8mm && neon_dotprod {
        "NEON dotprod+i8mm"
    } else if neon_dotprod {
        "NEON dotprod"
    } else if detect_x86_avx2_fma() {
        "AVX2+FMA"
    } else {
        "scalar/portable"
    };
    let pin = if affinity_supported {
        format!("{perf_cores}/{total_cores} P-cores pinned")
    } else {
        format!("{perf_cores}/{total_cores} threads")
    };
    let backend = format!("Rust Q8_0 ({simd}, {pin})");
    let tpu_note = "Tensor TPU only accepts AOT LiteRT graphs; pure-Rust Qwen3 runs on pinned X4/A720 P-cores with NEON dotprod.".to_owned();

    HardwareProfile {
        soc,
        arch: std::env::consts::ARCH.to_owned(),
        total_cores,
        perf_cores,
        perf_core_ids,
        neon_dotprod,
        neon_i8mm,
        neon_fp16,
        affinity_supported,
        backend,
        tpu_note,
    }
}

fn detect_x86_avx2_fma() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

fn detect_arm_features() -> (bool, bool, bool) {
    #[cfg(target_arch = "aarch64")]
    {
        (
            std::arch::is_aarch64_feature_detected!("dotprod"),
            std::arch::is_aarch64_feature_detected!("i8mm"),
            std::arch::is_aarch64_feature_detected!("fp16"),
        )
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        (false, false, false)
    }
}

/// Normalizes known SoC strings (for example Pixel 9's `GS401` / `zumapro`) into a friendly name.
pub fn normalize_soc_name(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('\0').trim();
    if trimmed.is_empty() {
        return std::env::consts::ARCH.to_owned();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("tensor g4") || lower.contains("gs401") || lower.contains("zumapro") {
        return "Google Tensor G4".to_owned();
    }
    if lower.contains("tensor g3") || lower.contains("gs301") || lower.contains("zuma") {
        return "Google Tensor G3".to_owned();
    }
    if lower.contains("tensor g2") || lower.contains("gs201") {
        return "Google Tensor G2".to_owned();
    }
    if lower.contains("tensor g5") || lower.contains("laguna") {
        return "Google Tensor G5".to_owned();
    }
    trimmed.to_owned()
}

#[cfg(target_os = "android")]
fn detect_soc() -> String {
    for prop in ["ro.soc.model", "ro.hardware.chipname", "ro.board.platform"] {
        if let Ok(out) = std::process::Command::new("/system/bin/getprop")
            .arg(prop)
            .output()
        {
            if let Ok(s) = String::from_utf8(out.stdout) {
                let norm = normalize_soc_name(&s);
                if !norm.is_empty() && norm != std::env::consts::ARCH {
                    return norm;
                }
            }
        }
    }
    for path in ["/sys/devices/soc0/soc_id", "/proc/device-tree/model"] {
        if let Ok(s) = std::fs::read_to_string(path) {
            let norm = normalize_soc_name(&s);
            if !norm.is_empty() && norm != std::env::consts::ARCH {
                return norm;
            }
        }
    }
    std::env::consts::ARCH.to_owned()
}

#[cfg(target_os = "macos")]
fn detect_soc() -> String {
    std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| normalize_soc_name(&s))
        .unwrap_or_else(|| std::env::consts::ARCH.to_owned())
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
fn detect_soc() -> String {
    std::fs::read_to_string("/proc/device-tree/model")
        .ok()
        .map(|s| normalize_soc_name(&s))
        .unwrap_or_else(|| std::env::consts::ARCH.to_owned())
}

#[cfg(target_os = "macos")]
fn detect() -> Option<usize> {
    // `hw.perflevel0` is the performance cluster on Apple Silicon (absent on Intel Macs).
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.perflevel0.physicalcpu"])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_linux_cpu_freqs() -> Vec<(usize, u64)> {
    let mut freqs = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/devices/system/cpu") else {
        return freqs;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(rest) = name.strip_prefix("cpu") else {
            continue;
        };
        let Ok(id) = rest.parse::<usize>() else {
            continue;
        };
        let path = entry.path().join("cpufreq/cpuinfo_max_freq");
        if let Some(khz) = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            freqs.push((id, khz));
        }
    }
    freqs.sort_by_key(|&(id, _)| id);
    freqs
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn detect() -> Option<usize> {
    let freqs: Vec<u64> = read_linux_cpu_freqs().into_iter().map(|(_, f)| f).collect();
    fast_cores(&freqs)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
fn detect() -> Option<usize> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(unsafe_code)]
fn set_thread_affinity(cpu_ids: &[usize]) -> bool {
    extern "C" {
        fn sched_setaffinity(pid: i32, cpusetsize: usize, mask: *const usize) -> i32;
    }
    const WORDS: usize = 16; // 1024-bit cpu_set_t on 64-bit Linux/Android
    let bits = usize::BITS as usize;
    let mut mask = [0usize; WORDS];
    let mut any = false;
    for &cpu in cpu_ids {
        let word = cpu / bits;
        if word < WORDS {
            mask[word] |= 1usize << (cpu % bits);
            any = true;
        }
    }
    if !any {
        return false;
    }
    // SAFETY: `mask` is a valid aligned 1024-bit bitset and `pid = 0` targets the calling thread.
    unsafe { sched_setaffinity(0, size_of_val(&mask), mask.as_ptr()) == 0 }
}

/// Cores whose max frequency is within 75% of the fastest: the prime + big clusters on a
/// phone, everything on a homogeneous desktop. `None` when frequencies are unknown.
pub fn fast_cores(max_freqs_khz: &[u64]) -> Option<usize> {
    let top = *max_freqs_khz.iter().max()?;
    if top == 0 {
        return None;
    }
    Some(max_freqs_khz.iter().filter(|&&f| f * 4 >= top * 3).count())
}

/// CPU IDs whose max frequency is within 75% of the fastest, sorted ascending.
pub fn fast_core_ids(cpus: &[(usize, u64)]) -> Vec<usize> {
    let Some(top) = cpus.iter().map(|&(_, f)| f).max() else {
        return Vec::new();
    };
    if top == 0 {
        return Vec::new();
    }
    let mut ids: Vec<usize> = cpus
        .iter()
        .filter(|&&(_, f)| f * 4 >= top * 3)
        .map(|&(id, _)| id)
        .collect();
    ids.sort_unstable();
    ids
}

/// System resource headroom tier computed at preflight to protect UI smoothness, battery, and RAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadroomTier {
    /// Plugged in / full P-core clock with plenty of RAM: maximum prefetch & throughput.
    Full,
    /// Moderate core count or RAM: reserve 1 core for UI/audio, single-verse lookahead.
    Balanced,
    /// Low Power Mode or constrained cores: conservative threads & queue depth to avoid stutter.
    Saver,
}

/// Preflight hardware & resource headroom budget used by TTS worker, call stage, and prefetch queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreflightHeadroom {
    pub tier: HeadroomTier,
    pub low_power_mode: bool,
    pub total_cores: usize,
    pub perf_cores: usize,
    pub recommended_threads: usize,
    /// Maximum verses allowed in the background prefetch queue ahead of active playback.
    pub max_prefetch_verses: usize,
    pub recommended_quant: String,
    pub advisory: String,
}

/// Detects macOS Low Power Mode (`pmset -g` -> `lowpowermode 1`). Returns `false` elsewhere.
pub fn detect_low_power_mode() -> bool {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("pmset")
            .arg("-g")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .is_some_and(|s| {
                s.lines().any(|line| {
                    let trimmed = line.trim();
                    trimmed.starts_with("lowpowermode") && trimmed.ends_with('1')
                })
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Computes a safe, adaptive preflight resource budget so TTS + Edge LLM never starve UI or audio.
pub fn preflight_headroom() -> PreflightHeadroom {
    let total_cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let perf_cores = performance_cores().clamp(1, total_cores);
    let low_power_mode = detect_low_power_mode();

    let (tier, recommended_threads, max_prefetch_verses, recommended_quant, advisory) =
        if low_power_mode {
            (
                HeadroomTier::Saver,
                perf_cores.clamp(1, 4),
                1,
                "Q4_K_M".to_owned(),
                "Low Power Mode active: using Q4_K_M and bounded 1-verse prefetch for smooth audio."
                    .to_owned(),
            )
        } else if perf_cores >= 4 && !cfg!(target_os = "android") {
            (
                HeadroomTier::Full,
                perf_cores,
                2,
                "Q4_K_M".to_owned(),
                format!(
                    "Full headroom ({perf_cores} P-cores): pipelined 2-verse prefetch enabled."
                ),
            )
        } else {
            (
                HeadroomTier::Balanced,
                perf_cores.max(1),
                1,
                "Q4_K_M".to_owned(),
                format!("Balanced headroom ({perf_cores} P-cores): 1-verse lookahead queue."),
            )
        };

    PreflightHeadroom {
        tier,
        low_power_mode,
        total_cores,
        perf_cores,
        recommended_threads,
        max_prefetch_verses,
        recommended_quant,
        advisory,
    }
}

/// Initializes rayon's global thread pool once for in-process inference (Android JNI & desktop):
/// - Limits threads to performance cores (`recommended_threads`) so big.LITTLE efficiency cores
///   never stall parallel matvec barriers (3-5x speedup on Tensor G4).
/// - Uses an 8 MiB stack per worker thread to prevent Android `bionic` 1 MiB stack overflows.
/// - Pins every rayon worker thread to the performance-core CPU mask via `sched_setaffinity`.
pub fn init_performance_rayon_pool() -> PreflightHeadroom {
    static INIT: std::sync::OnceLock<PreflightHeadroom> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        let headroom = preflight_headroom();
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(headroom.recommended_threads)
            .stack_size(8 * 1024 * 1024)
            .thread_name(|idx| format!("metanoia-pcore-{idx}"))
            .start_handler(|_| {
                let _ = pin_current_thread_to_performance_cores();
            })
            .build_global();
        headroom
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_9_counts_prime_and_big_cores_not_little() {
        // Tensor G4: 4x A520 @1.92 GHz (cpu0-3), 3x A720 @2.6 GHz (cpu4-6), 1x X4 @3.1 GHz (cpu7).
        let pixel = [
            1_920_000, 1_920_000, 1_920_000, 1_920_000, 2_600_000, 2_600_000, 2_600_000, 3_105_000,
        ];
        assert_eq!(fast_cores(&pixel), Some(4));
        let pairs: Vec<(usize, u64)> = pixel.iter().copied().enumerate().collect();
        assert_eq!(fast_core_ids(&pairs), vec![4, 5, 6, 7]);
    }

    #[test]
    fn normalizes_tensor_g4_identifiers() {
        assert_eq!(normalize_soc_name("GS401\n"), "Google Tensor G4");
        assert_eq!(normalize_soc_name("zumapro"), "Google Tensor G4");
        assert_eq!(normalize_soc_name("Tensor G4"), "Google Tensor G4");
    }

    #[test]
    fn homogeneous_desktop_uses_every_core() {
        assert_eq!(fast_cores(&[4_000_000; 16]), Some(16));
    }

    #[test]
    fn unknown_frequencies_fall_back() {
        assert_eq!(fast_cores(&[]), None);
        assert_eq!(fast_cores(&[0, 0]), None);
        assert!(fast_core_ids(&[]).is_empty());
    }

    #[test]
    fn detected_count_is_within_bounds() {
        let n = performance_cores();
        let all = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert!((1..=all).contains(&n), "{n} of {all}");
    }

    #[test]
    fn hardware_profile_has_valid_bounds() {
        let p = hardware_profile();
        assert!(p.total_cores >= 1);
        assert!((1..=p.total_cores).contains(&p.perf_cores));
        assert!(!p.soc.is_empty());
        assert!(!p.backend.is_empty());
    }
}
