//! The machine the runner works on, as a runner host of Magentos.
//!
//! The host keeps its ID in a state file, so every run on the machine reports
//! the same host, and each session registers it with its own agent's token:
//! the server then counts the machine's capacity once for all of its agents,
//! whatever project each works for. What the runner detects (architecture,
//! cores, memory, Git) can be replaced or completed on the command line.

use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    process::Command,
};

use magentos_contracts::{RegisterRunnerHostRequest, RunnerHostId, RunnerOffer};
use uuid::Uuid;

/// The runner's state directory: `$XDG_STATE_HOME/magentos/runner`, or
/// `~/.local/state/magentos/runner`.
pub fn default_state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".local").join("state")))?;
    Some(base.join("magentos").join("runner"))
}

/// The state file of the host's ID, in [`default_state_dir`].
pub fn default_id_file() -> Option<PathBuf> {
    default_state_dir().map(|dir| dir.join("host-id"))
}

/// The ID kept in `path`, or a new one written there.
pub fn load_or_create_id(path: &Path) -> io::Result<RunnerHostId> {
    match std::fs::read_to_string(path) {
        Ok(text) => Uuid::parse_str(text.trim())
            .map(RunnerHostId)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let id = Uuid::new_v4();
            std::fs::write(path, format!("{id}\n"))?;
            Ok(RunnerHostId(id))
        }
        Err(error) => Err(error),
    }
}

/// What the runner reports about the machine: its name, `arch` and `os`,
/// the `cpu` cores and `memory` (in MiB) its agents share, and the Git
/// version. Anything that cannot be detected is left out.
pub fn detect() -> RegisterRunnerHostRequest {
    let mut hardware = BTreeMap::from([
        ("arch".to_owned(), std::env::consts::ARCH.to_owned()),
        ("os".to_owned(), std::env::consts::OS.to_owned()),
    ]);
    hardware.retain(|_, value| !value.is_empty());
    let mut capacity = BTreeMap::new();
    if let Ok(cores) = std::thread::available_parallelism() {
        capacity.insert("cpu".to_owned(), cores.to_string());
    }
    if let Some(bytes) = memory_bytes() {
        capacity.insert("memory".to_owned(), format!("{}mib", bytes / (1024 * 1024)));
    }
    let mut software = BTreeMap::new();
    if let Some(version) = output("git", &["--version"])
        .and_then(|text| text.split_whitespace().nth(2).map(str::to_owned))
    {
        software.insert("git".to_owned(), version);
    }
    RegisterRunnerHostRequest {
        name: host_name(),
        hardware,
        capacity,
        software,
        offer: RunnerOffer::default(),
    }
}

fn host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| output("hostname", &[]))
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "runner".to_owned())
}

/// The machine's physical memory.
fn memory_bytes() -> Option<u64> {
    if cfg!(target_os = "macos") {
        return output("sysctl", &["-n", "hw.memsize"])?.trim().parse().ok();
    }
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find(|line| line.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use magentos_contracts::validate_register_runner_host;

    use super::*;

    #[test]
    fn a_host_keeps_its_id_between_runs() {
        let dir = std::env::temp_dir().join(format!("magentos-host-{}", Uuid::new_v4()));
        let path = dir.join("state").join("host-id");
        let first = load_or_create_id(&path).unwrap();
        assert_eq!(load_or_create_id(&path).unwrap(), first);
        std::fs::write(&path, "not an id").unwrap();
        assert!(
            load_or_create_id(&path).is_err(),
            "a damaged file is reported"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_detected_is_a_valid_registration() {
        let detected = detect();
        assert_eq!(validate_register_runner_host(&detected), Ok(()));
        assert!(detected.capacity.contains_key("cpu"));
        assert_eq!(detected.hardware["arch"], std::env::consts::ARCH);
    }
}
