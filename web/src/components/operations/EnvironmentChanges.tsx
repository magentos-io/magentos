/**
 * What agents proposed to change in a scope's environments while they held a
 * task's lease. Nothing is applied until a person approves it; an approved
 * edit makes a new revision (docs/SECRETS.md). A requested secret is only
 * acknowledged: an agent never supplies a value, so a person sets it.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { type SecretOwner, scopes, useEnvironmentChanges } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { age } from "@/domain/format";
import type { EnvironmentChangeResponse } from "@/gen/EnvironmentChangeResponse";
import { ENVIRONMENT_CHANGE_APPROVE, ENVIRONMENT_CHANGE_REJECT } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";

const WHAT: Record<EnvironmentChangeResponse["kind"], string> = {
  set_variable: "set",
  delete_variable: "delete",
  request_secret: "asks for a secret",
};

export function EnvironmentChanges({ scope, ownerId }: { scope: SecretOwner; ownerId: string }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const changes = useEnvironmentChanges(scope, ownerId, true);
  const decide = useMutation({
    mutationFn: ({ id, verb }: { id: string; verb: "approve" | "reject" }) =>
      api.post(`/v1/environment-changes/${id}/${verb}`, {}, newIdempotencyKey(`change-${verb}`)),
    onSuccess: (_, { verb }) => {
      toast.success(verb === "approve" ? "Change applied" : "Change rejected");
      void queryClient.invalidateQueries({ queryKey: scopes.secrets });
    },
    onError: (error) => toast.error(describeError(error)),
  });

  const waiting = changes.data?.changes ?? [];
  if (changes.isPending || changes.isError || waiting.length === 0) return null;
  const canDecide = offers(ENVIRONMENT_CHANGE_APPROVE) && offers(ENVIRONMENT_CHANGE_REJECT);

  return (
    <Card className="mt-3">
      <div className="border-b border-border px-3.5 py-2 text-xs font-semibold text-soft">
        Waiting for you: {waiting.length} change{waiting.length === 1 ? "" : "s"} proposed by agents
      </div>
      <ul className="m-0 list-none p-0">
        {waiting.map((change) => (
          <li
            key={change.id}
            className="flex flex-wrap items-center gap-3 border-b border-row px-3.5 py-2.5 text-xs"
          >
            <span className="font-mono text-foreground">
              {WHAT[change.kind]} {change.name}
              {change.kind === "set_variable" && ` = ${change.value ?? ""}`}
            </span>
            <span className="text-muted-foreground">
              in {change.environment} · {age(change.created_at)} ago
            </span>
            {change.note && <span className="text-soft">“{change.note}”</span>}
            {canDecide && (
              <span className="ml-auto flex gap-1.5">
                <Button
                  size="sm"
                  variant="primary"
                  disabled={decide.isPending}
                  onClick={() => decide.mutate({ id: change.id, verb: "approve" })}
                >
                  Approve
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={decide.isPending}
                  onClick={() => decide.mutate({ id: change.id, verb: "reject" })}
                >
                  Reject
                </Button>
              </span>
            )}
          </li>
        ))}
      </ul>
    </Card>
  );
}
