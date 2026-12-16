/**
 * What an agent takes besides tasks: tests and reviews of other agents'
 * changes. An agent takes them only when it carries the tag
 * `io.magentos.agent.label.role.<role>`, so each switch sets or removes that
 * tag, a `safe` operation of the catalog (see docs/VERIFICATION.md).
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { TAG_REMOVE, TAG_SET } from "@/gen/ops";
import type { TagResponse } from "@/gen/TagResponse";
import { useWorkspace } from "@/workspace/context";

/** The roles an agent may opt in to. */
export const AGENT_ROLES = [
  { role: "test", label: "Takes tests" },
  { role: "review", label: "Reviews changes" },
] as const;

/** The tag that opts an agent in to `role`. */
export function roleTag(role: (typeof AGENT_ROLES)[number]["role"]): string {
  return `io.magentos.agent.label.role.${role}`;
}

export function AgentRoles({
  agentId,
  agentName,
  tags,
}: {
  agentId: string;
  agentName: string;
  tags: TagResponse[] | undefined;
}) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const canSet = offers(TAG_SET);
  const canRemove = offers(TAG_REMOVE);
  const change = useMutation({
    mutationFn: ({ tag, on }: { tag: string; on: boolean }) => {
      const path = `/v1/tags/agent/${agentId}/${encodeURIComponent(tag)}`;
      return on
        ? api.put(path, { value: "" }, newIdempotencyKey(TAG_SET.id))
        : api.delete(path, newIdempotencyKey(TAG_REMOVE.id));
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: keys.tags("agent", agentId) }),
    onError: (error) => toast.error(describeError(error)),
  });
  return (
    <fieldset className="m-0 flex min-w-0 flex-wrap gap-x-4 gap-y-1 border-0 p-0">
      <legend className="sr-only">Roles of {agentName}</legend>
      {AGENT_ROLES.map(({ role, label }) => {
        const tag = roleTag(role);
        const on = tags?.some((found) => found.key === tag) ?? false;
        return (
          <label key={role} className="flex items-center gap-1.5 text-xs text-soft">
            <input
              type="checkbox"
              checked={on}
              disabled={tags === undefined || change.isPending || !(on ? canRemove : canSet)}
              onChange={() => change.mutate({ tag, on: !on })}
              className="size-4 accent-[var(--primary)]"
            />
            {label}
          </label>
        );
      })}
    </fieldset>
  );
}
