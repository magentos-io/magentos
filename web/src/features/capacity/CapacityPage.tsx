/**
 * Capacity: the model accounts the agents use, where the planner sends the
 * next tasks, and the machines that run them. Everything comes from the
 * agents, the placement policy, the runner hosts, and analytics when deployed.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { records, useMetrics } from "@/api/analytics";
import { api, describeError, request } from "@/api/client";
import { keys, usePlacementPolicy, useRunnerHosts } from "@/api/queries";
import { AgentCharacter, tintOf } from "@/components/agent/AgentCharacter";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { ConfirmUpdate, type FieldUpdate } from "@/components/operations/ConfirmUpdate";
import { Button } from "@/components/ui/button";
import { CARD, H2, PAGE, PILL, PILL_ON } from "@/components/ui/layout";
import { compact, type ModelAccount, modelAccounts } from "@/domain/atelier";
import { age } from "@/domain/format";
import { minutes, STRATEGIES, strategyLabel } from "@/domain/placement";
import type { MetricQuery } from "@/gen/MetricQuery";
import { RUNNER_HOST_TRUST } from "@/gen/ops";
import type { PlacementPlan } from "@/gen/PlacementPlan";
import type { PlacementPolicy } from "@/gen/PlacementPolicy";
import type { PlacementPolicyResponse } from "@/gen/PlacementPolicyResponse";
import type { PlacementStrategy } from "@/gen/PlacementStrategy";
import type { RunnerHostResponse } from "@/gen/RunnerHostResponse";
import { useIntentKeys } from "@/hooks/use-intent-keys";
import { cn } from "@/lib/utils";
import { AGENT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const SET_POLICY = "io.magentos.project.placement.set";

export function CapacityPage() {
  const { can, projectId } = useWorkspace();
  const canManage = can(AGENT_MANAGE);
  if (!canManage || projectId === null) {
    return (
      <div className={PAGE}>
        <p className="m-0 text-sm text-muted-foreground">
          Capacity needs the operator token: it lists the agents, the machines, and the placement
          policy.
        </p>
      </div>
    );
  }
  return (
    <div className={PAGE}>
      <p className="m-0 text-sm text-muted-foreground">
        The model accounts your agents use, where the next tasks go, and the machines that run them.
      </p>
      <Accounts project={projectId} />
      <Placement project={projectId} />
      <Machines />
    </div>
  );
}

/** From the first of this month to the start of tomorrow: stable for a day, so cached. */
function thisMonth(now: number) {
  const date = new Date(now);
  const from = new Date(date.getFullYear(), date.getMonth(), 1);
  const to = new Date(date.getFullYear(), date.getMonth(), date.getDate() + 1);
  return { from: from.toISOString(), to: to.toISOString() };
}

function Accounts({ project }: { project: string }) {
  const { agents } = useWorkspace();
  const { now } = useAtelier();
  const accounts = modelAccounts(agents);
  const query: MetricQuery = {
    metrics: ["usage.tokens", "usage.cost"],
    group_by: ["harness", "model"],
    filters: [{ dimension: "project", op: "eq", values: [project] }],
    time: thisMonth(now),
  };
  const usage = useMetrics(query, accounts.length > 0);
  const rows = records(usage.data);
  const usageOf = (account: ModelAccount) =>
    rows.find(
      (row) => (row.harness ?? null) === account.harness && (row.model ?? null) === account.model,
    );

  return (
    <section className="flex flex-col gap-3.5" aria-labelledby="accounts">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="accounts" className={H2}>
          Model accounts
        </h2>
        <Link to="/secrets" className="text-[13px] font-semibold">
          Credentials →
        </Link>
      </div>
      {accounts.length === 0 ? (
        <div className={`${CARD} p-5 text-sm text-muted-foreground`}>
          No agent yet. Enrolled agents show here, grouped by the tool and model they run.
        </div>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(280px,1fr))] gap-3.5">
          {accounts.map((account) => (
            <Account
              key={account.key}
              account={account}
              usage={usageOf(account)}
              measured={usage.data != null}
            />
          ))}
        </div>
      )}
    </section>
  );
}

