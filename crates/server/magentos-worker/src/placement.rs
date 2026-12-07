//! The planner: every round, for each project with agents, matches the
//! ready tasks to runner slots under the project's placement policy and
//! writes the reservations `task_next` serves.
//!
//! It runs outside any transaction: it reads what the store saw, asks
//! analytics for estimates (each answer cached a while), decides with the
//! pure `magentos_domain::planner`, then writes the reservations in one
//! transaction. Without analytics, or past `max_lag`, every estimate is
//! neutral: waits, load, and rules still order placements, and a busy slot
//! is taken to free after [`DEFAULT_DURATION_MINUTES`]. Only facts the server
//! observed move a placement: reported costs and durations never do.

use std::{collections::HashMap, time::Duration};

use chrono::Utc;
use magentos_analytics_client::AnalyticsClient;
use magentos_contracts::{
    AgentId, Distribution, EstimateName, EstimateQuery, PlacementPlan, PlacementPolicy,
    PlannedPlacement, ProjectId, RepositoryId, Trust,
};
use magentos_domain::{
    placement::Estimates,
    planner::{AgentSlot, ReadyTask, Snapshot, plan},
};
use magentos_storage::{NewReservation, PlacementFacts, StorageError, Store};
use rand::{Rng, SeedableRng, rngs::StdRng};
use tokio::{sync::watch, time::sleep};

/// How long an attempt is taken to last when analytics has no estimate.
pub const DEFAULT_DURATION_MINUTES: f64 = 30.0;
/// Minutes taken to prepare a repository a host has no copy of.
pub const COLD_START_MINUTES: f64 = 2.0;
/// How long a reservation lasts unless the next round renews it.
pub const RESERVATION_TTL: chrono::TimeDelta = chrono::TimeDelta::seconds(60);
/// The oldest analytics answer the planner accepts.
pub const MAX_ESTIMATE_LAG: Duration = Duration::from_secs(15 * 60);

