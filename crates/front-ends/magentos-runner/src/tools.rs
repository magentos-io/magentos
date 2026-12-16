//! Installing the tools a run needs, into a cache.
//!
//! The server names the tools of a run (`ToolSpec`: a name, a version, and a
//! download per platform with its SHA-256). The runner fetches each one that
//! the kit's image lacks, checks the checksum before it writes anything, and
//! unpacks it into `<root>/<name>/<version>-<checksum>/`. The cache is keyed
//! by the checksum, so a tool that changed upstream is never taken for the
//! old one, and only this module writes to it: the sandbox mounts it
//! read-only and gets the tools' `bin` directories on its `PATH`.
//!
//! Nothing a download says is trusted: an archive entry that is absolute or
//! climbs out with `..` is refused, and so is a download whose checksum is not
//! the registry's.

use std::{
    io::Read,
    path::{Component, Path, PathBuf},
};

use flate2::read::GzDecoder;
use magentos_contracts::ToolSpec;
use sha2::{Digest, Sha256};

/// The most a download may be, in bytes.
const MAX_DOWNLOAD: u64 = 1 << 30;
/// The marker of a complete installation.
const COMPLETE: &str = ".magentos-complete";

/// The platform name registry entries use, for the machine tools run on: the
/// host, or, with Docker, a Linux container of the host's architecture.
pub fn platform(in_container: bool) -> String {
    let os = if in_container {
        "linux"
    } else {
        match std::env::consts::OS {
            "macos" => "macos",
            "windows" => "windows",
            _ => "linux",
        }
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" | "arm64" => "aarch64",
        _ => "x86_64",
    };
    format!("{os}-{arch}")
}

/// A tool in the cache.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installed {
    /// The tool's name.
    pub name: String,
    /// The directory with its programs, relative to the cache's root.
    pub bin_dir: PathBuf,
}

/// Installs `tools` into `root`, fetching those not already there.
pub async fn install(
    root: &Path,
    tools: &[ToolSpec],
    platform: &str,
) -> Result<Vec<Installed>, String> {
    let mut installed = Vec::new();
    for tool in tools {
        let download = tool
            .downloads
            .iter()
            .find(|download| download.platform == platform)
            .ok_or_else(|| {
                format!(
                    "the tool {} {} has no download for {platform}",
                    tool.name, tool.version
                )
            })?;
        let checksum = download.sha256.to_ascii_lowercase();
        let relative = PathBuf::from(&tool.name).join(format!(
            "{}-{}",
            tool.version,
            &checksum[..12.min(checksum.len())]
        ));
        let destination = root.join(&relative);
        if !destination.join(COMPLETE).exists() {
            let bytes = fetch(&download.url).await?;
            let found = hex(&Sha256::digest(&bytes));
            if found != checksum {
                return Err(format!(
                    "the download of {} {} has the checksum {found}, not {checksum}",
                    tool.name, tool.version
                ));
            }
            let url = download.url.clone();
            let name = tool.name.clone();
            let bin = download.bin.clone();
            let staging = root.join(format!(".{}-{}", tool.name, uuid::Uuid::new_v4()));
            let target = destination.clone();
            tokio::task::spawn_blocking(move || {
                unpack(&bytes, &url, &name, bin.as_deref(), &staging, &target)
            })
            .await
            .map_err(|error| error.to_string())??;
        }
        let bin_dir = match &download.bin {
            Some(bin) => Path::new(bin)
                .parent()
                .map_or_else(|| relative.clone(), |parent| relative.join(parent)),
            None => relative.clone(),
        };
        installed.push(Installed {
            name: tool.name.clone(),
            bin_dir,
        });
    }
    Ok(installed)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err(format!("{url} is not an https address"));
    }
    let response = reqwest::get(url)
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("cannot download {url}: {error}"))?;
    if response
        .content_length()
        .is_some_and(|length| length > MAX_DOWNLOAD)
    {
        return Err(format!("{url} is larger than {MAX_DOWNLOAD} bytes"));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("cannot download {url}: {error}"))?;
    if bytes.len() as u64 > MAX_DOWNLOAD {
        return Err(format!("{url} is larger than {MAX_DOWNLOAD} bytes"));
    }
    Ok(bytes.to_vec())
}

