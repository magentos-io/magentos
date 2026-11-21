//! A lease's life read back from its task's history: when it was claimed,
//! renewed, and released, and how regularly its holder renewed it.

use chrono::{DateTime, Duration, Utc};
use magentos_contracts::{ChangeKind, ChangeLogEntry};
use serde_json::Value;

/// What happened to a lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// An agent claimed the task, starting a new epoch.
    Claim,
    /// The holder pushed the expiry further.
    Renew,
    /// The lease was cut short: given back or released by the operator.
    Release,
}

/// One step of a lease.
#[derive(Clone, Debug, PartialEq)]
pub struct LeaseStep {
    pub at: DateTime<Utc>,
    pub step: Step,
    pub epoch: i64,
}

/// The steps of every lease in `history`, a task's history newest first,
/// returned oldest first.
pub fn lease_steps(history: &[ChangeLogEntry]) -> Vec<LeaseStep> {
    let mut steps: Vec<LeaseStep> = history
        .iter()
        .filter(|entry| entry.table == "leases")
        .filter_map(step)
        .collect();
    steps.reverse();
    steps
}

fn step(entry: &ChangeLogEntry) -> Option<LeaseStep> {
    let after = |field: &str| {
        entry
            .delta
            .get(field)
            .map(|change| &change.after)
            .or_else(|| entry.after.as_ref()?.get(field))
    };
    let epoch = after("epoch").and_then(Value::as_i64)?;
    let step = match entry.change {
        ChangeKind::Insert => Step::Claim,
        ChangeKind::Update if entry.delta.contains_key("epoch") => Step::Claim,
        ChangeKind::Update => {
            let expiry = entry.delta.get("expires_at")?;
            let (before, after) = (time(&expiry.before)?, time(&expiry.after)?);
            if after > before {
                Step::Renew
            } else {
                Step::Release
            }
        }
        ChangeKind::Delete => return None,
    };
    Some(LeaseStep {
        at: entry.occurred_at,
        step,
        epoch,
    })
}

fn time(value: &Value) -> Option<DateTime<Utc>> {
    let text = value.as_str()?;
    Some(DateTime::parse_from_rfc3339(text).ok()?.with_timezone(&Utc))
}

/// How regularly a holder renewed one lease.
#[derive(Clone, Debug, PartialEq)]
pub struct Rhythm {
    /// The shortest and longest gaps between its claim and renewals.
    pub shortest: Duration,
    pub longest: Duration,
    /// How long since its last claim or renewal.
    pub silent: Duration,
}

/// The rhythm of the lease at `epoch`, once it was renewed at least once.
pub fn rhythm(steps: &[LeaseStep], epoch: i64, now: DateTime<Utc>) -> Option<Rhythm> {
    let calls: Vec<DateTime<Utc>> = steps
        .iter()
        .filter(|step| step.epoch == epoch && step.step != Step::Release)
        .map(|step| step.at)
        .collect();
    let gaps: Vec<Duration> = calls.windows(2).map(|pair| pair[1] - pair[0]).collect();
    Some(Rhythm {
        shortest: *gaps.iter().min()?,
        longest: *gaps.iter().max()?,
        silent: now - *calls.last()?,
    })
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use magentos_contracts::{ChangeKind, ChangeLogEntryId};
    use serde_json::json;
    use uuid::Uuid;

    use super::{Step, lease_steps, rhythm};
    use crate::core::fixtures::{entry, now};

    #[test]
    fn claims_and_renewals_read_back_in_order_with_their_rhythm() {
        let task = Uuid::new_v4();
        let at = |minutes: i64| now() - Duration::minutes(minutes);
        let lease = |id: i64, minutes: i64, change, fields: &[(&str, _, _)]| {
            let mut entry = entry(id, "leases", change, &[task], fields);
            entry.id = ChangeLogEntryId(id);
            entry.occurred_at = at(minutes);
            entry
        };
        let expiry = |from: i64, to: i64| {
            (
                "expires_at",
                json!(at(from).to_rfc3339()),
                json!(at(to).to_rfc3339()),
            )
        };
        let mut claim = lease(1, 20, ChangeKind::Insert, &[]);
        claim.after = Some(json!({ "epoch": 1 }));
        // Each call moves the expiry from four minutes on to five.
        let renew = |id, minutes: i64| {
            let fields = [expiry(minutes - 1, minutes - 5)];
            let mut entry = lease(id, minutes, ChangeKind::Update, &fields);
            entry.after = Some(json!({ "epoch": 1 }));
            entry
        };
        // Newest first, as the API answers.
        let history = vec![
            renew(4, 8),
            renew(3, 12),
            entry(2, "tasks", ChangeKind::Update, &[task], &[]),
            renew(5, 16),
            claim,
        ];

        let steps = lease_steps(&history);

        let kinds: Vec<Step> = steps.iter().map(|step| step.step).collect();
        assert_eq!(kinds, [Step::Claim, Step::Renew, Step::Renew, Step::Renew]);
        let rhythm = rhythm(&steps, 1, now()).unwrap();
        assert_eq!(rhythm.shortest, Duration::minutes(4));
        assert_eq!(rhythm.longest, Duration::minutes(4));
        assert_eq!(rhythm.silent, Duration::minutes(8));
    }

    #[test]
    fn an_expiry_moved_back_is_a_release() {
        let task = Uuid::new_v4();
        let mut cut = entry(
            1,
            "leases",
            ChangeKind::Update,
            &[task],
            &[(
                "expires_at",
                json!((now() + Duration::minutes(3)).to_rfc3339()),
                json!(now().to_rfc3339()),
            )],
        );
        cut.after = Some(json!({ "epoch": 2 }));

        let steps = lease_steps(&[cut]);

        assert_eq!(steps[0].step, Step::Release);
        assert_eq!(steps[0].epoch, 2);
        assert!(rhythm(&steps, 2, now()).is_none());
    }
}