function Account({
  account,
  usage,
  measured,
}: {
  account: ModelAccount;
  usage: Record<string, unknown> | undefined;
  measured: boolean;
}) {
  const { view } = useAtelier();
  const tokens = typeof usage?.["usage.tokens"] === "number" ? usage["usage.tokens"] : null;
  const cost = typeof usage?.["usage.cost"] === "number" ? usage["usage.cost"] : null;
  return (
    <article className={`${CARD} flex flex-col gap-3.5 p-[18px]`}>
      <div className="flex flex-col gap-0.5">
        <h3 className="m-0 font-display text-base font-semibold">
          {account.harness ?? "Unknown tool"}
        </h3>
        <span className="font-mono text-xs text-muted-foreground">
          {account.model ?? "model not declared"}
        </span>
      </div>
      {measured && (
        <dl className="m-0 grid grid-cols-2 gap-2">
          <div className="rounded-[10px] bg-background px-3 py-2">
            <dt className="text-[11px] text-muted-foreground">Tokens this month</dt>
            <dd className="m-0 font-display text-lg font-semibold">
              {tokens === null ? "—" : compact(tokens)}
            </dd>
          </div>
          <div className="rounded-[10px] bg-background px-3 py-2">
            <dt className="text-[11px] text-muted-foreground">Spent this month</dt>
            <dd className="m-0 font-display text-lg font-semibold">
              {cost === null ? "—" : `$${cost.toFixed(2)}`}
            </dd>
          </div>
        </dl>
      )}
      <ul className="m-0 flex list-none flex-wrap gap-2.5 p-0">
        {account.agents.map((agent) => (
          <li key={agent.id} className="flex flex-col items-center gap-1 text-[11px] text-soft">
            <AgentCharacter
              phase={view(agent.id)?.phase ?? "idle"}
              tint={tintOf(agent.id)}
              size={44}
            />
            <span className="max-w-16 truncate">{agent.name}</span>
          </li>
        ))}
      </ul>
    </article>
  );
}

function Placement({ project }: { project: string }) {
  const policy = usePlacementPolicy(project, true);
  const current = policy.data;
  return (
    <section id="placement" className={`${CARD} flex flex-col gap-4 p-[18px]`}>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 className={H2}>Where should the next tasks go?</h2>
        {current && (
          <span className="text-xs text-muted-foreground">
            {current.version > 0 ? `Policy v${current.version}` : "Defaults"} ·{" "}
            {strategyLabel(current.policy.strategy)}
          </span>
        )}
      </div>
      {policy.isPending ? (
        <p className="m-0 text-sm text-muted-foreground">Loading the placement policy…</p>
      ) : policy.error ? (
        <p className="m-0 text-sm text-destructive">{describeError(policy.error)}</p>
      ) : current ? (
        <Strategies key={current.version} project={project} current={current} />
      ) : null}
    </section>
  );
}

/** The policy under `strategy`: a preset's own weights unless it is the one in force. */
function withStrategy(policy: PlacementPolicy, strategy: PlacementStrategy): PlacementPolicy {
  return strategy === policy.strategy ? policy : { ...policy, strategy, weights: null };
}

function Strategies({ project, current }: { project: string; current: PlacementPolicyResponse }) {
  const queryClient = useQueryClient();
  const keyFor = useIntentKeys();
  const [strategy, setStrategy] = useState<PlacementStrategy>(current.policy.strategy);
  const trial = withStrategy(current.policy, strategy);
  const simulation = useQuery({
    queryKey: ["placement-simulate", project, current.version, strategy],
    queryFn: ({ signal }) =>
      request<PlacementPlan>("POST", `/v1/projects/${project}/placement/simulate`, {
        body: { policy: trial },
        signal,
      }),
    retry: false,
  });
  const apply = useMutation({
    mutationFn: () =>
      request<PlacementPolicyResponse>("PUT", `/v1/projects/${project}/placement-policy`, {
        body: trial,
        idempotencyKey: keyFor(SET_POLICY, `${project}:${current.version}:${strategy}`),
      }),
    onSuccess: (saved) => queryClient.setQueryData(keys.placementPolicy(project), saved),
  });
  const chosen = STRATEGIES.find((candidate) => candidate.id === strategy);

  return (
    <>
      <fieldset className="m-0 flex flex-wrap gap-2 border-0 p-0">
        <legend className="sr-only">Placement strategy</legend>
        {STRATEGIES.map((candidate) => (
          <button
            key={candidate.id}
            type="button"
            aria-pressed={candidate.id === strategy}
            className={candidate.id === strategy ? PILL_ON : PILL}
            onClick={() => setStrategy(candidate.id)}
          >
            {candidate.label}
          </button>
        ))}
      </fieldset>
      {chosen && <p className="m-0 text-sm text-soft">{chosen.text}</p>}
      <p className="m-0 rounded-[10px] bg-background px-3.5 py-2.5 text-[13px] text-soft">
        {simulation.isPending
          ? "Simulating…"
          : simulation.error
            ? `No simulation: ${describeError(simulation.error)}`
            : simulation.data
              ? simulationLine(simulation.data)
              : null}
      </p>
      <div className="flex flex-wrap items-center gap-3">
        <Button
          variant="primary"
          size="lg"
          disabled={strategy === current.policy.strategy}
          loading={apply.isPending}
          onClick={() => apply.mutate()}
        >
          {apply.isPending ? "Applying…" : apply.isError ? "Retry" : "Apply"}
        </Button>
        {apply.error && (
          <span className="text-[13px] text-destructive">{describeError(apply.error)}</span>
        )}
      </div>
    </>
  );
}

