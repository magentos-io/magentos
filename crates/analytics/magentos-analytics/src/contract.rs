//! What an event must hold before it is applied: the namespace, the payload
//! its type's contract describes, and, for an old version of a type, the lift
//! to the current one.

use magentos_contracts::{
    ATTEMPT_CHECK_REPORTED, ATTEMPT_PHASE_REPORTED, ATTEMPT_PHASE_STARTED, ATTEMPT_USAGE_REPORTED,
    CheckReported, EventEnvelope, PhaseReported, PhaseStarted, PointsReported,
    TASK_CHANGE_PROPOSED, TASK_CLAIMED, TASK_COMPLETED, TASK_FAILED, TASK_LEASE_EXPIRED,
    TASK_LEASE_RENEWED, TASK_RELEASED, TASK_REQUEUED, TELEMETRY_POINTS_REPORTED, TaskChangeEnded,
    TaskChangeProposed, TaskClaimed, TaskLeaseExpired, TaskLeaseRenewed, TaskReleased,
    TaskRequeued, UsageReported,
};
use serde::de::DeserializeOwned;

/// Rewrites events of an old version of a type into the current one, so
/// projections only know the latest.
pub trait Upcaster: Send + Sync {
    /// The type it lifts, such as `io.magentos.task.claimed.v1`.
    fn from(&self) -> &'static str;
    /// The event as the next version.
    fn upcast(&self, event: EventEnvelope) -> EventEnvelope;
}

/// Lifts `event` through `upcasters` until none applies.
pub fn upcast(mut event: EventEnvelope, upcasters: &[Box<dyn Upcaster>]) -> EventEnvelope {
    while let Some(upcaster) = upcasters
        .iter()
        .find(|upcaster| upcaster.from() == event.event_type)
    {
        event = upcaster.upcast(event);
    }
    event
}

/// Whether runners report events of this type, which only the ingest route
/// may vouch for.
pub fn reported(event_type: &str) -> bool {
    matches!(
        event_type,
        ATTEMPT_PHASE_REPORTED
            | ATTEMPT_PHASE_STARTED
            | ATTEMPT_CHECK_REPORTED
            | ATTEMPT_USAGE_REPORTED
            | TELEMETRY_POINTS_REPORTED
    )
}

/// Brings payloads recorded before their contract was typed to its shape.
///
/// A requeue by a change ending used to carry no `requeued_by`; it is the
/// one with a `change_id`.
pub fn normalize(event: &mut EventEnvelope) {
    if event.event_type == TASK_REQUEUED
        && let Some(data) = event.data.as_object_mut()
        && !data.contains_key("requeued_by")
        && data.contains_key("change_id")
    {
        data.insert("requeued_by".to_owned(), "change".into());
    }
}

/// Checks `event` against its contract; returns why it is refused.
///
/// An event of a type without a typed contract is accepted as it is: its
/// projections read only what they need.
pub fn check(event: &EventEnvelope) -> Result<(), String> {
    if !event.event_type.starts_with("io.magentos.") {
        return Err(format!(
            "{} is outside the io.magentos namespace",
            event.event_type
        ));
    }
    let typed = match event.event_type.as_str() {
        TASK_CLAIMED => parse::<TaskClaimed>(event),
        TASK_LEASE_RENEWED => parse::<TaskLeaseRenewed>(event),
        TASK_RELEASED => parse::<TaskReleased>(event),
        TASK_LEASE_EXPIRED => parse::<TaskLeaseExpired>(event),
        TASK_CHANGE_PROPOSED => parse::<TaskChangeProposed>(event),
        TASK_COMPLETED | TASK_FAILED => parse::<TaskChangeEnded>(event),
        TASK_REQUEUED => parse::<TaskRequeued>(event),
        ATTEMPT_PHASE_REPORTED => parse::<PhaseReported>(event),
        ATTEMPT_PHASE_STARTED => parse::<PhaseStarted>(event),
        ATTEMPT_CHECK_REPORTED => parse::<CheckReported>(event),
        ATTEMPT_USAGE_REPORTED => parse::<UsageReported>(event),
        TELEMETRY_POINTS_REPORTED => parse::<PointsReported>(event),
        _ => Ok(()),
    };
    typed.map_err(|error| format!("the payload does not match {}: {error}", event.event_type))
}

fn parse<T: DeserializeOwned>(event: &EventEnvelope) -> Result<(), serde_json::Error> {
    serde_json::from_value::<T>(event.data.clone()).map(|_| ())
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn event(event_type: &str, data: serde_json::Value) -> EventEnvelope {
        EventEnvelope::new(1, event_type, "task", Uuid::new_v4(), 1, Utc::now(), data)
    }

    #[test]
    fn a_typed_event_must_match_its_contract() {
        assert!(check(&event(TASK_CLAIMED, json!({"task_id": "nope"}))).is_err());
        assert!(check(&event("io.magentos.thing.happened.v1", json!({"any": 1}))).is_ok());
        assert!(check(&event("com.example.x.v1", json!({}))).is_err());
    }

    #[test]
    fn a_requeue_recorded_before_the_contract_reads_as_one_by_a_change() {
        let mut old = event(
            TASK_REQUEUED,
            json!({
                "change_id": Uuid::new_v4(),
                "task_id": Uuid::new_v4(),
                "status": "ready",
                "reason": "checks failed",
            }),
        );
        assert!(check(&old).is_err());

        normalize(&mut old);

        assert_eq!(old.data["requeued_by"], "change");
        assert!(check(&old).is_ok());
    }
}
