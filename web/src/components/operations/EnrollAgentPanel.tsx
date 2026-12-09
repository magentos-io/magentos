/**
 * Enroll an agent: a side panel of the Agents screen and of the organization's
 * home, what `magentos agents enroll` does from the console. It reuses the project's agent of that name
 * or registers one with its requirement tags, issues it a token that
 * expires, and shows the files to paste for the runner or an MCP harness.
 *
 * One click is one intent: the create, a `PUT` per tag, then the token, each
 * under a key derived from the intent's. A retry sends them again under the
 * same keys, so what already landed is replayed, not repeated. The token's
 * secret comes only in the first answer: a lost one is lost for good, and the
 * panel says to revoke the token and enroll again.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { type ReactNode, useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { uuid } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { FileTabs, issueKey } from "@/components/operations/AgentToken";
import { CommandLine } from "@/components/operations/OperationDialog";
import { TagEditor } from "@/components/operations/TagEditor";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { Tag } from "@/components/ui/tag";
import { enrollCommand } from "@/domain/commands";
import {
  CONNECTIONS,
  type Connection,
  enrolledFiles,
  HARNESS_PRESETS,
  isFileName,
  runHint,
  TOKEN_LIFETIMES,
} from "@/domain/enroll";
import {
  parseRequirement,
  type Requirement,
  requirementLabel,
  withRequirement,
} from "@/domain/new-task";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AgentTokenResponse } from "@/gen/AgentTokenResponse";
import { TAG_SET } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

/** Longest agent name, harness, or model the API accepts. */
const LONGEST = 100;
const AGENT_CREATE = "io.magentos.agent.create";
const TOKEN_ISSUE = "io.magentos.agent.token.issue";

type Enrolled = { agent: AgentResponse; token: AgentTokenResponse; connection: Connection };

type Intent = {
  projectId: string;
  existing: AgentResponse | undefined;
  name: string;
  harness: string;
  model: string;
  requirements: readonly Requirement[];
  seconds: number | null;
  connection: Connection;
};

const intentKeys = (intent: string) => ({
  create: `web-${AGENT_CREATE}-${intent}`,
  tag: (index: number) => `web-${TAG_SET.id}-${intent}-${index}`,
  token: `web-${TOKEN_ISSUE}-${intent}`,
});