function simulationLine(plan: PlacementPlan): string {
  const started = plan.placements.length;
  const machines = new Set(plan.placements.map((placement) => placement.host_id ?? "")).size;
  const delays = plan.placements.map((placement) => placement.cost.start_delay);
  const delay = delays.length ? delays.reduce((sum, value) => sum + value, 0) / delays.length : 0;
  const parts = [
    started === 0
      ? "No task would start now"
      : `${started} task${started === 1 ? "" : "s"} would start now on ${machines} machine${
          machines === 1 ? "" : "s"
        }, ${minutes(delay)} start on average`,
  ];
  if (plan.waiting.length > 0) parts.push(`${plan.waiting.length} would wait`);
  if (!plan.estimated) parts.push("without analytics' estimates");
  return `${parts.join(" · ")}.`;
}

function Machines() {
  const { agents } = useWorkspace();
  const { now } = useAtelier();
  const hosts = useRunnerHosts(true);
  const ours = new Set(agents.map((agent) => agent.id));
  const list = (hosts.data?.hosts ?? []).filter((host) =>
    host.agents.some((agent) => ours.has(agent)),
  );
  return (
    <section className="flex flex-col gap-3.5" aria-labelledby="machines">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="machines" className={H2}>
          Machines
        </h2>
        <Link to="/agents" search={{ enroll: true }} className="text-[13px] font-semibold">
          + Add a machine
        </Link>
      </div>
      {hosts.isPending ? (
        <p className="m-0 text-sm text-muted-foreground">Loading the machines…</p>
      ) : hosts.error ? (
        <p className="m-0 text-sm text-destructive">{describeError(hosts.error)}</p>
      ) : list.length === 0 ? (
        <div className={`${CARD} p-5 text-sm text-muted-foreground`}>
          No machine runs this project's agents yet. A machine shows here once an agent started with{" "}
          <code className="font-mono">magentos run</code> registers it.
        </div>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(300px,1fr))] gap-3.5">
          {list.map((host) => (
            <Machine key={host.id} host={host} now={now} />
          ))}
        </div>
      )}
    </section>
  );
}

function Meter({ label, percent }: { label: string; percent: number }) {
  const value = Math.max(0, Math.min(100, Math.round(percent)));
  const color = value >= 85 ? "#b4232a" : value >= 65 ? "#e07a1f" : "#0e8a7e";
  return (
    <div className="flex flex-col gap-1">
      <div className="flex justify-between text-[11px] text-muted-foreground">
        <span>{label}</span>
        <span className="font-mono">{value}%</span>
      </div>
      {/* The figure above says it; the bar only draws it. */}
      <div aria-hidden className="h-1.5 overflow-hidden rounded-full bg-surface-2">
        <div className="h-full rounded-full" style={{ width: `${value}%`, background: color }} />
      </div>
    </div>
  );
}

/**
 * Whether the host may receive secrets: its identity key, and the button that
 * trusts it after a person has compared that key with the machine's
 * (docs/SECRETS.md). Only a trusted host's runners get an environment's
 * secrets.
 */
