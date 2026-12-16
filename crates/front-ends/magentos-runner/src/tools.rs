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
        Err(format!(
            "{name}: zip archives are not supported; use a .tar.gz"
        ))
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
        &field[..field
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(field.len())],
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-file tar archive, written by hand: a 512-byte header, the body
    /// padded to 512, and the end marker.
    fn tar(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut archive = Vec::new();
        for (name, body, mode) in entries {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[100..107].copy_from_slice(format!("{mode:07o}").as_bytes());
            header[124..135].copy_from_slice(format!("{:011o}", body.len()).as_bytes());
            header[156] = b'0';
            archive.extend_from_slice(&header);
            archive.extend_from_slice(body);
            archive.resize(archive.len().div_ceil(512) * 512, 0);
        }
        archive.extend_from_slice(&[0u8; 1024]);
        archive
    }

    fn scratch() -> PathBuf {
        let path = std::env::temp_dir().join(format!("magentos-tools-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn an_archive_is_unpacked_with_its_modes() {
        let destination = scratch();
        let archive = tar(&[
            ("tool/bin/run", b"#!/bin/sh\n", 0o755),
            ("tool/README", b"hi", 0o644),
        ]);

        untar(&archive, &destination).unwrap();

        assert_eq!(
            std::fs::read(destination.join("tool/README")).unwrap(),
            b"hi"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(destination.join("tool/bin/run"))
                .unwrap()
                .permissions()
                .mode();
            assert_ne!(mode & 0o111, 0, "the program is executable");
            let mode = std::fs::metadata(destination.join("tool/README"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0);
        }
    }

    #[test]
    fn an_archive_entry_that_climbs_out_or_is_absolute_is_refused() {
        let destination = scratch();

        assert!(
            untar(&tar(&[("../escape", b"x", 0o644)]), &destination)
                .unwrap_err()
                .contains("unsafe")
        );
        assert!(
            untar(&tar(&[("/etc/escape", b"x", 0o644)]), &destination)
                .unwrap_err()
                .contains("unsafe")
        );
        assert!(untar(&tar(&[("a/../../escape", b"x", 0o644)]), &destination).is_err());
        assert!(!destination.parent().unwrap().join("escape").exists());
    }

    #[test]
    fn a_cut_archive_is_an_error_and_not_a_panic() {
        let destination = scratch();
        let mut archive = tar(&[("a", &[7u8; 2000], 0o644)]);
        archive.truncate(700);

        assert!(
            untar(&archive, &destination)
                .unwrap_err()
                .contains("cut short")
        );
    }

    #[test]
    fn a_raw_binary_is_written_executable_and_marked_complete() {
        let root = scratch();
        let target = root.join("zig/0.13.0-abc");
        let staging = root.join(".staging");

        unpack(
            b"binary",
            "https://example.com/zig",
            "zig",
            None,
            &staging,
            &target,
        )
        .unwrap();

        assert_eq!(std::fs::read(target.join("zig")).unwrap(), b"binary");
        assert!(target.join(COMPLETE).exists());
        assert!(!staging.exists(), "the staging directory was moved");
    }

    #[test]
    fn zip_archives_are_refused_with_a_reason() {
        let root = scratch();

        let error = unpack(
            b"PK",
            "https://example.com/tool.zip",
            "tool",
            None,
            &root.join(".s"),
            &root.join("t"),
        )
        .unwrap_err();

        assert!(error.contains("zip"), "{error}");
        assert!(!root.join("t").exists());
    }

    #[test]
    fn the_platform_names_follow_the_registry() {
        assert!(platform(true).starts_with("linux-"));
        assert!(["x86_64", "aarch64"].contains(&platform(false).split('-').nth(1).unwrap()));
        assert_eq!(hex(&[0, 255, 16]), "00ff10");
    }

    #[tokio::test]
    async fn a_tool_with_no_download_for_the_platform_is_an_error() {
        let spec = ToolSpec {
            name: "zig".to_owned(),
            version: "1".to_owned(),
            downloads: Vec::new(),
        };

        let error = install(&scratch(), &[spec], "linux-x86_64")
            .await
            .unwrap_err();

        assert!(error.contains("no download for linux-x86_64"), "{error}");
    }

    #[tokio::test]
    async fn an_installed_tool_is_found_again_without_downloading() {
        let root = scratch();
        let sum = "c".repeat(64);
        let installed = root.join("zig").join(format!("1-{}", &sum[..12]));
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join(COMPLETE), b"").unwrap();
        let spec = ToolSpec {
            name: "zig".to_owned(),
            version: "1".to_owned(),
            downloads: vec![magentos_contracts::ToolDownload {
                platform: "linux-x86_64".to_owned(),
                // Nothing listens here: the cache must answer.
                url: "https://127.0.0.1:9/zig".to_owned(),
                sha256: sum,
                bin: Some("bin/zig".to_owned()),
            }],
        };

        let found = install(&root, &[spec], "linux-x86_64").await.unwrap();

        assert_eq!(
            found[0].bin_dir,
            Path::new("zig")
                .join(installed.file_name().unwrap())
                .join("bin")
        );
    }
}