/// Plans every project with agents every `interval` until `shutdown` turns
/// `true`. A failing project is logged and retried next round.
pub async fn run_planner(
    store: Store,
    analytics: Option<AnalyticsClient>,
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    let start = fresh_seed();
    let mut round: u64 = 0;
    while !*shutdown.borrow() {
        round += 1;
        plan_round(&store, analytics.as_ref(), start.wrapping_add(round)).await;
        tokio::select! {
            () = sleep(interval) => {}
            changed = shutdown.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}

/// One round: plans every project with agents and writes its reservations,
/// `seed` drawing the exploration. A failing project is logged and skipped.
pub async fn plan_round(store: &Store, analytics: Option<&AnalyticsClient>, seed: u64) {
    match store.projects_with_agents().await {
        Ok(projects) => {
            for project in projects {
                if let Err(error) = reserve(store, analytics, project, seed).await {
                    tracing::warn!(%error, project = %project.0, "cannot plan placements");
                }
            }
        }
        Err(error) => tracing::warn!(%error, "cannot list the projects to plan"),
    }
}

/// Plans project `project` and writes its reservations.
async fn reserve(
    store: &Store,
    analytics: Option<&AnalyticsClient>,
    project: ProjectId,
    seed: u64,
) -> Result<(), StorageError> {
    let facts = store.placement_facts(project).await?;
    let version = facts.policy.version;
    let (_, reservations) = decide(&facts, None, analytics, seed).await;
    let changed = store
        .replace_reservations(project, version, &reservations, RESERVATION_TTL)
        .await?;
    if changed > 0 {
        tracing::info!(project = %project.0, changed, "reserved tasks");
    }
    Ok(())
}

/// What the planner would reserve for project `project` now, under `policy`
/// or the project's own, without writing anything.
pub async fn simulate(
    store: &Store,
    analytics: Option<&AnalyticsClient>,
    project: ProjectId,
    policy: Option<PlacementPolicy>,
    seed: u64,
) -> Result<PlacementPlan, StorageError> {
    let facts = store.placement_facts(project).await?;
    Ok(decide(&facts, policy, analytics, seed).await.0)
}

/// The plan for `facts`, and the reservations it makes.
async fn decide(
    facts: &PlacementFacts,
    trial: Option<PlacementPolicy>,
    analytics: Option<&AnalyticsClient>,
    seed: u64,
) -> (PlacementPlan, Vec<NewReservation>) {
    let version = trial.is_none().then_some(facts.policy.version);
    let policy = trial.unwrap_or_else(|| facts.policy.policy.clone());
    let mut estimates = Estimator::new(analytics, facts.policy.project_id);

    // Which repositories and agents need estimates: ready tasks on any slot,
    // and running tasks on their own.
    let mut pairs: Vec<(RepositoryId, AgentId)> = Vec::new();
    for task in &facts.tasks {
        for agent in &facts.agents {
            pairs.push((task.repository, agent.agent));
        }
    }
    for agent in &facts.agents {
        if let Some(busy) = agent.busy {
            pairs.push((busy.repository, agent.agent));
        }
    }
    estimates.load(&pairs).await;

    let slots: Vec<AgentSlot> = facts
        .agents
        .iter()
        .map(|agent| {
            let free_in_minutes = match agent.busy {
                None => 0.0,
                Some(_) if agent.reported_idle => 0.0,
                Some(busy) => {
                    let duration = estimates.duration_minutes(busy.repository, agent.agent);
                    let elapsed = busy.acquired_at.map_or(duration / 2.0, |at| {
                        #[expect(clippy::cast_precision_loss, reason = "minutes")]
                        let elapsed = (facts.now - at).num_seconds() as f64 / 60.0;
                        elapsed
                    });
                    (duration - elapsed).max(0.0)
                }
            };
            AgentSlot {
                agent: agent.agent,
                host: agent.host,
                harness: agent.harness.clone(),
                model: agent.model.clone(),
                tags: agent.tags.clone(),
                free_in_minutes,
            }
        })
        .collect();
    let snapshot = Snapshot {
        tasks: facts.tasks.clone(),
        slots,
        hosts: facts.hosts.clone(),
    };
    let mut rng = StdRng::seed_from_u64(seed);
    let explore: Vec<bool> = snapshot
        .tasks
        .iter()
        .map(|_| rng.gen_bool(policy.exploration.clamp(0.0, 1.0)))
        .collect();
    let index: HashMap<_, _> = snapshot
        .tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id, index))
        .collect();
    let placements = plan(&policy, &snapshot, |task: &ReadyTask, slot: &AgentSlot| {
        let sample = explore[index[&task.id]].then_some(&mut rng);
        estimates.for_placement(task.repository, slot.agent, sample)
    });

    let mut placed = vec![false; snapshot.tasks.len()];
    let mut planned = Vec::with_capacity(placements.len());
    let mut reservations = Vec::with_capacity(placements.len());
    for placement in placements {
        placed[placement.task] = true;
        let task = &snapshot.tasks[placement.task];
        let slot = &snapshot.slots[placement.slot];
        let host = snapshot.hosts[slot.host].id;
        planned.push(PlannedPlacement {
            task_id: task.id,
            agent_id: slot.agent,
            host_id: host,
            effective_priority: placement.effective_priority,
            cost: placement.cost,
        });
        reservations.push(NewReservation {
            task: task.id,
            agent: slot.agent,
            host,
            cost: placement.cost,
        });
    }
    let plan = PlacementPlan {
        policy_version: version,
        placements: planned,
        waiting: snapshot
            .tasks
            .iter()
            .zip(placed)
            .filter(|(_, placed)| !placed)
            .map(|(task, _)| task.id)
            .collect(),
        estimated: estimates.any(),
    };
    (plan, reservations)
}

/// Estimates of a round, from analytics' observed facts only.
struct Estimator<'a> {
    analytics: Option<&'a AnalyticsClient>,
    project: ProjectId,
    duration: HashMap<(RepositoryId, AgentId), Distribution>,
    success: HashMap<(RepositoryId, AgentId), Distribution>,
}

impl<'a> Estimator<'a> {
    fn new(analytics: Option<&'a AnalyticsClient>, project: ProjectId) -> Self {
        Self {
            analytics,
            project,
            duration: HashMap::new(),
            success: HashMap::new(),
        }
    }

