//! `magentos analytics watch`: what is going on now, redrawn whenever the
//! analytics service says it changed.

use std::{
    fmt::Write as _,
    io::{self, IsTerminal, Write},
};

use chrono::{DateTime, SecondsFormat, Utc};
use clap::Args as ClapArgs;
use magentos_client::StreamItem;
use magentos_contracts::{AttemptPhase, LiveSnapshot};

use crate::{client::ApiClient, error::CliError};

/// How to show it.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Print each snapshot as one JSON line instead of a summary.
    #[arg(long)]
    json: bool,
    /// Stop after this many snapshots.
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    limit: Option<u64>,
}

/// Shows each snapshot until interrupted, reconnecting after a dropped
/// connection.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let redraw = !args.json && io::stdout().is_terminal();
    watch(client, args, redraw, &mut io::stdout()).await
}

async fn watch(
    client: &ApiClient,
    args: Args,
    redraw: bool,
    out: &mut impl Write,
) -> Result<(), CliError> {
    let mut stream = client.api().analytics_live_stream();
    let mut shown = 0;
    loop {
        match stream.next().await? {
            StreamItem::Connected => {}
            StreamItem::Commit(commit) => {
                let text = if args.json {
                    format!("{}\n", commit.data)
                } else {
                    let snapshot: LiveSnapshot = serde_json::from_str(&commit.data)?;
                    let summary = render(&snapshot, Utc::now());
                    if redraw {
                        // Clears the screen and draws from its top.
                        format!("\x1b[2J\x1b[H{summary}")
                    } else {
                        format!("{summary}\n")
                    }
                };
                match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                    Ok(()) => {}
                    // The reader, such as `head`, has what it wanted.
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
                    Err(error) => return Err(error.into()),
                }
                shown += 1;
                if args.limit == Some(shown) {
                    return Ok(());
                }
            }
            StreamItem::Lost { reason, retry_in } => eprintln!(
                "magentos: the live analytics stream {reason}; reconnecting in {}s",
                retry_in.as_secs()
            ),
            StreamItem::Retrying { error, retry_in } => {
                eprintln!("magentos: {error}; retrying in {}s", retry_in.as_secs());
            }
        }
    }
}

/// A snapshot for people, as of `now`.
fn render(snapshot: &LiveSnapshot, now: DateTime<Utc>) -> String {
    let mut text = String::new();
    let behind = snapshot
        .freshness
        .lag_seconds
        .map_or_else(String::new, |lag| format!(" (facts {lag:.1}s behind)"));
    let _ = writeln!(
        text,
        "Live at {}{behind}",
        snapshot.at.to_rfc3339_opts(SecondsFormat::Secs, true)
    );
    let slots = &snapshot.slots;
    let _ = writeln!(
        text,
        "Running {}  Waiting {}  Slots {} busy, {} idle, {} stale on {} hosts",
        snapshot.running_total,
        snapshot.waiting_total,
        slots.busy,
        slots.idle,
        slots.stale,
        slots.hosts
    );
    let claimed: u64 = snapshot.recent.iter().map(|minute| minute.claimed).sum();
    let ended: u64 = snapshot.recent.iter().map(|minute| minute.ended).sum();
    let integrated: u64 = snapshot.recent.iter().map(|minute| minute.integrated).sum();
    let cost: f64 = snapshot.recent.iter().map(|minute| minute.cost_usd).sum();
    let _ = writeln!(
        text,
        "Last {} min: {claimed} claimed, {ended} ended, {integrated} integrated, ${cost:.2}",
        snapshot.recent.len()
    );

    if !snapshot.running.is_empty() {
        let _ = writeln!(
            text,
            "\n{:<8}  {:>5}  {:<8}  {:<8}  {:>8}  {:>15}  {:>8}",
            "TASK", "EPOCH", "AGENT", "PHASE", "FOR", "TOKENS IN/OUT", "COST"
        );
        for attempt in &snapshot.running {
            let phase = attempt.phase.map_or("-", phase_name);
            let tokens = format!("{}/{}", attempt.input_tokens, attempt.output_tokens);
            let cost = attempt
                .cost_usd
                .map_or_else(|| "-".to_owned(), |cost| format!("${cost:.2}"));
            let silent = if attempt.silent { "  silent" } else { "" };
            let _ = writeln!(
                text,
                "{:<8}  {:>5}  {:<8}  {phase:<8}  {:>8}  {tokens:>15}  {cost:>8}{silent}",
                short(&attempt.task_id.0.to_string()),
                attempt.lease_epoch,
                attempt
                    .agent_id
                    .map_or_else(|| "-".to_owned(), |agent| short(&agent.0.to_string())),
                elapsed(now, attempt.claimed_at),
            );
        }
        let hidden = snapshot
            .running_total
            .saturating_sub(snapshot.running.len() as u64);
        if hidden > 0 {
            let _ = writeln!(text, "… and {hidden} more");
        }
    }
    if !snapshot.queues.is_empty() {
        let _ = writeln!(text, "\nWaiting by repository:");
        for queue in &snapshot.queues {
            let _ = writeln!(
                text,
                "  {}  {} waiting, the oldest for {}",
                short(&queue.repository_id.0.to_string()),
                queue.waiting,
                elapsed(now, queue.oldest_since)
            );
        }
    }
    if !snapshot.alerts.is_empty() {
        let _ = writeln!(text, "\nFiring:");
        for alert in &snapshot.alerts {
            let value = alert
                .value
                .map_or_else(|| "no value".to_owned(), |value| format!("{value}"));
            let since = alert
                .since
                .map_or_else(String::new, |since| format!(" for {}", elapsed(now, since)));
            let _ = writeln!(text, "  {} ({} = {value}){since}", alert.rule, alert.metric);
        }
    }
    text
}

