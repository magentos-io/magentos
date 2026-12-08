//! How busy the host is, for the availability report. Reported for display:
//! nothing decides on it.

use std::collections::BTreeMap;

/// `cpu_percent`, the one-minute load average over the CPUs, and
/// `memory_percent`, the memory in use. A measure the platform does not give
/// is left out: macOS gives no memory figure here.
pub async fn measure() -> BTreeMap<String, u32> {
    let mut load = BTreeMap::new();
    if let Some(average) = load_average().await {
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        load.insert("cpu_percent".to_owned(), percent(average, cpus as f64));
    }
    if let Ok(meminfo) = tokio::fs::read_to_string("/proc/meminfo").await
        && let Some(used) = memory_percent(&meminfo)
    {
        load.insert("memory_percent".to_owned(), used);
    }
    load
}

async fn load_average() -> Option<f64> {
    if let Ok(text) = tokio::fs::read_to_string("/proc/loadavg").await {
        return text.split_whitespace().next()?.parse().ok();
    }
    if !cfg!(target_os = "macos") {
        return None;
    }
    // Prints `{ 1.23 1.10 1.05 }`.
    let output = tokio::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .await
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    text.split_whitespace().nth(1)?.parse().ok()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=10000 first"
)]
fn percent(part: f64, whole: f64) -> u32 {
    (part / whole * 100.0).round().clamp(0.0, 10_000.0) as u32
}

fn memory_percent(meminfo: &str) -> Option<u32> {
    let field = |name: &str| -> Option<f64> {
        let line = meminfo.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    };
    let total = field("MemTotal:")?;
    let available = field("MemAvailable:")?;
    (total > 0.0).then(|| percent(total - available, total))
}

#[cfg(test)]
mod tests {
    use super::memory_percent;

    #[test]
    fn reads_the_memory_in_use() {
        let meminfo = "MemTotal: 1000 kB\nMemFree: 10 kB\nMemAvailable: 250 kB\n";
        assert_eq!(memory_percent(meminfo), Some(75));
        assert_eq!(memory_percent("MemTotal: 1000 kB\n"), None);
    }
}
