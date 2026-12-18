//! The parcel: everything a task's agent receives under its lease, in one
//! answer made of typed parts (ADR 0018). A new deliverable is a new part,
//! not a new route.

use serde::{Deserialize, Serialize};

use crate::{EnvironmentName, TaskSecret, TaskSkill, TaskVariable};

/// A part of the parcel.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ParcelPartName {
    /// The environment the task runs with, and its variables.
    Environment,
    /// The task's secrets with their values.
    Secrets,
    /// The approved skills, with their text.
    Skills,
}

/// How a part may be kept by the runner.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ParcelCache {
    /// Held in memory for the attempt and never written to disk.
    Never,
    /// May be kept encrypted and revalidated against the server.
    Revalidate,
}

/// Whether a part arrived.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum ParcelPartStatus {
    /// Delivered, possibly empty.
    Ok,
    /// The deployment does not provide it, such as secrets without a vault.
    Disabled,
    /// It could not be assembled; `message` says why.
    Failed,
    /// Held back on purpose, such as secrets for a host nobody trusts;
    /// `message` says why.
    Withheld,
}

/// What the parcel says about one of its parts.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ParcelPart {
    /// Which part.
    pub name: ParcelPartName,
    /// Whether the task cannot proceed without it: a runner releases the task
    /// when a needed part is not `ok`, and only warns for the others.
    pub needed: bool,
    /// How the runner may keep it.
    pub cache: ParcelCache,
    /// Whether it arrived.
    pub status: ParcelPartStatus,
    /// Why it did not, for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The secrets of a parcel, in the clear or sealed to the runner's key.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ParcelSecrets {
    /// The runner gave no key: the values travel as TLS carries them.
    Plain {
        /// The secrets, by name.
        secrets: Vec<TaskSecret>,
    },
    /// Sealed to the public key the runner gave (ADR 0019). Opening it takes
    /// the private key, which never leaves the runner.
    Sealed {
        /// The server's one-use public key, 64 hexadecimal characters.
        ephemeral_public: String,
        /// The sealed list of secrets, hexadecimal.
        envelope: String,
    },
}

/// `GET /v1/tasks/{task_id}/parcel?lease_epoch=&recipient=`: what the agent
/// holding the task's lease receives. `recipient` is the runner's one-attempt
/// public key (64 hexadecimal characters); with it the secrets come sealed.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TaskParcelResponse {
    /// The environment the task runs with, if it has one and it exists.
    #[serde(default)]
    pub environment: Option<EnvironmentName>,
    /// Its variables, by name.
    pub variables: Vec<TaskVariable>,
    /// Its secrets.
    pub secrets: ParcelSecrets,
    /// Its approved skills, by name.
    pub skills: Vec<TaskSkill>,
    /// What each part is and whether it arrived.
    pub parts: Vec<ParcelPart>,
}

/// Query of the parcel route.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TaskParcelQuery {
    /// The epoch of the lease the caller holds.
    pub lease_epoch: i64,
    /// The runner's public key for this attempt, to seal the secrets to.
    #[serde(default)]
    pub recipient: Option<String>,
    /// The host's signature over [`recipient_message`], 128 hexadecimal
    /// characters. A trusted host's signature is what lets the server seal
    /// secrets to `recipient` (ADR 0019).
    #[serde(default)]
    pub signature: Option<String>,
}

/// What a host signs to certify the key it asks the server to seal to: the
/// task and lease it is for, so the signature opens nothing elsewhere.
pub fn recipient_message(task_id: crate::TaskId, lease_epoch: i64, recipient: &str) -> Vec<u8> {
    format!(
        "magentos parcel recipient v1\n{}\n{lease_epoch}\n{recipient}",
        task_id.0
    )
    .into_bytes()
}

/// Decodes a 64-byte signature written as 128 hexadecimal characters.
pub fn parse_signature(hex: &str) -> Option<[u8; 64]> {
    decode_hex(hex)?.try_into().ok()
}

/// Decodes hexadecimal text, or `None` when it is not an even run of hex digits.
pub fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.is_ascii() || !hex.len().is_multiple_of(2) {
        return None;
    }
    hex.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// Decodes a 32-byte public key written as 64 hexadecimal characters.
pub fn parse_recipient(hex: &str) -> Option<[u8; 32]> {
    decode_hex(hex)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipient_is_64_hex_characters() {
        let key = "ab".repeat(32);
        assert_eq!(parse_recipient(&key), Some([0xab; 32]));
        assert_eq!(parse_recipient(&key[..62]), None);
        assert_eq!(parse_recipient(&"zz".repeat(32)), None);
        assert_eq!(parse_recipient(""), None);
        // Multi-byte characters must not panic the slicing.
        assert_eq!(parse_recipient(&"é".repeat(32)), None);
    }

    #[test]
    fn secrets_say_how_they_travel() {
        let plain = serde_json::to_value(ParcelSecrets::Plain { secrets: vec![] }).unwrap();
        assert_eq!(plain["mode"], "plain");
        let sealed = serde_json::to_value(ParcelSecrets::Sealed {
            ephemeral_public: "00".repeat(32),
            envelope: "ff".into(),
        })
        .unwrap();
        assert_eq!(sealed["mode"], "sealed");
    }
}
