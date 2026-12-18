/**
 * The revisions of one environment, newest first, and a way back: a rollback
 * restores the settings and variables of a revision as a new revision.
 * Secrets are not restored, because their values live in the vault and the
 * history never held one (docs/SECRETS.md).
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { type SecretOwner, scopes, useEnvironmentHistory } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { age } from "@/domain/format";
import { ENVIRONMENT_ROLLBACK } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";
import { ConfirmUpdate, type FieldUpdate } from "./ConfirmUpdate";

export function EnvironmentHistory({
  scope,
  ownerId,
  name,
}: {
  scope: SecretOwner;
  ownerId: string;
  name: string;
}) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const history = useEnvironmentHistory(scope, ownerId, name, true);
  const [pending, setPending] = useState<{ updates: FieldUpdate[]; revision: number } | null>(null);

  if (history.isPending) return <Empty>Loading history…</Empty>;
  if (history.isError) {
    return (
      <Empty>
        <span role="alert">{describeError(history.error)}</span>
      </Empty>
    );
  }
  const revisions = history.data.revisions;
  const current = revisions[0]?.revision;

  return (
    <>
      <table className="w-full border-collapse text-xs">
        <thead>
          <tr className="text-left text-[11px] font-semibold text-faint">
            <th className="border-b border-row px-3.5 py-2 font-semibold">REVISION</th>
            <th className="border-b border-row px-3.5 py-2 font-semibold">VARIABLES</th>
            <th className="border-b border-row px-3.5 py-2 font-semibold">SECRETS</th>
            <th className="border-b border-row px-3.5 py-2 font-semibold">WHEN</th>
            <th className="border-b border-row px-3.5 py-2">
              <span className="sr-only">Actions</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {revisions.map((revision) => (
            <tr key={revision.revision}>
              <td className="border-b border-row px-3.5 py-2.5 font-mono">
                r{revision.revision}
                {revision.revision === current && <span className="ml-2 text-faint">current</span>}
              </td>
              <td className="border-b border-row px-3.5 py-2.5 font-mono">{revision.variables}</td>
              <td className="border-b border-row px-3.5 py-2.5 font-mono">{revision.secrets}</td>
              <td className="border-b border-row px-3.5 py-2.5 text-muted-foreground">
                {age(revision.created_at)} ago
              </td>
              <td className="border-b border-row px-3.5 py-2.5 text-right">
                {offers(ENVIRONMENT_ROLLBACK) && revision.revision !== current && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      setPending({
                        revision: revision.revision,
                        updates: [
                          {
                            label: "Environment",
                            from: `r${current}`,
                            to: `r${revision.revision}`,
                          },
                          {
                            label: "Variables",
                            from: String(revisions[0]?.variables ?? 0),
                            to: String(revision.variables),
                          },
                          { label: "Secrets", from: "kept as they are", to: "kept as they are" },
                        ],
                      })
                    }
                  >
                    Roll back
                  </Button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <ConfirmUpdate
        spec={ENVIRONMENT_ROLLBACK}
        title={`Return ${name} to r${pending?.revision ?? ""}?`}
        description="Its settings and variables are restored as a new revision; history is kept. Secrets are not restored."
        updates={pending?.updates ?? null}
        command={`magentos environments rollback ${name} --${scope === "repositories" ? "repository" : scope.slice(0, -1)} ${ownerId} --revision ${pending?.revision ?? ""}`}
        confirmLabel="Roll back"
        send={(key) =>
          api.post(
            `/v1/${scope}/${ownerId}/environments/${name}/rollback`,
            { revision: pending?.revision },
            key,
          )
        }
        onSent={() => {
          toast.success(`${name} rolled back`);
          setPending(null);
          void queryClient.invalidateQueries({ queryKey: scopes.secrets });
        }}
        onCancel={() => setPending(null)}
      />
    </>
  );
}
