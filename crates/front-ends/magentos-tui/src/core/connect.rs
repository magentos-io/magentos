//! Connecting a provider account from the console: an OAuth authorization
//! the operator completes at the provider, by device code or in the browser.
//!
//! Neither flow is an [`magentos_ops::Operation`]: starting and polling a
//! device authorization change nothing the operator cannot drop, and the
//! browser flow's completion takes no idempotency key because its state is
//! single use. The core decides when to poll, on the clock; the runtime only
//! performs the calls.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{ConnectionOwner, DeviceAuthorizationResponse};
use url::Url;
use uuid::Uuid;

use super::catalog::{Catalog, Node};

/// The provider the console connects.
pub const PROVIDER: &str = "github";
/// How long the browser flow waits for the provider's redirect.
pub const BROWSER_WAIT_SECONDS: i64 = 300;

/// How the operator authorizes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    /// Type a short code on the provider's page, on any device.
    Device,
    /// Agree in a browser on this machine, which redirects to localhost.
    Browser,
}

/// One authorization in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct Authorization {
    pub method: Method,
    pub owner: ConnectionOwner,
    pub name: String,
    pub stage: Stage,
}

/// Where an authorization stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Asking the API to begin.
    Starting,
    /// Waiting for the operator to type `user_code` at `verification_uri`.
    Device {
        id: Uuid,
        user_code: String,
        verification_uri: Url,
        expires_at: DateTime<Utc>,
        /// Seconds between polls, as the API last said.
        interval: u32,
        next_poll_at: DateTime<Utc>,
        /// Whether a poll is in flight.
        polling: bool,
    },
    /// Waiting for the browser to come back to the console.
    Browser {
        authorization_url: Url,
        expires_at: DateTime<Utc>,
    },
    /// It stopped; `r` starts again.
    Failed(String),
}

impl Authorization {
    /// An authorization about to begin.
    pub fn new(method: Method, owner: ConnectionOwner, name: String) -> Self {
        Self {
            method,
            owner,
            name,
            stage: Stage::Starting,
        }
    }

    /// Waits for the operator at the provider, as the API answered at `now`.
    pub fn device_started(&mut self, device: DeviceAuthorizationResponse, now: DateTime<Utc>) {
        self.stage = Stage::Device {
            id: device.id,
            user_code: device.user_code,
            verification_uri: device.verification_uri,
            expires_at: now + Duration::seconds(device.expires_in.into()),
            interval: device.interval,
            next_poll_at: now + Duration::seconds(device.interval.max(1).into()),
            polling: false,
        };
    }

    /// The device authorization to poll at `now`, if one is due; marks it
    /// polled. Fails it once its code expired.
    pub fn due(&mut self, now: DateTime<Utc>) -> Option<Uuid> {
        let Stage::Device {
            id,
            expires_at,
            next_poll_at,
            polling,
            ..
        } = &mut self.stage
        else {
            return None;
        };
        if *expires_at <= now {
            self.stage = Stage::Failed(format!(
                "the code expired before {PROVIDER} was authorized; r starts again"
            ));
            return None;
        }
        if *polling || *next_poll_at > now {
            return None;
        }
        *polling = true;
        Some(*id)
    }

    /// Schedules the next poll after an answer that was not the last one,
    /// at the interval it named, or the same one when it named none.
    pub fn polled(&mut self, interval: Option<u32>, now: DateTime<Utc>) {
        if let Stage::Device {
            interval: current,
            next_poll_at,
            polling,
            ..
        } = &mut self.stage
        {
            *current = interval.unwrap_or(*current);
            *next_poll_at = now + Duration::seconds((*current).max(1).into());
            *polling = false;
        }
    }