fn phase_name(phase: AttemptPhase) -> &'static str {
    match phase {
        AttemptPhase::Clone => "clone",
        AttemptPhase::Prepare => "prepare",
        AttemptPhase::Harness => "harness",
        AttemptPhase::Checks => "checks",
        AttemptPhase::Push => "push",
    }
}

/// The first eight characters of an id, enough to tell rows apart.
fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

/// `since` to `now`, such as `4m12s` or `2h05m`.
fn elapsed(now: DateTime<Utc>, since: DateTime<Utc>) -> String {
    let seconds = (now - since).num_seconds().max(0);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use axum::{Router, http::header::CONTENT_TYPE, routing::get};
    use chrono::TimeZone;
    use magentos_contracts::{
        AgentId, Freshness, LiveAttempt, LiveMinute, LiveQueue, LiveSlots, ProjectId, RepositoryId,
        TaskId,
    };
    use url::Url;
    use uuid::Uuid;

    use super::*;
    use crate::ApiVersion;

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 9, 0, 0).unwrap() + chrono::TimeDelta::seconds(seconds)
    }

    fn snapshot() -> LiveSnapshot {
        LiveSnapshot {
            at: at(600),
            running: vec![LiveAttempt {
                task_id: TaskId(Uuid::from_u128(0xabcdef12_0000_0000_0000_000000000000)),
                lease_epoch: 2,
                project_id: None,
                repository_id: None,
                agent_id: Some(AgentId(Uuid::from_u128(0x12345678 << 96))),
                harness: None,
                model: None,
                attempt: Some(2),
                claimed_at: at(348),
                last_renewed_at: None,
                silent: true,
                phase: Some(AttemptPhase::Harness),
                phase_started_at: None,
                input_tokens: 6000,
                output_tokens: 200,
                cost_usd: Some(0.031),
            }],
            running_total: 3,
            queues: vec![LiveQueue {
                project_id: ProjectId(Uuid::nil()),
                repository_id: RepositoryId(Uuid::from_u128(0xfeedface << 96)),
                waiting: 4,
                oldest_since: at(0),
            }],
            waiting_total: 4,
            slots: LiveSlots {
                hosts: 1,
                busy: 1,
                idle: 2,
                stale: 0,
            },
            recent: vec![LiveMinute {
                minute: at(540),
                claimed: 1,
                ended: 1,
                integrated: 1,
                cost_usd: 0.5,
            }],
            alerts: Vec::new(),
            freshness: Freshness {
                as_of: Some(at(599)),
                lag_seconds: Some(1.25),
            },
        }
    }

    #[test]
    fn a_summary_says_what_runs_and_waits() {
        let text = render(&snapshot(), at(600));
        assert!(text.contains("(facts 1.2s behind)"), "{text}");
        assert!(text.contains("Running 3  Waiting 4  Slots 1 busy, 2 idle, 0 stale on 1 hosts"));
        assert!(text.contains("1 claimed, 1 ended, 1 integrated, $0.50"));
        assert!(
            text.contains(
                "abcdef12      2  12345678  harness      4m12s         6000/200     $0.03  silent"
            ),
            "{text}"
        );
        assert!(text.contains("… and 2 more"));
        assert!(text.contains("feedface  4 waiting, the oldest for 10m00s"));
    }

    #[test]
    fn elapsed_time_reads_at_a_glance() {
        assert_eq!(elapsed(at(59), at(0)), "59s");
        assert_eq!(elapsed(at(252), at(0)), "4m12s");
        assert_eq!(elapsed(at(7500), at(0)), "2h05m");
        assert_eq!(elapsed(at(0), at(5)), "0s", "a clock ahead reads as now");
    }

    #[tokio::test]
    async fn json_lines_follow_the_stream() {
        let data = serde_json::to_string(&snapshot()).unwrap();
        let body = format!("event: io.magentos.analytics.live.v1\ndata: {data}\n\n");
        let app = Router::new().route(
            "/analytics/v1/live",
            get(move || {
                let body = body.clone();
                async move { ([(CONTENT_TYPE.as_str(), "text/event-stream")], body) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = ApiClient::new(url, ApiVersion::V1, Some("token".to_owned()), None).unwrap();
        let mut out = Vec::new();

        let args = Args {
            json: true,
            limit: Some(2),
        };
        watch(&client, args, false, &mut out).await.unwrap();

        let out = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines, [data.as_str(), data.as_str()]);
    }
}
