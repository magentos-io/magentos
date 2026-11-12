//! OAuth connections started from a console: which client begins the flow, and
//! the device flow for a terminal that cannot receive a browser redirect.

use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::{ConnectionOwner, ConnectionProvider, ConnectionResponse};

/// Which client begins a browser authorization.
///
/// Each client has its own redirect URI (and may have its own app, for a
/// provider whose apps accept a single callback), and the code exchange must
/// repeat the one that started the flow.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum OAuthClient {
    /// The command line: a one-time listener on `127.0.0.1` receives the redirect.
    #[default]
    Cli,
    /// The web console: a page of the API's own origin receives the redirect.
    Web,
}

impl OAuthClient {
    /// The value stored with a pending authorization.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Web => "web",
        }
    }

    /// Reads the stored value back.
    pub fn from_stored(value: &str) -> Option<Self> {
        match value {
            "cli" => Some(Self::Cli),
            "web" => Some(Self::Web),
            _ => None,
        }
    }
}

/// Request to begin a device authorization.
#[derive(Debug, Deserialize, Serialize)]
pub struct StartDeviceAuthorizationRequest {
    /// Principal that will own the resulting connection.
    pub owner: ConnectionOwner,
    /// Registered provider that handles the flow.
    pub provider: ConnectionProvider,
    /// Human-readable connection name.
    pub name: String,
    /// Provider-specific, non-secret connection settings; none when absent.
    #[serde(default = "empty_settings")]
    pub provider_config: serde_json::Value,
}

fn empty_settings() -> serde_json::Value {
    serde_json::json!({})
}

/// What the operator must do at the provider, and how to ask whether they did.
#[derive(Debug, Deserialize, Serialize)]
pub struct DeviceAuthorizationResponse {
    /// Handle to poll with. The provider's own device code never leaves the API.
    pub id: Uuid,
    /// Short code the operator types at `verification_uri`.
    pub user_code: String,
    /// Page, on any device, where the operator enters the code.
    pub verification_uri: Url,
    /// Seconds until the code stops working.
    pub expires_in: u32,
    /// Seconds to wait between polls.
    pub interval: u32,
}

/// Request to ask whether the operator has agreed.
#[derive(Debug, Deserialize, Serialize)]
pub struct PollDeviceAuthorizationRequest {
    /// The `id` of the [`DeviceAuthorizationResponse`].
    pub id: Uuid,
}

/// Where a device authorization stands.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DevicePollStatus {
    /// The operator has not agreed yet; poll again after `interval`.
    Pending,
    /// The poll came too early; the new `interval` is longer.
    SlowDown,
    /// The operator agreed and the connection exists.
    Completed,
}

/// The answer to one poll.
#[derive(Debug, Deserialize, Serialize)]
pub struct DeviceAuthorizationPollResponse {
    /// Where the authorization stands.
    pub status: DevicePollStatus,
    /// Seconds to wait before the next poll.
    pub interval: u32,
    /// The connection that was created; present only when `status` is
    /// `completed`. It carries no credential.
    pub connection: Option<ConnectionResponse>,
}
