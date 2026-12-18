/**
 * The sync links of one scope: an environment mirrored to or from a repository
 * of a connected platform, with one source (docs/SECRETS.md, ADR 0017). A plan
 * shows what a run would change without changing anything; a run applies it.
 * A platform never discloses a secret's value, so a pull brings variables in
 * and only names secrets.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useRef, useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import {
  type SecretOwner,
  scopes,
  useConnections,
  useEnvironments,
  useSyncLinks,
} from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import { age } from "@/domain/format";
import {
  ENVIRONMENT_SYNC_LINK_CREATE,
  ENVIRONMENT_SYNC_LINK_DELETE,
  ENVIRONMENT_SYNC_LINK_RUN,
} from "@/gen/ops";
import type { SyncDirection } from "@/gen/SyncDirection";
import type { SyncLinkResponse } from "@/gen/SyncLinkResponse";
import type { SyncPlanResponse } from "@/gen/SyncPlanResponse";
import type { SyncRunResponse } from "@/gen/SyncRunResponse";
import { useWorkspace } from "@/workspace/context";
import { ConfirmUpdate, type FieldUpdate } from "./ConfirmUpdate";

const SOURCE: Record<SyncDirection, string> = {
  push: "Magentos → platform",
  pull: "platform → Magentos",
};

export function SyncLinks({ scope, ownerId }: { scope: SecretOwner; ownerId: string }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const links = useSyncLinks(scope, ownerId, true);
  const environments = useEnvironments(scope, ownerId, true);
  const connections = useConnections(true);
  const refresh = () => queryClient.invalidateQueries({ queryKey: scopes.secrets });
  const base = `/v1/${scope}/${ownerId}/sync-links`;

  const [environment, setEnvironment] = useState("");
  const [connectionId, setConnectionId] = useState("");
  const [repository, setRepository] = useState("");
  const [remoteEnvironment, setRemoteEnvironment] = useState("");
  const [direction, setDirection] = useState<SyncDirection>("push");
  const [prune, setPrune] = useState(false);
  const [pending, setPending] = useState<{
    title: string;
    updates: FieldUpdate[];
    spec: typeof ENVIRONMENT_SYNC_LINK_CREATE;
    send: (key: string) => Promise<unknown>;
    done: (answer: unknown) => void;
  } | null>(null);
  // What the server answered to the confirmed call, for `done`.
  const answered = useRef<unknown>(undefined);
  const [plans, setPlans] = useState<Record<string, SyncPlanResponse>>({});
  const [outcome, setOutcome] = useState<Record<string, SyncRunResponse>>({});

  const plan = useMutation({
    mutationFn: (link: SyncLinkResponse) =>
      api.post<SyncPlanResponse>(`${base}/${link.id}/plan`, {}, newIdempotencyKey("sync-plan")),
    onSuccess: (answer, link) => setPlans((held) => ({ ...held, [link.id]: answer })),
    onError: (error) => toast.error(describeError(error)),
  });

  const list = links.data?.links ?? [];
  const usable = (connections.data?.connections ?? []).filter(
    (connection) => connection.provider === "github",
  );
  const canCreate = offers(ENVIRONMENT_SYNC_LINK_CREATE);

  const create = (event: FormEvent) => {
    event.preventDefault();
    if (!connectionId || !repository) return;
    const body = {
      environment: environment || undefined,
      connection_id: connectionId,
      repository,
      remote_environment: remoteEnvironment || undefined,
      direction,
      prune,
    };
    setPending({
      title: `Link ${environment || "the base layer"} to ${repository}?`,
      spec: ENVIRONMENT_SYNC_LINK_CREATE,
      updates: [
        { label: "Environment", from: "—", to: environment || "base layer" },
        { label: "Repository", from: "—", to: repository },
        { label: "Direction", from: "—", to: SOURCE[direction] },
        { label: "Prune", from: "—", to: prune ? "yes: deletes what the source lacks" : "no" },
      ],
      send: (key) => api.post(base, body, key),
      done: () => {
        toast.success("Link created; nothing moves until you run it");
        setRepository("");
        setRemoteEnvironment("");
      },
    });
  };

  const run = (link: SyncLinkResponse) =>
    setPending({
      title: `Run ${link.repository}?`,
      spec: ENVIRONMENT_SYNC_LINK_RUN,
      updates: [
        {
          label: "Changes",
          from: "—",
          to: link.direction === "push" ? "the platform" : "Magentos",
        },
        { label: "Prune", from: "—", to: link.prune ? "yes" : "no" },
      ],
      send: (key) => api.post<SyncRunResponse>(`${base}/${link.id}/run`, {}, key),
      done: (answer) => {
        const result = answer as SyncRunResponse;
        setOutcome((held) => ({ ...held, [link.id]: result }));
        if (result.failures.length === 0) toast.success(`${result.applied} steps applied`);
        else toast.error(`${result.failures.length} steps failed`);
      },
    });

  const remove = (link: SyncLinkResponse) =>
    setPending({
      title: `Delete the link to ${link.repository}?`,
      spec: ENVIRONMENT_SYNC_LINK_DELETE,
      updates: [{ label: "Platform", from: "keeps what it holds", to: "keeps what it holds" }],
      send: (key) => api.delete(`${base}/${link.id}`, key),
      done: () => toast.success("Link deleted"),
    });

  return (
    <>
      <Card>
        {links.isPending ? (
          <Empty>Loading sync links…</Empty>
        ) : links.isError ? (
          <Empty>
            <span role="alert">{describeError(links.error)}</span>
          </Empty>
        ) : list.length === 0 ? (
          <Empty>No sync link yet. Nothing is mirrored with an external platform.</Empty>
        ) : (
          <ul className="m-0 list-none p-0">
            {list.map((link) => (
              <li key={link.id} className="border-b border-row px-3.5 py-3 text-xs">
                <div className="flex flex-wrap items-center gap-3">
                  <span className="font-mono text-foreground">
                    {link.environment ?? "base layer"} · {link.repository}
                    {link.remote_environment && ` (${link.remote_environment})`}
                  </span>
                  <span className="text-muted-foreground">{SOURCE[link.direction]}</span>
                  {link.prune && <span className="text-status-validating">prunes</span>}
                  {link.last_status && (
                    <span
                      className={link.last_status === "ok" ? "text-soft" : "text-destructive"}
                      title={link.last_error ?? undefined}
                    >
                      last run {link.last_status}
                      {link.last_run_at && ` · ${age(link.last_run_at)} ago`}
                    </span>
                  )}
                  <span className="ml-auto flex gap-1.5">
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={plan.isPending}
                      onClick={() => plan.mutate(link)}
                    >
                      Plan
                    </Button>
                    {offers(ENVIRONMENT_SYNC_LINK_RUN) && (
                      <Button size="sm" variant="primary" onClick={() => run(link)}>
                        Run
                      </Button>
                    )}
                    {offers(ENVIRONMENT_SYNC_LINK_DELETE) && (
                      <Button
                        size="sm"
                        variant="ghost"
                        className="text-destructive"
                        onClick={() => remove(link)}
                      >
                        Delete
                      </Button>
                    )}
                  </span>
                </div>
                <PlanView plan={plans[link.id]} />
                {outcome[link.id]?.failures.map((failure) => (
                  <p key={failure} role="alert" className="m-0 mt-1 text-destructive">
                    {failure}
                  </p>
                ))}
              </li>
            ))}
          </ul>
        )}
        {canCreate && (
          <form
            onSubmit={create}
            className="grid items-end gap-3 border-t border-border bg-panel p-3.5 sm:grid-cols-2 lg:grid-cols-3"
          >
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Environment</span>
              <Select value={environment} onChange={(event) => setEnvironment(event.target.value)}>
                <option value="">base layer</option>
                {environments.data?.environments.map((item) => (
                  <option key={item.name} value={item.name}>
                    {item.name}
                  </option>
                ))}
              </Select>
            </label>
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Connection</span>
              <Select
                value={connectionId}
                onChange={(event) => setConnectionId(event.target.value)}
              >
                <option value="">choose…</option>
                {usable.map((connection) => (
                  <option key={connection.id} value={connection.id}>
                    {connection.name}
                  </option>
                ))}
              </Select>
            </label>
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Repository</span>
              <Input
                value={repository}
                onChange={(event) => setRepository(event.target.value)}
                placeholder="owner/name"
                spellCheck={false}
                className="h-9 font-mono text-[13px]"
              />
            </label>
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Platform environment</span>
              <Input
                value={remoteEnvironment}
                onChange={(event) => setRemoteEnvironment(event.target.value)}
                placeholder="the repository's own when empty"
                spellCheck={false}
                className="h-9 font-mono text-[13px]"
              />
            </label>
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Source</span>
              <Select
                value={direction}
                onChange={(event) => setDirection(event.target.value as SyncDirection)}
              >
                <option value="push">{SOURCE.push}</option>
                <option value="pull">{SOURCE.pull}</option>
              </Select>
            </label>
            <label className="flex items-center gap-2 text-xs text-soft">
              <input
                type="checkbox"
                checked={prune}
                onChange={(event) => setPrune(event.target.checked)}
              />
              <span>Delete what the source lacks</span>
            </label>
            <Button
              type="submit"
              variant="primary"
              className="h-9"
              disabled={!connectionId || !repository}
            >
              Create link
            </Button>
            <p className="m-0 text-[11px] text-faint sm:col-span-2 lg:col-span-3">
              A platform never discloses a secret's value: a push writes every secret, and a pull
              only names the ones Magentos lacks.
            </p>
          </form>
        )}
      </Card>
      <ConfirmUpdate
        spec={pending?.spec ?? ENVIRONMENT_SYNC_LINK_CREATE}
        title={pending?.title ?? ""}
        description="Confirm to continue."
        updates={pending?.updates ?? null}
        command={`magentos sync … (${scope}, link in this panel)`}
        confirmLabel="Confirm"
        send={async (key) => {
          answered.current = undefined;
          answered.current = pending ? await pending.send(key) : undefined;
          return answered.current;
        }}
        onSent={() => {
          pending?.done(answered.current);
          setPending(null);
          void refresh();
        }}
        onCancel={() => setPending(null)}
      />
    </>
  );
}

function PlanView({ plan }: { plan: SyncPlanResponse | undefined }) {
  if (!plan) return null;
  const steps = [
    ...plan.variables.map((step) => ({ ...step, kind: "variable" })),
    ...plan.secrets.map((step) => ({ ...step, kind: "secret" })),
  ];
  if (steps.length === 0) {
    return <p className="m-0 mt-1 text-soft">Nothing to change: both sides match.</p>;
  }
  return (
    <ul className="m-0 mt-2 list-none space-y-0.5 p-0 font-mono text-[11px] text-muted-foreground">
      {steps.map((step) => (
        <li key={`${step.kind}:${step.name}`}>
          {step.action} {step.kind} {step.name}
          {step.value !== null && step.value !== undefined && ` = ${step.value}`}
        </li>
      ))}
    </ul>
  );
}
