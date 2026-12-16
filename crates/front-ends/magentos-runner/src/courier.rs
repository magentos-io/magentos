//! The courier: what the runner fetches or prepares for its sessions, once.
//!
//! Sessions of one runner often need the same thing at the same time: the
//! kit profile of a repository, the image of a pack. The courier answers the
//! first request and lets the others wait for it instead of repeating it.
//!
//! - A **profile** is policy, so it is only reused for a short while
//!   (`PROFILE_TTL`) and never served when the API cannot be asked.
//! - An **image** is identified by its reference, so one that Docker already
//!   has is never pulled again, and concurrent requests share one pull.
//!
//! Tools keep their own checksum-keyed cache (`tools.rs`). Skills are leased
//! to a task and are not cached: the API has no conditional fetch for them.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

use magentos_client::{ApiClient, ApiError};
use magentos_contracts::{ProfileRequest, ProfileResponse};
use sha2::{Digest, Sha256};
use tokio::{process::Command, sync::Mutex};

/// How long a kit profile is reused.
pub const PROFILE_TTL: Duration = Duration::from_secs(60);

type Flight = Arc<Mutex<()>>;

/// Shared by every session of a runner.
#[derive(Default)]
pub struct Courier {
    profiles: StdMutex<HashMap<String, (Instant, ProfileResponse)>>,
    flights: StdMutex<HashMap<String, Flight>>,
    ready_images: StdMutex<std::collections::HashSet<String>>,
}

impl Courier {
    fn flight(&self, key: &str) -> Flight {
        self.flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    /// The kit profile `request` asks for: a recent answer to the same
    /// request when there is one, else the API's, which concurrent callers of
    /// the same request share.
    pub async fn profile(
        &self,
        api: &ApiClient,
        request: &ProfileRequest,
    ) -> Result<ProfileResponse, ApiError> {
        let key = format!(
            "profile:{:x}",
            Sha256::digest(serde_json::to_vec(request).unwrap_or_default())
        );
        let fresh = |courier: &Self| {
            courier
                .profiles
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&key)
                .filter(|(at, _)| at.elapsed() < PROFILE_TTL)
                .map(|(_, response)| response.clone())
        };
        if let Some(response) = fresh(self) {
            return Ok(response);
        }
        let flight = self.flight(&key);
        let _turn = flight.lock().await;
        // Whoever held the turn may have fetched it.
        if let Some(response) = fresh(self) {
            return Ok(response);
        }
        let response = api.kit_profile(request).await?;
        self.profiles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, (Instant::now(), response.clone()));
        Ok(response)
    }

    /// Makes sure Docker has `image`: it is pulled when absent, once however
    /// many tasks ask at the same time.
    pub async fn ensure_image(&self, image: &str) -> Result<(), String> {
        let known = |courier: &Self| {
            courier
                .ready_images
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .contains(image)
        };
        if known(self) {
            return Ok(());
        }
        let flight = self.flight(&format!("image:{image}"));
        let _turn = flight.lock().await;
        if known(self) {
            return Ok(());
        }
        if !docker(&["image", "inspect", "--format", "{{.Id}}", image]).await {
            if !docker(&["pull", "--quiet", image]).await {
                return Err(format!(
                    "the image {image} is not on this host and cannot be pulled"
                ));
            }
        }
        self.ready_images
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(image.to_owned());
        Ok(())
    }
}

async fn docker(args: &[&str]) -> bool {
    Command::new("docker")
        .args(args)
        .output()
        .await
        .is_ok_and(|output| output.status.success())
}
