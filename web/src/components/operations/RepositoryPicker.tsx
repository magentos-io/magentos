/**
 * Picking the repositories a connection reaches and the merge policy they
 * start with, then registering them in a project: what the setup wizard's
 * project step, the New project panel, and Project settings' "Register
 * repositories" share, so the three cannot drift apart.
 */
import { Minus, Plus } from "lucide-react";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { useDiscoveredRepositories } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { remoteKey, remoteOf } from "@/domain/code";
import { MAX_REQUIRED_APPROVALS, MERGE_METHODS, type MergeMethod } from "@/domain/project-settings";
import { approvalHint } from "@/domain/setup";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";
import { CATALOG_CREATE, REPOSITORY_UPDATE } from "@/gen/ops";
import type { RepositoryResponse } from "@/gen/RepositoryResponse";
import type { TrackerContainer } from "@/gen/TrackerContainer";
import type { KeyFor } from "@/hooks/use-intent-keys";
import { cn } from "@/lib/utils";

/** The policy a newly registered repository starts with. */
export type MergePolicy = { approvals: number; merge: MergeMethod };
export const DEFAULT_POLICY: MergePolicy = { approvals: 1, merge: "squash" };

/** Whether `item` is one of the project's repositories already. */
export function isRegistered(
  item: TrackerContainer,
  registered: readonly RepositoryResponse[],
): boolean {
  const remote = remoteKey(remoteOf(item.url) ?? "");
  return registered.some((repository) => remoteKey(repository.git_remote_url) === remote);
}

/**
 * Registers `items` in the project, each through `connection`, then sets the
 * policy where the API's defaults differ. Each request is keyed by what it
 * registers, so a retry replays what already landed instead of repeating it.
 */
export async function registerRepositories({
  projectId,
  items,
  connection,
  policy,
  keyFor,
}: {
  projectId: string;
  items: readonly TrackerContainer[];
  connection: ConnectionResponse | null;
  policy: MergePolicy;
  keyFor: KeyFor;
}): Promise<RepositoryResponse[]> {
  const done: RepositoryResponse[] = [];
  for (const item of items) {
    let repository = await api.post<RepositoryResponse>(
      "/v1/repositories",
      {
        project_id: projectId,
        name: item.name,
        git_remote_url: remoteOf(item.url),
        default_ref: item.default_ref,
        connection_id: connection?.id,
      },
      keyFor(CATALOG_CREATE.id, `repository:${projectId}:${item.target}`),
    );
    if (
      repository.required_approvals !== policy.approvals ||
      repository.merge_method !== policy.merge
    ) {
      repository = await api.patch<RepositoryResponse>(
        `/v1/repositories/${repository.id}`,
        { required_approvals: policy.approvals, merge_method: policy.merge },
        keyFor(REPOSITORY_UPDATE.id, `${repository.id}:${policy.approvals}:${policy.merge}`),
      );
    }
    done.push(repository);
  }
  return done;
}

/** The repositories `connection` reaches, a checkbox each; those already in
 * the project show as registered and cannot be picked again. */