export function EnrollAgentPanel({
  projects,
  agentsOf,
  initial,
  onClose,
}: {
  /** Projects an agent can be enrolled in. */
  projects: readonly ProjectResponse[];
  /** The agents of a project, to reuse one of the same name. */
  agentsOf: (projectId: string) => readonly AgentResponse[];
  /** The project and agent to start from: a new token for an existing agent. */
  initial: { projectId: string; name?: string };
  onClose: () => void;
}) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const [projectId, setProjectId] = useState(initial.projectId);
  const [name, setName] = useState(initial.name ?? "");
  const [connection, setConnection] = useState<Connection>("runner");
  const [harness, setHarness] = useState<string>(HARNESS_PRESETS[0]);
  const [model, setModel] = useState("");
  const [requirements, setRequirements] = useState<readonly Requirement[]>([]);
  const [requirementText, setRequirementText] = useState("");
  const [requirementProblem, setRequirementProblem] = useState<string | null>(null);
  const [lifetime, setLifetime] = useState<(typeof TOKEN_LIFETIMES)[number]>(TOKEN_LIFETIMES[1]);
  const [intent, setIntent] = useState(uuid);

  const trimmed = name.trim();
  const existing = agentsOf(projectId).find((agent) => agent.name === trimmed);
  const shownHarness = existing ? (existing.harness ?? "") : harness;
  const shownModel = existing ? (existing.model ?? "") : model;
  const canTag = offers(TAG_SET);

  const problem =
    projectId === ""
      ? "Pick the project the agent works in."
      : trimmed === ""
        ? "Name the agent, such as claude-runner-1."
        : [trimmed, harness.trim(), model.trim()].some((text) => [...text].length > LONGEST)
          ? `Names, harnesses, and models hold at most ${LONGEST} characters.`
          : connection === "runner" && !isFileName(trimmed)
            ? "The runner names a file after the agent: letters, digits, ., _, and - only."
            : existing?.disabled_at
              ? `${existing.name} is disabled; enroll another name.`
              : connection === "runner" && !shownHarness.trim()
                ? existing
                  ? `${existing.name} declares no harness for the runner to start: run it over MCP, or enroll another name.`
                  : "The runner starts the harness the agent declares: name one."
                : null;

  const enroll = useMutation({
    mutationFn: async ({
      keys: k,
      draft,
    }: {
      keys: ReturnType<typeof intentKeys>;
      draft: Intent;
    }) => {
      const agent =
        draft.existing ??
        (await api.post<AgentResponse>(
          `/v1/projects/${draft.projectId}/agents`,
          {
            name: draft.name,
            harness: draft.harness || undefined,
            model: draft.model || undefined,
          },
          k.create,
        ));
      if (!draft.existing) {
        for (const [index, requirement] of draft.requirements.entries()) {
          await api.put(
            `/v1/tags/agent/${agent.id}/${encodeURIComponent(requirement.key)}`,
            { value: requirement.value },
            k.tag(index),
          );
        }
      }
      const token = await issueKey(agent.id, draft.seconds, k.token);
      return { agent, token, connection: draft.connection } satisfies Enrolled;
    },
    onSuccess: ({ agent }) => {
      toast.success(`${agent.name} is enrolled`);
      void queryClient.invalidateQueries({ queryKey: keys.agents(agent.project_id) });
      void queryClient.invalidateQueries({ queryKey: keys.agentTokens(agent.id) });
      void queryClient.invalidateQueries({ queryKey: keys.tags("agent", agent.id) });
    },
  });
  // A retry repeats the same requests under the same keys: they cannot change.
  const frozen = enroll.isPending || enroll.isError;

  const submit = () =>
    enroll.mutate({
      keys: intentKeys(intent),
      draft: {
        projectId,
        existing,
        name: trimmed,
        harness: harness.trim(),
        model: model.trim(),
        requirements: canTag ? requirements : [],
        seconds: lifetime.seconds,
        connection,
      },
    });

  /** A new intent, with the form as it was, to enroll another agent. */
  const restart = () => {
    enroll.reset();
    setIntent(uuid());
    setName("");
    setRequirements([]);
  };

  const addRequirement = () => {
    if (!requirementText.trim()) return;
    const parsed = parseRequirement(requirementText);
    if (typeof parsed === "string") {
      setRequirementProblem(parsed);
      return;
    }
    setRequirements((list) => withRequirement(list, parsed));
    setRequirementText("");
    setRequirementProblem(null);
  };

  return (
    <aside
      aria-label="Enroll an agent"
      className="flex w-full flex-col gap-4 border-border bg-panel p-5 lg:w-[440px] lg:shrink-0 lg:border-l"
    >
      <div className="flex items-center justify-between">
        <h2 className="m-0 text-[15px] font-semibold">
          {existing && !enroll.data ? `New token for ${existing.name}` : "Enroll an agent"}
        </h2>
        <Button variant="ghost" size="icon" aria-label="Close" onClick={onClose}>
          <X className="size-4" aria-hidden />
        </Button>
      </div>

      {enroll.data ? (
        <EnrolledFiles {...enroll.data} onAnother={restart} onDone={onClose} />
      ) : (
        <>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="Name" htmlFor="enroll-name">
              <Input
                id="enroll-name"
                value={name}
                onChange={(event) => setName(event.target.value)}
                readOnly={frozen}
                placeholder="claude-runner-1"
                className="h-[34px] bg-surface font-mono text-[13px]"
              />
            </Field>
            <Field label="Project" htmlFor="enroll-project">
              <Select
                id="enroll-project"
                value={projectId}
                disabled={frozen}
                onChange={(event) => setProjectId(event.target.value)}
                className="h-[34px] w-full"
              >
                {projects.length === 0 && <option value="">No project yet</option>}
                {projects.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))}
              </Select>
            </Field>
          </div>
          {existing && !existing.disabled_at && (
            <Help>
              {existing.name} exists in this project: it gets a new token, and its profile and tags
              stay as they are.
            </Help>
          )}

          <div className="flex flex-col gap-1.5">
            <span className="text-xs text-soft">Runs through</span>
            <Segmented
              label="Runs through"
              value={connection}
              onValueChange={(next) => !frozen && setConnection(next)}
              options={CONNECTIONS}
              className="self-start"
            />
            <Help>
              {connection === "runner"
                ? "The runner claims tasks, runs the harness in a worktree without a Magentos token, runs the checks, and proposes."
                : "The harness drives the MCP tools itself: it claims, renews, and proposes."}
            </Help>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Field label="Harness" htmlFor="enroll-harness">
              <Input
                id="enroll-harness"
                list="enroll-harness-presets"
                value={shownHarness}
                onChange={(event) => setHarness(event.target.value)}
                readOnly={frozen || existing !== undefined}
                placeholder="claude-code"
                className="h-[34px] bg-surface font-mono text-[12.5px]"
              />
              <datalist id="enroll-harness-presets">
                {HARNESS_PRESETS.map((preset) => (
                  <option key={preset} value={preset} />
                ))}
              </datalist>
            </Field>
            <Field label="Model (optional)" htmlFor="enroll-model">
              <Input
                id="enroll-model"
                value={shownModel}
                onChange={(event) => setModel(event.target.value)}
                readOnly={frozen || existing !== undefined}
                placeholder="claude-sonnet-5-5"
                className="h-[34px] bg-surface font-mono text-[12.5px]"
              />
            </Field>
          </div>

          {canTag && (
            <Field label="Requirement tags it matches" htmlFor="enroll-requirement">
              {existing ? (
                <TagEditor resource="agent" id={existing.id} />
              ) : (
                <div className="flex min-h-[34px] flex-wrap items-center gap-1.5 rounded-md border border-border bg-surface px-1.5 py-1">
                  {requirements.map((requirement) => (
                    <Tag key={requirement.key} className="inline-flex items-center gap-1 font-mono">
                      {requirementLabel(requirement)}
                      {!frozen && (
                        <button
                          type="button"
                          aria-label={`Remove ${requirementLabel(requirement)}`}
                          onClick={() =>
                            setRequirements((list) =>
                              list.filter((item) => item.key !== requirement.key),
                            )
                          }
                          className="cursor-pointer border-0 bg-transparent p-0 text-faint hover:text-foreground"
                        >
                          <X className="size-3" aria-hidden />
                        </button>
                      )}
                    </Tag>
                  ))}
                  <input
                    id="enroll-requirement"
                    value={requirementText}
                    readOnly={frozen}
                    onChange={(event) => {
                      setRequirementText(event.target.value);
                      setRequirementProblem(null);
                    }}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === ",") {
                        event.preventDefault();
                        addRequirement();
                      }
                    }}
                    onBlur={addRequirement}
                    placeholder="requires.lang=rust"
                    className="min-w-[120px] flex-1 border-0 bg-transparent font-mono text-[12px] text-foreground outline-none"
                  />
                </div>
              )}
              <Help tone={requirementProblem ? "error" : undefined}>
                {requirementProblem ?? (
                  <>
                    A task tagged <span className="font-mono">requires.*</span> goes only to agents
                    carrying the same tag.
                  </>
                )}
              </Help>
            </Field>
          )}

          <Field label="Token lifetime" htmlFor="enroll-lifetime">
            <Select
              id="enroll-lifetime"
              value={lifetime.ttl}
              disabled={frozen}
              onChange={(event) =>
                setLifetime(
                  TOKEN_LIFETIMES.find((option) => option.ttl === event.target.value) ??
                    TOKEN_LIFETIMES[1],
                )
              }
              className="h-[34px] w-40"
            >
              {TOKEN_LIFETIMES.map((option) => (
                <option key={option.ttl} value={option.ttl}>
                  {option.label}
                </option>
              ))}
            </Select>
            <Help>The token stops working on its own; enroll again for a new one.</Help>
          </Field>

          <div className="mt-auto flex flex-col gap-2.5 pt-2">
            {projectId && (
              <CommandLine>
                {enrollCommand(projectId, {
                  name: trimmed || "<name>",
                  harness: existing ? undefined : harness.trim() || undefined,
                  model: existing ? undefined : model.trim() || undefined,
                  ttl: lifetime.ttl,
                })}
              </CommandLine>
            )}
            {(enroll.error || problem) && (
              <p
                role="alert"
                className={cn("m-0 text-xs", enroll.error ? "text-destructive" : "text-faint")}
              >
                {enroll.error ? describeError(enroll.error) : problem}
              </p>
            )}
            {enroll.isError ? (
              <div className="flex gap-2.5">
                <Button variant="primary" className="h-8 flex-1 justify-center" onClick={submit}>
                  Retry enrolment
                </Button>
                <Button
                  className="h-8"
                  onClick={() => {
                    enroll.reset();
                    setIntent(uuid());
                  }}
                >
                  Discard and edit
                </Button>
              </div>
            ) : (
              <Button
                variant="primary"
                className="h-8 justify-center"
                disabled={problem !== null || enroll.isPending}
                onClick={submit}
              >
                {enroll.isPending
                  ? "Enrolling…"
                  : existing
                    ? "Create a token"
                    : "Enroll and create token"}
              </Button>
            )}
          </div>
        </>
      )}
    </aside>
  );
}

