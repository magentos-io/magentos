//! Who a token belongs to and what it may do, for clients that adapt to it.

use serde::{Deserialize, Serialize};

use crate::Principal;

/// Operations a caller may be offered, named in the `io.magentos` namespace.
///
/// Clients show an operation only when `GET /v1/me` lists it, so a client
/// newer than the API hides what the API does not offer yet.
pub mod capability {
    /// Read tasks and their leases.
    pub const TASK_READ: &str = "io.magentos.task.read";
    /// Create tasks.
    pub const TASK_CREATE: &str = "io.magentos.task.create";
    /// Delete tasks.
    pub const TASK_DELETE: &str = "io.magentos.task.delete";
    /// Claim and renew task leases.
    pub const TASK_LEASE: &str = "io.magentos.task.lease";
    /// Release a lease the caller holds.
    pub const TASK_RELEASE_OWN: &str = "io.magentos.task.release_own";
    /// Release any holder's lease.
    pub const TASK_RELEASE_ANY: &str = "io.magentos.task.release_any";
    /// Read proposed changes.
    pub const CHANGE_READ: &str = "io.magentos.change.read";
    /// Browse a repository's directories and files on its Git host.
    pub const CODE_READ: &str = "io.magentos.code.read";
    /// Propose a change for a leased task.
    pub const CHANGE_PROPOSE: &str = "io.magentos.change.propose";
    /// Approve or reject a change, and set a repository's integration policy.
    pub const CHANGE_REVIEW: &str = "io.magentos.change.review";
    /// Set and remove tags.
    pub const TAG_WRITE: &str = "io.magentos.tag.write";
    /// Register and disable agents, and issue and revoke their tokens.
    pub const AGENT_MANAGE: &str = "io.magentos.agent.manage";
    /// Read the change log and follow its stream, and the reports made from it.
    pub const LOG_READ: &str = "io.magentos.log.read";
    /// Watch attempts: their output and activity. A user who does not
    /// administer the deployment sees only the projects they own.
    pub const ATTEMPT_WATCH: &str = "io.magentos.attempt.watch";
    /// Act on attempts and agents: drain, resume, and send messages. A user
    /// who does not administer the deployment only in the projects they own.
    pub const ATTEMPT_STEER: &str = "io.magentos.attempt.steer";
    /// Read the whole event history, to rebuild what the bus no longer retains.
    pub const EVENTS_EXPORT: &str = "io.magentos.events.export";
    /// Query the analytics service's metrics and estimates.
    pub const ANALYTICS_READ: &str = "io.magentos.analytics.read";
    /// Define metrics, alerts, and prices in the analytics service.
    pub const ANALYTICS_DEFINE: &str = "io.magentos.analytics.define";
    /// Report facts about oneself to the analytics service, such as a runner's
    /// timings.
    pub const ANALYTICS_INGEST: &str = "io.magentos.analytics.ingest";
    /// Export the analytics service's facts.
    pub const ANALYTICS_EXPORT: &str = "io.magentos.analytics.export";
    /// Send a failed or blocked task back to the queue with more attempts.
    pub const TASK_REQUEUE: &str = "io.magentos.task.requeue";
    /// List the deliveries the worker gave up on, and send them back.
    pub const DELIVERY_MANAGE: &str = "io.magentos.delivery.manage";
    /// Create, rename, edit, move, and delete organisations, users, groups,
    /// projects, repositories, and connections.
    pub const CATALOG_MANAGE: &str = "io.magentos.catalog.manage";
    /// Open a terminal in the web shell, where the command line runs under the
    /// caller's token. Listed only when the API is built with its `shell`
    /// feature and `MAGENTOS_SHELL_ENABLED` turns it on.
    pub const SHELL_USE: &str = "io.magentos.shell.use";
    /// List, set, and delete the secrets of organisations, users, and
    /// projects. Listed only when the API has a secret store.
    pub const SECRET_MANAGE: &str = "io.magentos.secret.manage";
    /// Grant and revoke capabilities, and answer agents' requests.
    pub const ACCESS_MANAGE: &str = "io.magentos.access.manage";
    /// Ask for a capability or kit the agent lacks.
    pub const ACCESS_REQUEST: &str = "io.magentos.access.request";
    /// Run the commands of the kit's presets in a sandbox.
    pub const EXEC_RUN: &str = "io.magentos.exec.run";
    /// Run any command, not only the presets, still in a sandbox.
    pub const EXEC_ANY: &str = "io.magentos.exec.any";
    /// Reach the network from a sandbox, only to the granted hosts.
    pub const EXEC_NETWORK: &str = "io.magentos.exec.network";
    /// Enable an existing kit at a scope.
    pub const KIT_ENABLE: &str = "io.magentos.kit.enable";
    /// Define, change, and remove kits and their images.
    pub const KIT_MANAGE: &str = "io.magentos.kit.manage";
    /// Build a kit's image.
    pub const KIT_IMAGE_BUILD: &str = "io.magentos.kit.image.build";
    /// Define language packs.
    pub const PACK_DEFINE: &str = "io.magentos.kit.pack.define";
    /// Edit the registry of tools kits may install.
    pub const TOOL_REGISTRY_MANAGE: &str = "io.magentos.tool.registry.manage";
    /// Switch agent requests on and off at a scope.
    pub const DELEGATION_MANAGE: &str = "io.magentos.delegation.manage";
    /// Read the secrets of a task whose lease the caller holds. Listed only
    /// when the API has a secret store.
    pub const TASK_SECRETS: &str = "io.magentos.task.secrets";
}

/// `GET /v1/me`: the caller as authentication established it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MeResponse {
    /// The operator, with the user it acts as, or the agent and its project.
    pub principal: Principal,
    /// Version of the API server, such as `1.7.0`.
    pub server_version: String,
    /// The operations this caller may run, from [`capability`].
    pub capabilities: Vec<String>,
}
