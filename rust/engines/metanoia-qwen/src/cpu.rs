//! CPU topology, detected at runtime with no dependencies: how many *performance* cores to
//! run inference threads on. Hybrid CPUs (Apple Silicon P/E cores, ARM big.LITTLE phones,
//! Intel P/E cores) make "all logical CPUs" the wrong default: a parallel matvec finishes when
//! its slowest chunk does, so efficiency cores drag every step down.

/// Threads to use for inference: performance cores where the OS tells us, else all CPUs.
pub fn performance_cores() -> usize {
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    detect().map_or(all, |p| p.clamp(1, all))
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
fn detect() -> Option<usize> {
    let mut freqs = Vec::new();
    for entry in std::fs::read_dir("/sys/devices/system/cpu").ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("cpu") || !name[3..].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let path = entry.path().join("cpufreq/cpuinfo_max_freq");
        if let Some(khz) = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            freqs.push(khz);
        }
    }
    fast_cores(&freqs)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
fn detect() -> Option<usize> {
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_9_counts_prime_and_big_cores_not_little() {
        // Tensor G4: 1x X4 @3.1 GHz, 3x A720 @2.6 GHz, 4x A520 @1.92 GHz.
        let pixel = [
            3_105_000, 2_600_000, 2_600_000, 2_600_000, 1_920_000, 1_920_000, 1_920_000, 1_920_000,
        ];
        assert_eq!(fast_cores(&pixel), Some(4));
    }

    #[test]
    fn homogeneous_desktop_uses_every_core() {
        assert_eq!(fast_cores(&[4_000_000; 16]), Some(16));
    }

    #[test]
    fn unknown_frequencies_fall_back() {
        assert_eq!(fast_cores(&[]), None);
        assert_eq!(fast_cores(&[0, 0]), None);
    }

    #[test]
    fn detected_count_is_within_bounds() {
        let n = performance_cores();
        let all = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert!((1..=all).contains(&n), "{n} of {all}");
    }
}