    async fn load(&mut self, pairs: &[(RepositoryId, AgentId)]) {
        let Some(analytics) = self.analytics else {
            return;
        };
        for &(repository, agent) in pairs {
            if self.duration.contains_key(&(repository, agent))
                || self.success.contains_key(&(repository, agent))
            {
                continue;
            }
            let query = EstimateQuery {
                project: Some(self.project),
                repository: Some(repository),
                agent: Some(agent),
            };
            for (name, into) in [
                (EstimateName::AttemptDuration, &mut self.duration),
                (EstimateName::AttemptSuccess, &mut self.success),
            ] {
                if let Some(estimate) = analytics.estimate(name, &query, MAX_ESTIMATE_LAG).await
                    && estimate.trust == Trust::Observed
                    && let Some(distribution) = estimate.distribution
                {
                    into.insert((repository, agent), distribution);
                }
            }
        }
    }

    fn any(&self) -> bool {
        !self.duration.is_empty() || !self.success.is_empty()
    }

    /// The expected minutes of an attempt.
    fn duration_minutes(&self, repository: RepositoryId, agent: AgentId) -> f64 {
        match self.duration.get(&(repository, agent)) {
            Some(Distribution::LogNormal { mu, sigma }) => (mu + sigma * sigma / 2.0).exp() / 60.0,
            _ => DEFAULT_DURATION_MINUTES,
        }
    }

    /// The estimates of a placement: expected values, or one draw from the
    /// distributions when `sample` is given.
    fn for_placement(
        &self,
        repository: RepositoryId,
        agent: AgentId,
        sample: Option<&mut StdRng>,
    ) -> Estimates {
        let duration = self.duration.get(&(repository, agent));
        let success = self.success.get(&(repository, agent));
        let (duration_minutes, failure_probability) = match sample {
            None => (
                self.duration_minutes(repository, agent),
                match success {
                    Some(Distribution::Beta { alpha, beta }) => beta / (alpha + beta),
                    _ => 0.0,
                },
            ),
            Some(rng) => (
                match duration {
                    Some(Distribution::LogNormal { mu, sigma }) => {
                        (mu + sigma * normal(rng)).exp() / 60.0
                    }
                    _ => DEFAULT_DURATION_MINUTES,
                },
                match success {
                    Some(Distribution::Beta { alpha, beta }) => {
                        let (a, b) = (gamma(rng, *alpha), gamma(rng, *beta));
                        if a + b > 0.0 { b / (a + b) } else { 0.0 }
                    }
                    _ => 0.0,
                },
            ),
        };
        Estimates {
            cold_start_minutes: COLD_START_MINUTES,
            failure_probability,
            duration_minutes,
            // Costs are reported by runners: never for placement.
            cost_usd: 0.0,
        }
    }
}

/// A standard normal draw (Box–Muller).
fn normal(rng: &mut StdRng) -> f64 {
    let u: f64 = rng.gen_range(f64::EPSILON..1.0);
    let v: f64 = rng.r#gen();
    (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
}

/// A Gamma(`shape`, 1) draw (Marsaglia–Tsang).
fn gamma(rng: &mut StdRng, shape: f64) -> f64 {
    if shape <= 0.0 {
        return 0.0;
    }
    if shape < 1.0 {
        let u: f64 = rng.gen_range(f64::EPSILON..1.0);
        return gamma(rng, shape + 1.0) * u.powf(1.0 / shape);
    }
    let d = shape - 1.0 / 3.0;
    let c = 1.0 / (9.0 * d).sqrt();
    loop {
        let x = normal(rng);
        let v = (1.0 + c * x).powi(3);
        if v <= 0.0 {
            continue;
        }
        let u: f64 = rng.gen_range(f64::EPSILON..1.0);
        if u.ln() < 0.5 * x * x + d - d * v + d * v.ln() {
            return d * v;
        }
    }
}

/// The seed of a simulation that names none: the current second.
pub fn fresh_seed() -> u64 {
    u64::try_from(Utc::now().timestamp()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_follow_their_distributions() {
        let mut rng = StdRng::seed_from_u64(1);
        let n = 20_000;
        let mean = |values: &[f64]| values.iter().sum::<f64>() / values.len() as f64;
        let normals: Vec<f64> = (0..n).map(|_| normal(&mut rng)).collect();
        assert!(mean(&normals).abs() < 0.03);
        for shape in [0.5, 2.0, 9.0] {
            let draws: Vec<f64> = (0..n).map(|_| gamma(&mut rng, shape)).collect();
            assert!((mean(&draws) - shape).abs() < shape * 0.05, "{shape}");
        }
    }
}
