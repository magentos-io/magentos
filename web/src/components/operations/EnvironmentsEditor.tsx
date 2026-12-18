/**
 * The environments and variables of one scope (an organization, a user, a
 * project, or a repository): which environments exist and what agents may
 * read of each, and the variables, which are values that are not secret
 * (docs/SECRETS.md, ADR 0017). Secrets of an environment are edited with the
 * secrets above; their values never come back.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { type SecretOwner, scopes, useEnvironments, useVariables } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import {
  deleteEnvironmentCommand,
  deleteVariableCommand,
  putEnvironmentCommand,
  setVariableCommand,
} from "@/domain/commands";
import { environmentNameProblem, variableNameProblem } from "@/domain/environments";
import type { EnvironmentResponse } from "@/gen/EnvironmentResponse";
import { ENVIRONMENT_DELETE, ENVIRONMENT_PUT, VARIABLE_DELETE, VARIABLE_SET } from "@/gen/ops";
import type { SecretAccess } from "@/gen/SecretAccess";
import type { VariableAccess } from "@/gen/VariableAccess";
import type { VariableResponse } from "@/gen/VariableResponse";
import { useWorkspace } from "@/workspace/context";
import { ConfirmUpdate, type FieldUpdate } from "./ConfirmUpdate";
import { EnvironmentChanges } from "./EnvironmentChanges";
import { EnvironmentHistory } from "./EnvironmentHistory";
import {
  CommandLine,
  OperationDialog,
  OperationError,
  OperationFooter,
  TypedConfirmation,
} from "./OperationDialog";

const VARIABLE_ACCESS: VariableAccess[] = ["none", "read", "read_write"];
const SECRET_ACCESS: SecretAccess[] = ["none", "read", "write", "read_write"];

type Removal =
  | { kind: "environment"; environment: EnvironmentResponse }
  | { kind: "variable"; variable: VariableResponse };

export function EnvironmentsEditor({ scope, ownerId }: { scope: SecretOwner; ownerId: string }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const environments = useEnvironments(scope, ownerId, true);
  const variables = useVariables(scope, ownerId, true);
  const refresh = () => queryClient.invalidateQueries({ queryKey: scopes.secrets });

  const [envName, setEnvName] = useState("");
  const [varName, setVarName] = useState("");
  const [varValue, setVarValue] = useState("");
  const [varEnvironment, setVarEnvironment] = useState("");
  const [pending, setPending] = useState<{
    updates: FieldUpdate[];
    title: string;
    command: string;
    spec: typeof ENVIRONMENT_PUT | typeof VARIABLE_SET;
    send: (key: string) => Promise<unknown>;
    done: () => void;
  } | null>(null);
  const [removal, setRemoval] = useState<Removal | null>(null);
  const [historyOf, setHistoryOf] = useState<string | null>(null);

  const disabled =
    environments.error instanceof ApiError && environments.error.code === "SECRETS_DISABLED";
  const base = `/v1/${scope}/${ownerId}`;

  const changeEnvironment = (
    environment: EnvironmentResponse,
    change: Partial<{ agent_variables: VariableAccess; agent_secrets: SecretAccess }>,
  ) => {
    const next = { ...environment, ...change };
    setPending({
      title: `Change what agents may read of ${environment.name}?`,
      spec: ENVIRONMENT_PUT,
      updates: [
        ...(change.agent_variables
          ? [
              {
                label: "Agent variables",
                from: environment.agent_variables,
                to: change.agent_variables,
              },
            ]
          : []),
        ...(change.agent_secrets
          ? [{ label: "Agent secrets", from: environment.agent_secrets, to: change.agent_secrets }]
          : []),
      ],
      command: putEnvironmentCommand(
        scope,
        ownerId,
        environment.name,
        next.agent_variables,
        next.agent_secrets,
      ),
      send: (key) => api.put(`${base}/environments/${environment.name}`, change, key),
      done: () => toast.success(`${environment.name} saved`),
    });
  };

  const addEnvironment = (event: FormEvent) => {
    event.preventDefault();
    if (!envName || environmentNameProblem(envName)) return;
    const name = envName;
    setPending({
      title: `Create ${name}?`,
      spec: ENVIRONMENT_PUT,
      updates: [
        { label: "Name", from: "—", to: name },
        { label: "Agent access", from: "—", to: "none until you open it" },
      ],
      command: putEnvironmentCommand(scope, ownerId, name, "none", "none"),
      send: (key) => api.put(`${base}/environments/${name}`, {}, key),
      done: () => {
        toast.success(`${name} created`);
        setEnvName("");
      },
    });
  };

  const addVariable = (event: FormEvent) => {
    event.preventDefault();
    if (!varName || variableNameProblem(varName)) return;
    const name = varName;
    const value = varValue;
    const environment = varEnvironment || null;
    const existing = variables.data?.variables.find(
      (variable) => variable.name === name && (variable.environment ?? "") === varEnvironment,
    );
    setPending({
      title: existing ? `Replace ${name}?` : `Set ${name}?`,
      spec: VARIABLE_SET,
      updates: [
        { label: "Name", from: existing ? name : "—", to: name },
        { label: "Environment", from: "", to: environment ?? "base layer" },
        { label: "Value", from: existing?.value ?? "—", to: value || "(empty)" },
      ],
      command: setVariableCommand(scope, ownerId, name, environment),
      send: (key) =>
        api.put(
          `${base}/variables/${encodeURIComponent(name)}${
            environment ? `?environment=${encodeURIComponent(environment)}` : ""
          }`,
          { value },
          key,
        ),
      done: () => {
        toast.success(`${name} saved`);
        setVarName("");
        setVarValue("");
      },
    });
  };

  if (disabled) {
    return (
      <Card>
        <Empty>This deployment has no secret store configured (docs/SECRETS.md).</Empty>
      </Card>
    );
  }
  if (environments.isPending || variables.isPending) {
    return (
      <Card>
        <Empty>Loading environments…</Empty>
      </Card>
    );
  }
  if (environments.isError || variables.isError) {
    return (
      <Card>
        <Empty>
          <span role="alert">{describeError(environments.error ?? variables.error)}</span>
        </Empty>
      </Card>
    );
  }

  const canPut = offers(ENVIRONMENT_PUT);
  const canSet = offers(VARIABLE_SET);

  return (
    <>
      <Card>
        {environments.data.environments.length === 0 ? (
          <Empty>No environment yet. Without one, agents get only the base layers.</Empty>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[620px] border-collapse text-xs">
              <thead>
                <tr className="text-left text-[11px] font-semibold text-faint">
                  <th className="border-b border-row px-3.5 py-2 font-semibold">ENVIRONMENT</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">
                    AGENTS READ VARIABLES
                  </th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">AGENTS SECRETS</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">REVISION</th>
                  <th className="border-b border-row px-3.5 py-2">
                    <span className="sr-only">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {environments.data.environments.map((environment) => (
                  <tr key={environment.name}>
                    <td className="border-b border-row px-3.5 py-2.5 font-mono text-foreground">
                      {environment.name}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5">
                      <Select
                        aria-label={`Agent access to variables of ${environment.name}`}
                        value={environment.agent_variables}
                        disabled={!canPut}
                        onChange={(event) =>
                          changeEnvironment(environment, {
                            agent_variables: event.target.value as VariableAccess,
                          })
                        }
                        className="h-8"
                      >
                        {VARIABLE_ACCESS.map((access) => (
                          <option key={access} value={access}>
                            {access}
                          </option>
                        ))}
                      </Select>
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5">
                      <Select
                        aria-label={`Agent access to secrets of ${environment.name}`}
                        value={environment.agent_secrets}
                        disabled={!canPut}
                        onChange={(event) =>
                          changeEnvironment(environment, {
                            agent_secrets: event.target.value as SecretAccess,
                          })
                        }
                        className="h-8"
                      >
                        {SECRET_ACCESS.map((access) => (
                          <option key={access} value={access}>
                            {access}
                          </option>
                        ))}
                      </Select>
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5 font-mono text-muted-foreground">
                      r{environment.revision}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5 text-right whitespace-nowrap">
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-expanded={historyOf === environment.name}
                        onClick={() =>
                          setHistoryOf(historyOf === environment.name ? null : environment.name)
                        }
                      >
                        History
                      </Button>
                      {offers(ENVIRONMENT_DELETE) && (
                        <Button
                          size="sm"
                          variant="ghost"
                          className="text-destructive"
                          onClick={() => setRemoval({ kind: "environment", environment })}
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
        {canPut && (
          <form
            onSubmit={addEnvironment}
            className="flex flex-wrap items-end gap-3 border-t border-border bg-panel p-3.5"
          >
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">New environment</span>
              <Input
                value={envName}
                onChange={(event) => setEnvName(event.target.value.toLowerCase())}
                placeholder="test"
                aria-invalid={envName !== "" && environmentNameProblem(envName) !== null}
                spellCheck={false}
                autoComplete="off"
                className="h-9 font-mono text-[13px]"
              />
            </label>
            <Button
              type="submit"
              variant="primary"
              className="h-9"
              disabled={!envName || environmentNameProblem(envName) !== null}
            >
              Create environment
            </Button>
            <p className="m-0 basis-full text-[11px] text-faint">
              {(envName && environmentNameProblem(envName)) ||
                "A new environment gives agents no access until you open it."}
            </p>
          </form>
        )}
      </Card>

      {historyOf && (
        <Card className="mt-3">
          <div className="border-b border-border px-3.5 py-2 text-xs font-semibold text-soft">
            History of {historyOf}
          </div>
          <EnvironmentHistory scope={scope} ownerId={ownerId} name={historyOf} />
        </Card>
      )}
      <EnvironmentChanges scope={scope} ownerId={ownerId} />

      <Card className="mt-3">
        {variables.data.variables.length === 0 ? (
          <Empty>No variable yet.</Empty>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[620px] border-collapse text-xs">
              <thead>
                <tr className="text-left text-[11px] font-semibold text-faint">
                  <th className="border-b border-row px-3.5 py-2 font-semibold">NAME</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">VALUE</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">ENVIRONMENT</th>
                  <th className="border-b border-row px-3.5 py-2">
                    <span className="sr-only">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {variables.data.variables.map((variable) => (
                  <tr key={`${variable.environment ?? ""}:${variable.name}`}>
                    <td className="border-b border-row px-3.5 py-2.5 font-mono text-foreground">
                      {variable.name}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5 font-mono break-all text-muted-foreground">
                      {variable.value}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5 text-muted-foreground">
                      {variable.environment ?? "base layer"}
                    </td>
                    <td className="border-b border-row px-3.5 py-2.5 text-right whitespace-nowrap">
                      {canSet && (
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => {
                            setVarName(variable.name);
                            setVarValue(variable.value);
                            setVarEnvironment(variable.environment ?? "");
                          }}
                        >
                          Edit
                        </Button>
                      )}
                      {offers(VARIABLE_DELETE) && (
                        <Button
                          size="sm"
                          variant="ghost"
                          className="text-destructive"
                          onClick={() => setRemoval({ kind: "variable", variable })}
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
        {canSet && (
          <form
            onSubmit={addVariable}
            className="grid items-end gap-3 border-t border-border bg-panel p-3.5 sm:grid-cols-[minmax(0,1.2fr)_minmax(0,1.6fr)_minmax(0,1fr)_auto]"
          >
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Variable</span>
              <Input
                value={varName}
                onChange={(event) => setVarName(event.target.value.toUpperCase())}
                placeholder="RUST_LOG"
                aria-invalid={varName !== "" && variableNameProblem(varName) !== null}
                spellCheck={false}
                autoComplete="off"
                className="h-9 font-mono text-[13px]"
              />
            </label>
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Value</span>
              <Input
                value={varValue}
                onChange={(event) => setVarValue(event.target.value)}
                autoComplete="off"
                className="h-9 font-mono text-[13px]"
              />
            </label>
            <label className="flex flex-col gap-1.5 text-xs text-soft">
              <span className="font-medium">Environment</span>
              <Select
                value={varEnvironment}
                onChange={(event) => setVarEnvironment(event.target.value)}
                className="h-9"
              >
                <option value="">base layer</option>
                {environments.data.environments.map((environment) => (
                  <option key={environment.name} value={environment.name}>
                    {environment.name}
                  </option>
                ))}
              </Select>
            </label>
            <Button
              type="submit"
              size="lg"
              variant="primary"
              className="h-9"
              disabled={!varName || variableNameProblem(varName) !== null}
            >
              Save variable
            </Button>
            <p className="m-0 text-[11px] text-faint sm:col-span-4">
              {(varName && variableNameProblem(varName)) ||
                "A variable is not secret: its value is shown here and in the logs."}
            </p>
          </form>
        )}
      </Card>

      <ConfirmUpdate
        spec={pending?.spec ?? ENVIRONMENT_PUT}
        title={pending?.title ?? ""}
        description="Agents holding a lease from now on receive the change."
        updates={pending?.updates ?? null}
        command={pending?.command ?? ""}
        confirmLabel="Save"
        send={(key) => (pending ? pending.send(key) : Promise.resolve())}
        onSent={() => {
          pending?.done();
          setPending(null);
          void refresh();
        }}
        onCancel={() => setPending(null)}
      />
      <OperationDialog
        open={removal !== null}
        onOpenChange={(open) => {
          if (!open) setRemoval(null);
        }}
        destructive
      >
        {(done) =>
          removal && (
            <Remove
              removal={removal}
              base={base}
              scope={scope}
              ownerId={ownerId}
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

function Remove({
  removal,
  base,
  scope,
  ownerId,
  onDone,
}: {
  removal: Removal;
  base: string;
  scope: SecretOwner;
  ownerId: string;
  onDone: () => void;
}) {
  const isEnvironment = removal.kind === "environment";
  const name = isEnvironment ? removal.environment.name : removal.variable.name;
  const environment = isEnvironment ? null : removal.variable.environment;
  const spec = isEnvironment ? ENVIRONMENT_DELETE : VARIABLE_DELETE;
  const [typed, setTyped] = useState("");
  const [key] = useState(() => newIdempotencyKey(spec.id));
  const path = isEnvironment
    ? `${base}/environments/${name}`
    : `${base}/variables/${encodeURIComponent(name)}${
        environment ? `?environment=${encodeURIComponent(environment)}` : ""
      }`;
  const remove = useMutation({
    mutationFn: () => api.delete(path, key),
    onSuccess: () => {
      toast.success(`${name} deleted`);
      onDone();
    },
  });
  return (
    <>
      <AlertDialogTitle>Delete {name}?</AlertDialogTitle>
      <AlertDialogDescription>
        {isEnvironment
          ? "Its variables go with it, and the values of its secrets leave the vault. Runners keep what they already read."
          : "Runners keep what they already read."}
      </AlertDialogDescription>
      <TypedConfirmation expected={name} value={typed} onChange={setTyped} />
      <CommandLine>
        {isEnvironment
          ? deleteEnvironmentCommand(scope, ownerId, name)
          : deleteVariableCommand(scope, ownerId, name, environment)}
      </CommandLine>
      <OperationError call={remove} />
      <OperationFooter
        call={remove}
        onConfirm={() => remove.mutate()}
        label={isEnvironment ? "Delete environment" : "Delete variable"}
        retryLabel="Retry delete"
        variant="danger-solid"
        disabled={typed !== name}
      />
    </>
  );
}