export function RepositoryPicker({
  connection,
  registered,
  picked,
  onPicked,
  disabled,
  id = "repo-filter",
}: {
  connection: ConnectionResponse;
  registered: readonly RepositoryResponse[];
  picked: ReadonlySet<string>;
  onPicked: (picked: ReadonlySet<string>) => void;
  disabled?: boolean;
  id?: string;
}) {
  const found = useDiscoveredRepositories(connection.id, true);
  const [filter, setFilter] = useState("");
  const items = found.data?.pages.flatMap((page) => page.items) ?? [];
  const shown = items.filter((item) => item.target.toLowerCase().includes(filter.toLowerCase()));
  const toggle = (target: string) => {
    const next = new Set(picked);
    if (next.has(target)) next.delete(target);
    else next.add(target);
    onPicked(next);
  };

  return (
    <div className="overflow-hidden rounded-lg border border-border">
      <div className="border-b border-border bg-panel px-3 py-2">
        <label htmlFor={id} className="sr-only">
          Filter repositories
        </label>
        <Input
          id={id}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
          placeholder={`Filter ${items.length} repositories…`}
          className="h-8 text-[13px]"
        />
      </div>
      {found.isPending ? (
        <Empty>Asking GitHub what this account can reach…</Empty>
      ) : found.isError ? (
        <Empty>
          <span role="alert">{describeError(found.error)}</span>
        </Empty>
      ) : shown.length === 0 ? (
        <Empty>
          {items.length === 0 ? "This account reaches no repository." : "None matches."}
        </Empty>
      ) : (
        <ul className="m-0 max-h-[320px] list-none overflow-auto p-0">
          {shown.map((item) => {
            const done = isRegistered(item, registered);
            const on = done || picked.has(item.target);
            const usable = remoteOf(item.url) !== null;
            return (
              <li key={item.target} className="border-b border-row last:border-b-0">
                <label
                  className={cn(
                    "flex min-h-11 w-full cursor-pointer items-center gap-3 px-3.5 py-2 text-foreground has-disabled:cursor-default",
                    on && "bg-surface-2",
                  )}
                >
                  <input
                    type="checkbox"
                    checked={on}
                    disabled={done || !usable || disabled}
                    onChange={() => toggle(item.target)}
                    className="size-4 flex-none accent-primary"
                  />
                  <span className="flex-1 font-mono text-[13px]">{item.target}</span>
                  <span className="text-xs text-faint">
                    {done ? "registered" : (item.default_ref ?? "")}
                  </span>
                </label>
              </li>
            );
          })}
        </ul>
      )}
      {found.hasNextPage && (
        <div className="border-t border-border px-3.5 py-2">
          <Button
            size="sm"
            disabled={found.isFetchingNextPage}
            onClick={() => void found.fetchNextPage()}
          >
            {found.isFetchingNextPage ? "Loading…" : "Load more"}
          </Button>
        </div>
      )}
    </div>
  );
}

/** Approvals before merge and the merge method, for the repositories picked. */
export function MergePolicyFields({
  policy,
  onPolicy,
}: {
  policy: MergePolicy;
  onPolicy: (policy: MergePolicy) => void;
}) {
  const { approvals, merge } = policy;
  return (
    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0">
        <legend className="mb-1.5 p-0 text-xs font-medium text-soft">Approvals before merge</legend>
        <div className="flex items-center gap-2">
          <Button
            size="icon"
            className="size-9"
            aria-label="Fewer approvals"
            disabled={approvals === 0}
            onClick={() => onPolicy({ ...policy, approvals: approvals - 1 })}
          >
            <Minus className="size-4" aria-hidden />
          </Button>
          <span className="min-w-8 text-center font-mono text-base" aria-live="polite">
            {approvals}
          </span>
          <Button
            size="icon"
            className="size-9"
            aria-label="More approvals"
            disabled={approvals === MAX_REQUIRED_APPROVALS}
            onClick={() => onPolicy({ ...policy, approvals: approvals + 1 })}
          >
            <Plus className="size-4" aria-hidden />
          </Button>
        </div>
        <span
          className={cn(
            "text-xs leading-[18px]",
            approvals === 0 ? "text-status-stale" : "text-faint",
          )}
        >
          {approvalHint(approvals)}
        </span>
      </fieldset>
      <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0">
        <legend className="mb-1.5 p-0 text-xs font-medium text-soft">Merge method</legend>
        <div className="inline-flex self-start rounded-lg border border-border bg-surface p-[3px]">
          {MERGE_METHODS.map((method) => (
            <button
              key={method}
              type="button"
              aria-pressed={merge === method}
              onClick={() => onPolicy({ ...policy, merge: method })}
              className={cn(
                "h-8 cursor-pointer rounded-md border-0 bg-transparent px-3 font-[inherit] text-[13px] font-medium text-soft",
                merge === method && "bg-surface-2 text-foreground",
              )}
            >
              {method}
            </button>
          ))}
        </div>
        <span className="text-xs leading-[18px] text-faint">
          Applies to the repositories picked here; each can change it in Project settings.
        </span>
      </fieldset>
    </div>
  );
}
