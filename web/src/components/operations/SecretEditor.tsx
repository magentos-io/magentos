/**
 * The secrets of one scope (an organization, a user, or a project): their
 * table, the form that adds or replaces one, and the dialogs that confirm.
 * Values go to the vault and never come back (docs/SECRETS.md).
 *
 * A project also shows its owner's secrets that none of its own hides, as
 * its agents receive them; those rows can only be overridden.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { type SecretOwner, scopes, useSecrets } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import { deleteSecretCommand, setSecretCommand } from "@/domain/commands";
import { age } from "@/domain/format";
import {
  type EffectiveSecret,
  effectiveSecrets,
  secretNameProblem,
} from "@/domain/project-settings";
import { SECRET_DELETE, SECRET_SET } from "@/gen/ops";
import type { SecretExposure } from "@/gen/SecretExposure";
import type { SecretResponse } from "@/gen/SecretResponse";
import { useWorkspace } from "@/workspace/context";
import { ConfirmUpdate, type FieldUpdate } from "./ConfirmUpdate";
import {
  CommandLine,
  OperationDialog,
  OperationError,
  OperationFooter,
  TypedConfirmation,
} from "./OperationDialog";

const EXPOSURE_HELP: Record<SecretExposure, string> = {
  checks: "only the local checks see it",
  harness: "the coding agent sees it too",
};

export function SecretEditor({
  scope,
  ownerId,
  inherited = [],
  ownLabel,
  deleteConsequence,
}: {
  scope: SecretOwner;
  ownerId: string;
  /** The owner's secrets, for a project: shown under the project's own. */
  inherited?: readonly SecretResponse[];
  /** What the scope column says of the scope's own secrets, such as "this project". */
  ownLabel: string;
  /** What deleting a secret does to the agents, after its value leaves the vault. */
  deleteConsequence: string;
}) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const own = useSecrets(scope, ownerId, true);

  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const [exposure, setExposure] = useState<SecretExposure>("checks");
  const [pending, setPending] = useState<FieldUpdate[] | null>(null);
  const [deleting, setDeleting] = useState<EffectiveSecret | null>(null);

  const disabled = own.error instanceof ApiError && own.error.code === "SECRETS_DISABLED";
  const list = effectiveSecrets(own.data?.secrets ?? [], inherited);
  const namePr = name ? secretNameProblem(name) : null;
  const existing = own.data?.secrets.find((secret) => secret.name === name);
  const refresh = () => queryClient.invalidateQueries({ queryKey: scopes.secrets });
  const path = (secret: string) => `/v1/${scope}/${ownerId}/secrets/${encodeURIComponent(secret)}`;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!name || namePr || !value) return;
    setPending([
      { label: "Name", from: existing ? name : "—", to: name },
      {
        label: "Value",
        from: existing ? `v${existing.version}` : "—",
        to: existing ? `v${existing.version + 1}` : "v1",
      },
      { label: "Exposure", from: existing?.exposure ?? "—", to: exposure },
    ]);
  };

  const pick = (secret: EffectiveSecret) => {
    setName(secret.name);
    setExposure(secret.exposure);
    setValue("");
  };

  return (
    <>
      <Card>
        {disabled ? (
          <Empty>This deployment has no secret store configured (docs/SECRETS.md).</Empty>
        ) : own.isPending ? (
          <Empty>Loading secrets…</Empty>
        ) : own.isError ? (
          <Empty>
            <span role="alert">{describeError(own.error)}</span>
          </Empty>
        ) : (
          <>
            {list.length === 0 ? (
              <Empty>No secret yet.</Empty>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[620px] border-collapse text-xs">
                  <thead>
                    <tr className="text-left text-[11px] font-semibold text-faint">
                      <th className="border-b border-row px-3.5 py-2 font-semibold">NAME</th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">EXPOSURE</th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">SCOPE</th>
                      <th className="border-b border-row px-3.5 py-2 font-semibold">VERSION</th>
                      <th className="border-b border-row px-3.5 py-2">
                        <span className="sr-only">Actions</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {list.map((secret) => (
                      <tr
                        key={`${secret.scope.kind}:${secret.name}`}
                        className={secret.inherited ? "opacity-70" : undefined}
                      >
                        <td className="border-b border-row px-3.5 py-2.5 font-mono text-foreground">
                          {secret.name}
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5">
                          <ExposureBadge exposure={secret.exposure} />
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 text-muted-foreground">
                          {secret.inherited ? `inherited · ${secret.scope.kind}` : ownLabel}
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 font-mono text-muted-foreground">
                          v{secret.version} · {age(secret.updated_at)} ago
                        </td>
                        <td className="border-b border-row px-3.5 py-2.5 text-right whitespace-nowrap">
                          {offers(SECRET_SET) && (
                            <Button size="sm" variant="ghost" onClick={() => pick(secret)}>
                              {secret.inherited ? "Override" : "Replace"}
                            </Button>
                          )}
                          {!secret.inherited && offers(SECRET_DELETE) && (
                            <Button
                              size="sm"
                              variant="ghost"
                              className="text-destructive"
                              onClick={() => setDeleting(secret)}
                            >
                              Delete
                            </Button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            {offers(SECRET_SET) && (
              <form
                onSubmit={submit}
                className="grid items-end gap-3 border-t border-border bg-panel p-3.5 sm:grid-cols-[minmax(0,1.2fr)_minmax(0,1.6fr)_minmax(0,1fr)_auto]"
              >
                <label className="flex flex-col gap-1.5 text-xs text-soft">
                  <span className="font-medium">Name</span>
                  <Input
                    value={name}
                    onChange={(event) => setName(event.target.value.toUpperCase())}
                    placeholder="STRIPE_TEST_KEY"
                    aria-invalid={namePr !== null}
                    spellCheck={false}
                    autoComplete="off"
                    className="h-9 font-mono text-[13px]"
                  />
                </label>
                <label className="flex flex-col gap-1.5 text-xs text-soft">
                  <span className="font-medium">Value</span>
                  <Input
                    type="password"
                    value={value}
                    onChange={(event) => setValue(event.target.value)}
                    autoComplete="new-password"
                    className="h-9 font-mono text-[13px]"
                  />
                </label>
                <label className="flex flex-col gap-1.5 text-xs text-soft">
                  <span className="font-medium">Exposure</span>
                  <Select
                    value={exposure}
                    onChange={(event) => setExposure(event.target.value as SecretExposure)}
                    className="h-9"
                  >
                    <option value="checks">checks</option>
                    <option value="harness">harness</option>
                  </Select>
                </label>
                <Button
                  type="submit"
                  size="lg"
                  variant="primary"
                  className="h-9"
                  disabled={!name || !!namePr || !value}
                >
                  {existing ? "Replace secret" : "Add secret"}
                </Button>
                <p className="m-0 text-[11px] text-faint sm:col-span-4">
                  {namePr ??
                    `${exposure}: ${EXPOSURE_HELP[exposure]}. The value is never shown again.`}
                </p>
              </form>
            )}
          </>
        )}
      </Card>
      <ConfirmUpdate
        spec={SECRET_SET}
        title={existing ? `Replace ${name}?` : `Add ${name}?`}
        description="Agents holding a lease from now on receive the new value."
        updates={pending}
        command={setSecretCommand(scope, ownerId, name, exposure)}
        confirmLabel={existing ? "Replace" : "Add"}
        send={(key) => api.put(path(name), { value, exposure }, key)}
        onSent={() => {
          toast.success(`${name} saved`);
          setPending(null);
          setName("");
          setValue("");
          void refresh();
        }}
        onCancel={() => setPending(null)}
      />
      <OperationDialog
        open={deleting !== null}
        onOpenChange={(open) => {
          if (!open) setDeleting(null);
        }}
        destructive
      >
        {(done) =>
          deleting && (
            <DeleteSecret
              path={path(deleting.name)}
              command={deleteSecretCommand(scope, ownerId, deleting.name)}
              secret={deleting}
              consequence={deleteConsequence}
              onDone={() => {
                done();
                void refresh();
              }}
            />
          )
        }
      </OperationDialog>
    </>
  );
}

export function ExposureBadge({ exposure }: { exposure: SecretExposure }) {
  return (
    <span
      className={
        exposure === "harness"
          ? "rounded-full border border-status-validating/40 px-2 font-mono text-[11px] leading-5 text-status-validating"
          : "rounded-full border border-border-strong px-2 font-mono text-[11px] leading-5 text-soft"
      }
    >
      {exposure}
    </span>
  );
}

function DeleteSecret({
  path,
  command,
  secret,
  consequence,
  onDone,
}: {
  path: string;
  command: string;
  secret: EffectiveSecret;
  consequence: string;
  onDone: () => void;
}) {
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(SECRET_DELETE.id));
  const remove = useMutation({
    mutationFn: () => api.delete(path, key),
    onSuccess: () => {
      toast.success(`${secret.name} deleted`);
      onDone();
    },
  });
  return (
    <>
      <AlertDialogTitle>Delete {secret.name}?</AlertDialogTitle>
      <AlertDialogDescription>
        Every version of its value leaves the vault. {consequence}
      </AlertDialogDescription>
      <TypedConfirmation expected={secret.name} value={typed} onChange={setTyped} />
      <CommandLine>{command}</CommandLine>
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label="Delete secret"
        retryLabel="Retry delete"
        variant="danger-solid"
        disabled={typed !== secret.name}
      />
    </>
  );
}