    /// The device authorization this is waiting for, if any.
    pub fn device_id(&self) -> Option<Uuid> {
        match self.stage {
            Stage::Device { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The page the operator opens: the code page or the provider's consent.
    pub fn url(&self) -> Option<&Url> {
        match &self.stage {
            Stage::Device {
                verification_uri, ..
            } => Some(verification_uri),
            Stage::Browser {
                authorization_url, ..
            } => Some(authorization_url),
            Stage::Starting | Stage::Failed(_) => None,
        }
    }

    /// What `y` copies: the device code, or the browser URL.
    pub fn copyable(&self) -> Option<String> {
        match &self.stage {
            Stage::Device { user_code, .. } => Some(user_code.clone()),
            Stage::Browser {
                authorization_url, ..
            } => Some(authorization_url.to_string()),
            Stage::Starting | Stage::Failed(_) => None,
        }
    }
}

/// The owner a catalog row stands for: itself for an organisation, user, or
/// project, else what owns it.
pub fn owner_of(node: Node, catalog: &Catalog) -> Option<ConnectionOwner> {
    Some(match node {
        Node::Organization(id) => ConnectionOwner::Organization(id),
        Node::User(id) => ConnectionOwner::User(id),
        Node::Project(id) | Node::Agents(id) => ConnectionOwner::Project(id),
        Node::Group(id) => ConnectionOwner::Organization(catalog.group(id)?.organization_id),
        Node::Repository(id) => ConnectionOwner::Project(catalog.repository(id)?.project_id),
        Node::Connection(id) => catalog.connection(id)?.owner.clone(),
    })
}

/// The row an owner is shown as.
pub fn node_of(owner: &ConnectionOwner) -> Node {
    match owner {
        ConnectionOwner::Organization(id) => Node::Organization(*id),
        ConnectionOwner::User(id) => Node::User(*id),
        ConnectionOwner::Project(id) => Node::Project(*id),
    }
}

/// What the connect prompt's `text` asks for: a name, then optionally
/// `in <owner>`, where the owner is named like a move's destination, with
/// `org`, `user`, or `project` to tell them apart.
pub fn parse(
    text: &str,
    owner: Option<Node>,
    catalog: &Catalog,
) -> Result<(String, ConnectionOwner), String> {
    let (name, wanted) = match text.split_once(" in ") {
        Some((name, wanted)) => (name.trim(), Some(wanted.trim())),
        None => (text.trim(), None),
    };
    magentos_contracts::validate_name(name).map_err(|error| error.to_string())?;
    let owner = match wanted {
        Some(wanted) => catalog.owner(wanted)?,
        None => owner
            .and_then(|node| owner_of(node, catalog))
            .ok_or("say whose it is: <name> in <organisation, user, or project>")?,
    };
    Ok((name.to_owned(), owner))
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};
    use magentos_contracts::{ConnectionOwner, DeviceAuthorizationResponse};
    use uuid::Uuid;

    use super::{Authorization, Method, Stage, parse};
    use crate::core::{catalog::Node, fixtures::catalog};

    fn device(interval: u32) -> DeviceAuthorizationResponse {
        DeviceAuthorizationResponse {
            id: Uuid::from_u128(9),
            user_code: "WDJB-MJHT".to_owned(),
            verification_uri: "https://github.com/login/device".parse().unwrap(),
            expires_in: 900,
            interval,
        }
    }

    #[test]
    fn polls_wait_for_the_interval_and_for_the_last_answer() {
        let now = Utc.with_ymd_and_hms(2026, 11, 16, 9, 0, 0).unwrap();
        let owner = ConnectionOwner::Organization(catalog().organizations[0].id);
        let mut authorization = Authorization::new(Method::Device, owner, "github".to_owned());
        authorization.device_started(device(5), now);

        assert_eq!(authorization.due(now + Duration::seconds(4)), None);
        assert_eq!(
            authorization.due(now + Duration::seconds(5)),
            Some(Uuid::from_u128(9))
        );
        // One poll at a time.
        assert_eq!(authorization.due(now + Duration::seconds(6)), None);

        authorization.polled(Some(10), now + Duration::seconds(6));
        assert_eq!(authorization.due(now + Duration::seconds(15)), None);
        assert!(authorization.due(now + Duration::seconds(16)).is_some());
    }

    #[test]
    fn an_expired_code_fails_instead_of_polling() {
        let now = Utc.with_ymd_and_hms(2026, 11, 16, 9, 0, 0).unwrap();
        let owner = ConnectionOwner::Organization(catalog().organizations[0].id);
        let mut authorization = Authorization::new(Method::Device, owner, "github".to_owned());
        authorization.device_started(device(5), now);

        assert_eq!(authorization.due(now + Duration::seconds(900)), None);
        assert!(matches!(authorization.stage, Stage::Failed(_)));
    }

    #[test]
    fn the_owner_is_the_selected_row_or_the_one_named() {
        let catalog = catalog();
        let acme = catalog.organizations[0].id;
        let app = catalog.projects[0].id;
        let web = catalog.repositories[0].id;

        assert_eq!(
            parse("github", Some(Node::Repository(web)), &catalog),
            Ok(("github".to_owned(), ConnectionOwner::Project(app)))
        );
        assert_eq!(
            parse("gh in org acme", None, &catalog),
            Ok(("gh".to_owned(), ConnectionOwner::Organization(acme)))
        );
        assert_eq!(
            parse("gh in user alice", Some(Node::Project(app)), &catalog),
            Ok(("gh".to_owned(), ConnectionOwner::User(catalog.users[0].id)))
        );
        assert!(parse("github", None, &catalog).is_err());
        assert!(parse("  in acme", None, &catalog).is_err());
    }
}