/// Writes a verified download to `staging`, then moves it to `target`.
fn unpack(
    bytes: &[u8],
    url: &str,
    name: &str,
    bin: Option<&str>,
    staging: &Path,
    target: &Path,
) -> Result<(), String> {
    let io = |error: std::io::Error| error.to_string();
    std::fs::create_dir_all(staging).map_err(io)?;
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let result = if path.ends_with(".tar.gz") || path.ends_with(".tgz") {
        let mut decoded = Vec::new();
        GzDecoder::new(bytes)
            .take(MAX_DOWNLOAD)
            .read_to_end(&mut decoded)
            .map_err(|error| format!("cannot unpack {name}: {error}"))?;
        untar(&decoded, staging)
    } else if path.ends_with(".zip") {
        Err(format!("{name}: zip archives are not supported; use a .tar.gz"))
    } else {
        let file = staging.join(bin.unwrap_or(name));
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::write(&file, bytes).map_err(io)?;
        make_executable(&file).map_err(io)
    };
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(staging);
        return Err(error);
    }
    std::fs::write(staging.join(COMPLETE), b"").map_err(io)?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    match std::fs::rename(staging, target) {
        Ok(()) => Ok(()),
        // Another run installed the same tool first: its copy is as good.
        Err(_) if target.join(COMPLETE).exists() => {
            let _ = std::fs::remove_dir_all(staging);
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(unix)]
fn make_executable(file: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_file: &Path) -> std::io::Result<()> {
    Ok(())
}

fn octal(field: &[u8]) -> Option<u64> {
    let text: String = field
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| *byte as char)
        .collect();
    u64::from_str_radix(text.trim(), 8).ok()
}

fn text(field: &[u8]) -> String {
    String::from_utf8_lossy(
        &field[..field.iter().position(|byte| *byte == 0).unwrap_or(field.len())],
    )
    .into_owned()
}

/// Whether an archive entry stays inside the directory it unpacks to.
fn safe(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// Unpacks a tar archive's files and directories into `destination`. Links
/// and special files are skipped.
pub fn untar(archive: &[u8], destination: &Path) -> Result<(), String> {
    let mut offset = 0;
    let mut long_name: Option<String> = None;
    while offset + 512 <= archive.len() {
        let header = &archive[offset..offset + 512];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let size = octal(&header[124..136]).ok_or("the archive has a damaged entry")? as usize;
        let kind = header[156];
        let mut name = text(&header[0..100]);
        let prefix = text(&header[345..500]);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let body_start = offset + 512;
        let body_end = body_start
            .checked_add(size)
            .filter(|end| *end <= archive.len())
            .ok_or("the archive is cut short")?;
        let body = &archive[body_start..body_end];
        offset = body_start + size.div_ceil(512) * 512;
        match kind {
            b'L' => {
                long_name = Some(text(body));
                continue;
            }
            b'x' | b'g' => continue,
            _ => {}
        }
        let name = long_name.take().unwrap_or(name);
        let name = name.trim_end_matches('/').to_owned();
        if name.is_empty() || name == "." {
            continue;
        }
        if !safe(&name) {
            return Err(format!("the archive has an unsafe path: {name}"));
        }
        let path = destination.join(&name);
        match kind {
            b'5' => std::fs::create_dir_all(&path).map_err(|error| error.to_string())?,
            b'0' | 0 => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                std::fs::write(&path, body).map_err(|error| error.to_string())?;
                if octal(&header[100..108]).is_some_and(|mode| mode & 0o111 != 0) {
                    make_executable(&path).map_err(|error| error.to_string())?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}
