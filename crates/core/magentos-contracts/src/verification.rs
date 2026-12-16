//! Verification settings: how many tests and reviews a change needs, chosen
//! per organisation, project, or repository.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{GuardrailScope, UserId};

/// The sizes a scope chooses. A lower scope may only tighten what it inherits.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VerificationSettings {
    /// Agent reviewers to ask for.
    pub agent_reviewers: u8,
    /// Approving reviews needed, agents and operators together.
    pub quorum: u8,
    /// Of those, how many must come from operators.
    pub human_approvals: u8,
    /// Whether a passing test is needed.
    pub tests: bool,
    /// Whether the test must run in a container.
    pub container_required: bool,
}

impl Default for VerificationSettings {
    /// One operator approval and no tests, as a repository always behaved.
    fn default() -> Self {
        Self {
            agent_reviewers: 0,
            quorum: 1,
            human_approvals: 1,
            tests: false,
            container_required: false,
        }
    }
}

/// A scope's verification settings as the API reports them.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct VerificationSettingsResponse {
    /// What the settings belong to.
    pub scope: GuardrailScope,
    /// The organisation, project, or repository.
    pub scope_id: Uuid,
    /// The version, from 1; 0 for a scope that never set any.
    pub version: i32,
    /// The settings.
    pub settings: VerificationSettings,
    /// Who defined them, when a user did.
    pub defined_by: Option<UserId>,
    /// When; absent for a scope that never set any.
    pub defined_at: Option<DateTime<Utc>>,
}

/// The settings in force for a scope after every inherited scope is applied.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct EffectiveVerificationResponse {
    /// The settings that apply.
    pub settings: VerificationSettings,
    /// The scopes that set some, widest first.
    pub from: Vec<VerificationSettingsResponse>,
}