function Trust({ host }: { host: RunnerHostResponse }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const [asking, setAsking] = useState<FieldUpdate[] | null>(null);
  const [trusting, setTrusting] = useState(true);
  if (!host.public_key) {
    return <span className="text-xs text-muted-foreground">No identity key: gets no secrets</span>;
  }
  const trusted = host.trusted_at !== null && host.trusted_at !== undefined;
  const change = (next: boolean) => {
    setTrusting(next);
    setAsking([
      { label: "Host", from: host.name, to: host.name },
      { label: "Key", from: host.public_key ?? "", to: host.public_key ?? "" },
      { label: "Secrets", from: trusted ? "sent" : "withheld", to: next ? "sent" : "withheld" },
    ]);
  };
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
      <span
        className={trusted ? "font-semibold text-soft" : "text-muted-foreground"}
        title={host.public_key}
      >
        {trusted ? "Trusted for secrets" : "Not trusted: gets no secrets"} · key{" "}
        <span className="font-mono">{host.public_key.slice(0, 12)}…</span>
      </span>
      {offers(RUNNER_HOST_TRUST) && (
        <Button size="sm" variant="ghost" onClick={() => change(!trusted)}>
          {trusted ? "Stop trusting" : "Trust"}
        </Button>
      )}
      <ConfirmUpdate
        spec={RUNNER_HOST_TRUST}
        title={trusting ? `Trust ${host.name}?` : `Stop trusting ${host.name}?`}
        description="Compare the key with the one the runner keeps in its state directory before trusting: only a trusted host's runners receive an environment's secrets."
        updates={asking}
        command={`magentos runner-hosts trust --host-id ${host.id}${trusting ? "" : " --revoke"}`}
        confirmLabel={trusting ? "Trust" : "Stop trusting"}
        send={(key) => api.put(`/v1/runner-hosts/${host.id}/trust`, { trusted: trusting }, key)}
        onSent={() => {
          setAsking(null);
          void queryClient.invalidateQueries({ queryKey: keys.runnerHosts() });
        }}
        onCancel={() => setAsking(null)}
      />
    </div>
  );
}

function Machine({ host, now }: { host: RunnerHostResponse; now: number }) {
  const { agentName } = useWorkspace();
  const { view } = useAtelier();
  const availability = host.availability;
  const load = availability?.load ?? {};
  const cpu = load.cpu_percent;
  const memory = load.memory_percent;
  const free = Object.entries(availability?.free_capacity ?? {});
  const warm = availability?.warm_repositories.length ?? 0;
  return (
    <article className={`${CARD} flex flex-col gap-3.5 p-[18px]`}>
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 flex-col gap-0.5">
          <h3 className="m-0 truncate font-display text-base font-semibold" title={host.id}>
            {host.name}
          </h3>
          <span className="truncate text-xs text-muted-foreground">
            {Object.values(host.hardware).join(" · ") || "Hardware not reported"}
          </span>
        </div>
        <span
          className={cn(
            "inline-flex flex-none items-center gap-1.5 rounded-full px-2 py-1 text-[11px] font-semibold",
            availability ? "bg-[#e1f3f0] text-[#0a5e56]" : "bg-[#fdf0e6] text-status-stale",
          )}
        >
          <span
            aria-hidden
            className={cn(
              "size-[7px] rounded-full",
              availability ? "bg-[#0e8a7e]" : "bg-[#b5470f]",
            )}
          />
          {availability ? "Online" : "No recent report"}
        </span>
      </div>
      {(cpu !== undefined || memory !== undefined) && (
        <div className="grid grid-cols-2 gap-3">
          {cpu !== undefined && <Meter label="CPU" percent={cpu} />}
          {memory !== undefined && <Meter label="Memory" percent={memory} />}
        </div>
      )}
      {availability && (
        <ul className="m-0 flex list-none flex-wrap gap-2.5 p-0" aria-label="Slots">
          {availability.slots.map((slot) => (
            <li
              key={slot.agent_id}
              className="flex flex-col items-center gap-1 text-[11px] text-soft"
              title={slot.task_id ? "Working" : "Free"}
            >
              {slot.task_id ? (
                <AgentCharacter
                  phase={view(slot.agent_id)?.phase ?? "harness"}
                  tint={tintOf(slot.agent_id)}
                  size={44}
                />
              ) : (
                <span
                  aria-hidden
                  className="size-11 rounded-full border-2 border-dashed border-border-strong"
                />
              )}
              <span className="max-w-16 truncate">{agentName(slot.agent_id)}</span>
            </li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
        {free.length > 0 && (
          <span>Free: {free.map(([name, amount]) => `${name} ${amount}`).join(" · ")}</span>
        )}
        {availability && (
          <span>
            {warm} repositor{warm === 1 ? "y" : "ies"} already cloned
          </span>
        )}
        <span>Reported {age(availability?.reported_at ?? host.reported_at, now)} ago</span>
      </div>
      <Trust host={host} />
    </article>
  );
}
