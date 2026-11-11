//! The operator stepping in: requeuing tasks, sending dead letters back, and
//! the report of how often that was needed.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Mrn, ValidationError};

/// Most attempts one requeue may add.
pub const MAX_EXTRA_ATTEMPTS: u32 = 10;
/// Longest period a report covers, in days.
pub const MAX_REPORT_DAYS: u32 = 90;
/// Period a report covers when the caller names none, in days.
pub const DEFAULT_REPORT_DAYS: u32 = 14;

/// Request for sending a failed or blocked task back to the queue.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct RequeueTaskRequest {
    /// Claims the task gets from now on, 1 to 10: its attempt budget becomes
    /// the attempts it used plus these.
    pub extra_attempts: u32,
}

/// Verifies a requeue request.
pub fn validate_requeue_task(request: &RequeueTaskRequest) -> Result<(), ValidationError> {
    if (1..=MAX_EXTRA_ATTEMPTS).contains(&request.extra_attempts) {
        Ok(())
    } else {
        Err(ValidationError::InvalidExtraAttempts)
    }
}

/// `GET /v1/reports/interventions` query.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InterventionReportQuery {
    /// Days covered, ending today, 1 to 90; 14 by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
}

/// Verifies a report query and returns the days it covers.
pub fn report_days(query: &InterventionReportQuery) -> Result<u32, ValidationError> {
    match query.days {
        None => Ok(DEFAULT_REPORT_DAYS),
        Some(days) if (1..=MAX_REPORT_DAYS).contains(&days) => Ok(days),
        Some(_) => Err(ValidationError::InvalidReportDays),
    }
}

/// One day of the report, in UTC.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InterventionDay {
    pub date: NaiveDate,
    /// Times the operator stepped in.
    pub interventions: u32,
    /// Changes merged into their target branch.
    pub integrated: u32,
}

/// How often one kind of intervention was needed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InterventionCount {
    /// The operation, as the change log names it, such as `tasks.release`.
    pub operation: String,
    pub count: u32,
}

/// `GET /v1/reports/interventions`: how often the operator had to step in
/// for each change that landed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct InterventionReportResponse {
    /// Every day covered, oldest first, today included.
    pub days: Vec<InterventionDay>,
    pub interventions: u32,
    pub integrated: u32,
    /// Interventions per integrated change; absent when none was integrated.
    pub per_integrated: Option<f64>,
    /// Interventions by kind, most frequent first.
    pub operations: Vec<InterventionCount>,
}

/// An outbox delivery the worker gave up on.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct DeadLetterResponse {
    pub id: Uuid,
    pub mrn: Mrn,
    /// Consumer the delivery was queued for, such as `io.magentos.integration`.
    pub destination: String,
    pub event_type: String,
    /// The resource the event concerns, such as a change.
    pub aggregate_type: String,
    pub aggregate_id: Uuid,
    pub attempts: u32,
    /// Why the last attempt failed.
    pub last_error: Option<String>,
    pub dead_lettered_at: DateTime<Utc>,
}

/// `GET /v1/dead-letters`: newest first.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct ListDeadLettersResponse {
    pub dead_letters: Vec<DeadLetterResponse>,
}

#[cfg(test)]
mod tests {
    use super::{InterventionReportQuery, RequeueTaskRequest, report_days, validate_requeue_task};

    #[test]
    fn a_requeue_adds_one_to_ten_attempts() {
        for extra_attempts in [1, 10] {
            assert!(validate_requeue_task(&RequeueTaskRequest { extra_attempts }).is_ok());
        }
        for extra_attempts in [0, 11] {
            assert!(validate_requeue_task(&RequeueTaskRequest { extra_attempts }).is_err());
        }
    }

    #[test]
    fn a_report_covers_fourteen_days_unless_told_otherwise() {
        assert_eq!(report_days(&InterventionReportQuery::default()), Ok(14));
        assert_eq!(
            report_days(&InterventionReportQuery { days: Some(90) }),
            Ok(90)
        );
        assert!(report_days(&InterventionReportQuery { days: Some(0) }).is_err());
        assert!(report_days(&InterventionReportQuery { days: Some(91) }).is_err());
    }
}
