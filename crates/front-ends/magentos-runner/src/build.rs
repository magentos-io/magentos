//! Building a kit's image, when this agent may.
//!
//! The control plane renders the Dockerfile and keeps its hash. An agent that
//! holds `io.magentos.kit.image.build` claims a build, checks that the
//! Dockerfile it was given has that hash, builds it with Docker, and reports
//! the hash of what it built, the image's reference, and its digest. The
//! runner cannot choose what to build and cannot mark a build as accepted:
//! the control plane compares the hash again and decides.
//!
//! The build runs `docker build` on the host with no Magentos credential in
//! its environment, from a directory that holds only the Dockerfile.

use std::path::Path;

use magentos_client::{ApiClient, idempotency_key};
use magentos_contracts::{KitImage, ReportImageBuild};
use sha2::{Digest, Sha256};
use tokio::process::Command;

/// The end of the output a report keeps, in bytes.
const LOG_TAIL: usize = 4000;

/// What a build did.
#[derive(Debug, Eq, PartialEq)]
pub struct Built {
    /// The image build that was claimed.
    pub image: KitImage,
    /// Whether the control plane accepted it.
    pub verified: bool,
    /// Why not, or the end of the output.
    pub note: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn docker(arguments: &[&str], directory: &Path) -> Result<String, String> {
    let output = Command::new("docker")
        .args(arguments)
        .current_dir(directory)
        // The build gets no credential of the runner's.
        .env_remove("MAGENTOS_TOKEN")
        .env_remove("MAGENTOS_API_URL")
        .output()
        .await
        .map_err(|error| format!("cannot run docker: {error}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if output.status.success() {
        Ok(text)
    } else {
        Err(text)
    }
}

fn tail(text: &str) -> String {
    let start = text.len().saturating_sub(LOG_TAIL);
    let start = (start..text.len())
        .find(|index| text.is_char_boundary(*index))
        .unwrap_or(text.len());
    text[start..].to_owned()
}

/// Claims the next build of this agent's project and builds it, pushing the
/// image to `registry` when one is given. `None` when nothing waits.
pub async fn build_next(
    api: &ApiClient,
    registry: Option<&str>,
    work: &Path,
) -> Result<Option<Built>, String> {
    let claimed = api
        .claim_kit_image(&idempotency_key(None, "build-claim"))
        .await
        .map_err(|error| format!("cannot claim a build: {error}"))?;
    let Some(image) = claimed else {
        return Ok(None);
    };
    let context = work.join(image.id.to_string());
    tokio::fs::create_dir_all(&context)
        .await
        .map_err(|error| format!("cannot create the build directory: {error}"))?;
    let outcome = build(&image, registry, &context).await;
    let _ = tokio::fs::remove_dir_all(&context).await;
    let report = match &outcome {
        Ok((image_ref, digest, log)) => ReportImageBuild {
            ok: true,
            dockerfile_sha256: hex(&Sha256::digest(image.dockerfile.as_bytes())),
            image_ref: Some(image_ref.clone()),
            digest: Some(digest.clone()),
            log: tail(log),
        },
        Err(log) => ReportImageBuild {
            ok: false,
            dockerfile_sha256: hex(&Sha256::digest(image.dockerfile.as_bytes())),
            image_ref: None,
            digest: None,
            log: tail(log),
        },
    };
    let reported = api
        .report_kit_image(image.id, &report, &idempotency_key(None, "build-report"))
        .await
        .map_err(|error| format!("cannot report the build: {error}"))?;
    Ok(Some(Built {
        verified: reported.status == magentos_contracts::ImageStatus::Verified,
        note: reported.reason.clone().unwrap_or(report.log),
        image: reported,
    }))
}

/// Builds `image`'s Dockerfile; the reference, digest, and output on success.
async fn build(
    image: &KitImage,
    registry: Option<&str>,
    context: &Path,
) -> Result<(String, String, String), String> {
    let found = hex(&Sha256::digest(image.dockerfile.as_bytes()));
    if found != image.dockerfile_sha256 {
        return Err(format!(
            "the Dockerfile has the hash {found}, not the {} the control plane rendered",
            image.dockerfile_sha256
        ));
    }
    tokio::fs::write(context.join("Dockerfile"), &image.dockerfile)
        .await
        .map_err(|error| format!("cannot write the Dockerfile: {error}"))?;
    let slug: String = image
        .pack_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let name = match registry {
        Some(registry) => format!("{}/{slug}", registry.trim_end_matches('/')),
        None => format!("magentos-kit/{slug}"),
    };
    let tag = format!("{name}:{}", &image.dockerfile_sha256[..12]);
    let mut log = docker(&["build", "--pull", "--tag", &tag, "."], context).await?;
    if registry.is_some() {
        log.push_str(&docker(&["push", &tag], context).await?);
        let pushed = docker(
            &[
                "image",
                "inspect",
                "--format",
                "{{index .RepoDigests 0}}",
                &tag,
            ],
            context,
        )
        .await?;
        let pushed = pushed.trim();
        let digest = pushed
            .rsplit_once('@')
            .map(|(_, digest)| digest.to_owned())
            .ok_or_else(|| format!("docker gave no repository digest for {tag}"))?;
        return Ok((pushed.to_owned(), digest, log));
    }
    let id = docker(&["image", "inspect", "--format", "{{.Id}}", &tag], context).await?;
    Ok((tag, id.trim().to_owned(), log))
}