/** The files to paste, shown once: the secret cannot be read again. */
function EnrolledFiles({
  agent,
  token,
  connection,
  onAnother,
  onDone,
}: Enrolled & { onAnother: () => void; onDone: () => void }) {
  if (!token.token) {
    return (
      <>
        <p role="alert" className="m-0 text-[13px] text-destructive">
          Token {token.prefix}… was issued to {agent.name}, but its answer did not arrive, and
          Magentos shows a secret only once. Revoke it, then enroll again.
        </p>
        <Button className="h-8 justify-center" onClick={onDone}>
          Close
        </Button>
      </>
    );
  }
  const files = enrolledFiles(
    connection,
    agent,
    { token: token.token, expires_at: token.expires_at },
    window.location.origin,
  );
  return (
    <>
      <p className="m-0 rounded-lg border border-status-validating/40 bg-status-validating/10 px-3.5 py-2.5 text-xs leading-[18px] text-status-validating">
        Shown once: copy these files into the working copy now. Magentos keeps only the token's
        hash.
        {token.expires_at &&
          ` The token works until ${new Date(token.expires_at).toLocaleString()}.`}
      </p>
      <FileTabs files={files} />
      <Help>{runHint(connection)}</Help>
      <div className="mt-auto flex gap-2.5 pt-2">
        <Button variant="primary" className="h-8 flex-1 justify-center" onClick={onDone}>
          Done
        </Button>
        <Button className="h-8" onClick={onAnother}>
          Enroll another
        </Button>
      </div>
    </>
  );
}

function Field({
  label,
  htmlFor,
  children,
}: {
  label: string;
  htmlFor: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={htmlFor} className="text-xs text-soft">
        {label}
      </label>
      {children}
    </div>
  );
}

function Help({ children, tone }: { children: ReactNode; tone?: "error" }) {
  return (
    <p
      className={cn(
        "m-0 text-[11.5px] leading-[17px]",
        tone === "error" ? "text-destructive" : "text-faint",
      )}
    >
      {children}
    </p>
  );
}
