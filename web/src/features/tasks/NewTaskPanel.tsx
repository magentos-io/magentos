/**
 * New task: a side panel of the Tasks screen that creates a task from an
 * issue of the repository's tracker, or from a description typed here.
 *
 * One click is one intent: `POST /v1/tasks`, then a `PUT` per requirement tag
 * and one for the dependency, each under a key derived from the intent's. A
 * retry sends them all again under the same keys, so what already landed is
 * replayed, not repeated; the form stays frozen until it succeeds or is
 * discarded.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ExternalLink, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { uuid } from "@/api/idempotency";
import {
  keys,
  scopes,
  useRepositories,
  useRepositoryHead,
  useTagsOf,
  useTasks,
  useTrackerIssues,
} from "@/api/queries";
import { CommandLine } from "@/components/operations/OperationDialog";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { Tag } from "@/components/ui/tag";
import { shortSha, taskLabel } from "@/domain/format";
import {
  createTaskRequest,
  dependencyCandidates,
  draftFromIssue,
  HIGHEST_PRIORITY,
  issueConflictHint,
  LOWEST_PRIORITY,
  type NewTaskDraft,
  newTaskCommands,
  newTaskProblem,
  parseRequirement,
  type Requirement,
  requirementLabel,
  type TaskSource,
  takersHint,
  withRequirement,
} from "@/domain/new-task";
import type { DocumentResponse } from "@/gen/DocumentResponse";
import { FLOW_START, TAG_SET, TASK_CREATE, TASK_DEPEND } from "@/gen/ops";
import type { TaskResponse } from "@/gen/TaskResponse";
import type { TrackerIssue } from "@/gen/TrackerIssue";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

const SOURCES = [
  { value: "issue", label: "From an issue" },
  { value: "blank", label: "Describe it" },
] as const satisfies readonly { value: TaskSource; label: string }[];

/** Keys of one intent: the create, then each follow-up, so a retry replays them. */
const intentKeys = (intent: string, draft: NewTaskDraft, flowName: string) => ({
  create: `web-${TASK_CREATE.id}-${intent}`,
  tag: (index: number) => `web-${TAG_SET.id}-${intent}-${index}`,
  depend: `web-${TASK_DEPEND.id}-${intent}`,
  flowKey: `web-${FLOW_START.id}-${intent}`,
  draft,
  flowName,
});

export function NewTaskPanel({ onClose }: { onClose: () => void }) {
  const { projectId, agents } = useWorkspace();
  const queryClient = useQueryClient();
  const repositories = useRepositories(projectId);
  const tasks = useTasks(projectId);
  const repoList = repositories.data?.repositories ?? [];

  const [source, setSource] = useState<TaskSource>("issue");
  const [repositoryId, setRepositoryId] = useState("");
  const [issue, setIssue] = useState<TrackerIssue | null>(null);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [priority, setPriority] = useState("0");
  const [baseMode, setBaseMode] = useState<"head" | "commit">("head");
  const [commit, setCommit] = useState("");
  const [requirements, setRequirements] = useState<readonly Requirement[]>([]);
  const [requirementText, setRequirementText] = useState("");
  const [requirementProblem, setRequirementProblem] = useState<string | null>(null);
  const [dependsOn, setDependsOn] = useState("");
  const [intent, setIntent] = useState(uuid);
  const [another, setAnother] = useState(false);
  // The flow the task runs under: the person's default until they choose.
  const [flow, setFlow] = useState<string | null>(null);
  const flows = useQuery({
    queryKey: ["flows", projectId],
    queryFn: ({ signal }) =>
      api.get<DocumentResponse[]>(
        "/v1/documents/flow",
        { scope: "project", id: projectId },
        signal,
      ),
    enabled: Boolean(projectId),
    retry: false,
  });
  const preferences = useQuery({
    queryKey: ["me", "preferences"],
    queryFn: ({ signal }) => api.get<DocumentResponse>("/v1/me/preferences", undefined, signal),
    retry: false,
  });
  const preferred = (preferences.data?.document as { default_flow?: string | null } | undefined)
    ?.default_flow;
  const flowNames = [
    ...new Set([
      ...(flows.data ?? []).filter((doc) => doc.status === "approved").map((doc) => doc.key.name),
      ...(preferred ? [preferred] : []),
    ]),
  ];
  const chosenFlow = flow ?? preferred ?? "";

  // The first repository is the usual one; a project with one has no choice to make.
  const firstRepository = repoList[0]?.id;
  useEffect(() => {
    if (!repositoryId && firstRepository) setRepositoryId(firstRepository);
  }, [repositoryId, firstRepository]);

  const head = useRepositoryHead(repositoryId || null);
  const tracker = head.data ?? null;
  const issues = useTrackerIssues(tracker?.connection_id ?? null, tracker?.target ?? null);
  const issueList = issues.data?.pages.flatMap((page) => page.items) ?? [];
  // A repository without a tracker has no issue to mirror: the task is described.
  const fromIssue = source === "issue" && !head.isError;

  const enabled = agents.filter((agent) => !agent.disabled_at);
  const agentTags = useTagsOf(
    "agent",
    enabled.map((agent) => agent.id),
  );
  const hint = takersHint(
    requirements,
    enabled.map((agent, index) => ({ name: agent.name, tags: agentTags[index]?.data?.tags })),
  );

  const baseSha = baseMode === "head" ? (tracker?.sha ?? "") : commit;
  const draft: NewTaskDraft = {
    repositoryId,
    title,
    description,
    priority,
    baseSha,
    issue: fromIssue && issue && tracker ? { connectionId: tracker.connection_id, issue } : null,
    requirements,
    dependsOn: dependsOn || null,
  };
  const problem = fromIssue && !issue ? "Pick the issue the task mirrors." : newTaskProblem(draft);

  const create = useMutation({
    mutationFn: async ({
      create,
      tag,
      depend,
      flowKey,
      flowName,
      draft,
    }: ReturnType<typeof intentKeys>) => {
      const task = await api.post<TaskResponse>("/v1/tasks", createTaskRequest(draft), create);
      for (const [index, requirement] of draft.requirements.entries()) {
        await api.put(
          `/v1/tags/task/${task.id}/${encodeURIComponent(requirement.key)}`,
          { value: requirement.value },
          tag(index),
        );
      }
      if (draft.dependsOn) {
        await api.put(`/v1/tasks/${task.id}/dependencies/${draft.dependsOn}`, undefined, depend);
      }
      if (flowName) {
        await api.post(`/v1/tasks/${task.id}/flow`, { flow: flowName }, flowKey);
      }
      return task;
    },
    onSuccess: (task) => {
      toast.success(`${taskLabel(task.id)} is ready`, {
        description: "The next agent that matches and asks for work takes it.",
      });
      void queryClient.invalidateQueries({ queryKey: scopes.tasks });
      void queryClient.invalidateQueries({ queryKey: keys.tags("task", task.id) });
      reset(another);
    },
  });
  const frozen = create.isPending || create.isError;

  /** A new intent: cleared for the next task, or closed. */
  function reset(keepOpen: boolean) {
    create.reset();
    setIntent(uuid());
    if (!keepOpen) {
      onClose();
      return;
    }
    setIssue(null);
    setTitle("");
    setDescription("");
    setPriority("0");
    setDependsOn("");
    setFlow(null);
  }

  const pickIssue = (picked: TrackerIssue) => {
    const text = draftFromIssue(picked);
    setIssue(picked);
    setTitle(text.title);
    setDescription(text.description);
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

  const submit = (keepOpen: boolean) => {
    setAnother(keepOpen);
    create.mutate(intentKeys(intent, draft, chosenFlow));
  };

  const failure =
    create.error instanceof ApiError && create.error.status === 409
      ? (issueConflictHint(create.error.message) ?? describeError(create.error))
      : create.error
        ? describeError(create.error)
        : null;

  const headProblem =
    head.error instanceof ApiError && head.error.code === "UNSUPPORTED_OPERATION"
      ? "This repository has no connection: give the base as a commit, and describe the task."
      : head.error
        ? `Its Git host could not be read: ${describeError(head.error)}`
        : null;

  return (
    <aside
      aria-label="New task"
      className="flex w-full flex-col gap-4 border-border bg-panel p-5 lg:w-[440px] lg:shrink-0 lg:border-l"
    >
      <div className="flex items-center justify-between">
        <h2 className="m-0 text-[15px] font-semibold">New task</h2>
        <Button variant="ghost" size="icon" aria-label="Close" onClick={onClose}>
          <X className="size-4" aria-hidden />
        </Button>
      </div>

      <Segmented
        label="Where the task comes from"
        value={fromIssue ? "issue" : "blank"}
        onValueChange={(next) => !frozen && setSource(next)}
        options={SOURCES}
        className="self-start"
      />

      <Field label="Repository" htmlFor="new-task-repository">
        <Select
          id="new-task-repository"
          value={repositoryId}
          disabled={frozen}
          onChange={(event) => {
            setRepositoryId(event.target.value);
            setIssue(null);
          }}
          className="h-[34px] w-full"
        >
          {repoList.length === 0 && <option value="">No repository in this project</option>}
          {repoList.map((repository) => (
            <option key={repository.id} value={repository.id}>
              {repository.name}
            </option>
          ))}
        </Select>
        {repositories.isSuccess && repoList.length === 0 && (
          <Help>
            Register one first, from <Link to="/connections">Connections</Link>.
          </Help>
        )}
        {headProblem && <Help tone="warn">{headProblem}</Help>}
      </Field>

      {fromIssue && (
        <IssuePicker
          target={tracker?.target ?? null}
          issues={issueList}
          picked={issue}
          onPick={frozen ? () => {} : pickIssue}
          loading={head.isPending || issues.isPending}
          error={issues.error}
          more={issues.hasNextPage ? () => void issues.fetchNextPage() : null}
          fetchingMore={issues.isFetchingNextPage}
        />
      )}

      {flowNames.length > 0 && (
        <Field label="Flow" htmlFor="new-task-flow">
          <Select
            id="new-task-flow"
            value={chosenFlow}
            disabled={frozen}
            onChange={(event) => setFlow(event.target.value)}
            className="h-[34px] w-full"
          >
            <option value="">No flow: one task</option>
            {flowNames.map((name) => (
              <option key={name} value={name}>
                {name}
                {name === preferred ? " (my default)" : ""}
              </option>
            ))}
          </Select>
          <Help>The flow starts on the task once it is created, and asks you at its gates.</Help>
        </Field>
      )}

      <Field label="Title" htmlFor="new-task-title">
        <Input
          id="new-task-title"
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          readOnly={frozen}
          className="h-[34px] bg-surface text-[13px]"
        />
      </Field>
      <Field label="Instructions for the agent" htmlFor="new-task-description">
        <textarea
          id="new-task-description"
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          readOnly={frozen}
          rows={6}
          placeholder="What to do, what done looks like, what not to touch."
          className="min-h-28 resize-y rounded-md border border-border bg-surface px-2.5 py-2 font-mono text-[12px] leading-[18px] text-foreground outline-none focus-visible:ring-1 focus-visible:ring-ring"
        />
      </Field>

      <div className="grid grid-cols-2 gap-3">
        <Field label="Base" htmlFor="new-task-base">
          <Select
            id="new-task-base"
            value={baseMode}
            disabled={frozen}
            onChange={(event) => setBaseMode(event.target.value as "head" | "commit")}
            className="h-[34px] w-full font-mono text-[12px]"
          >
            <option value="head" disabled={!tracker}>
              {tracker
                ? `${tracker.ref.replace(/^refs\/heads\//, "")} @ ${shortSha(tracker.sha)} (head)`
                : "head (unread)"}
            </option>
            <option value="commit">A commit…</option>
          </Select>
        </Field>
        <Field label="Depends on" htmlFor="new-task-depends">
          <Select
            id="new-task-depends"
            value={dependsOn}
            disabled={frozen}
            onChange={(event) => setDependsOn(event.target.value)}
            className="h-[34px] w-full"
          >
            <option value="">Nothing</option>
            {dependencyCandidates(tasks.data?.tasks ?? []).map((task) => (
              <option key={task.id} value={task.id}>
                {taskLabel(task.id)} · {task.title}
              </option>
            ))}
          </Select>
        </Field>
      </div>
      {(baseMode === "commit" || (!tracker && !head.isPending)) && (
        <Field label="Base commit" htmlFor="new-task-commit">
          <Input
            id="new-task-commit"
            value={commit}
            onChange={(event) => {
              setCommit(event.target.value);
              setBaseMode("commit");
            }}
            readOnly={frozen}
            placeholder="Full SHA, 40 or 64 hex"
            className="h-[34px] bg-surface font-mono text-[12px]"
          />
        </Field>
      )}

      <Field label="Requirements" htmlFor="new-task-requirement">
        <div className="flex min-h-[34px] flex-wrap items-center gap-1.5 rounded-md border border-border bg-surface px-1.5 py-1">
          {requirements.map((requirement) => (
            <Tag key={requirement.key} className="inline-flex items-center gap-1 font-mono">
              {requirementLabel(requirement)}
              {!frozen && (
                <button
                  type="button"
                  aria-label={`Remove ${requirementLabel(requirement)}`}
                  onClick={() =>
                    setRequirements((list) => list.filter((item) => item.key !== requirement.key))
                  }
                  className="cursor-pointer border-0 bg-transparent p-0 text-faint hover:text-foreground"
                >
                  <X className="size-3" aria-hidden />
                </button>
              )}
            </Tag>
          ))}
          <input
            id="new-task-requirement"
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
            placeholder="requires.key=value"
            className="min-w-[120px] flex-1 border-0 bg-transparent font-mono text-[12px] text-foreground outline-none"
          />
        </div>
        <Help tone={requirementProblem ? "error" : undefined}>{requirementProblem ?? hint}</Help>
      </Field>

      <Field
        label={`Priority (${LOWEST_PRIORITY} to ${HIGHEST_PRIORITY})`}
        htmlFor="new-task-priority"
      >
        <Input
          id="new-task-priority"
          type="number"
          min={LOWEST_PRIORITY}
          max={HIGHEST_PRIORITY}
          step={1}
          inputMode="numeric"
          value={priority}
          onChange={(event) => setPriority(event.target.value)}
          readOnly={frozen}
          className="h-[34px] w-24 bg-surface font-mono text-[13px]"
        />
      </Field>

      <div className="mt-auto flex flex-col gap-2.5 pt-2">
        <CommandLine>{newTaskCommands(draft).join(" && ")}</CommandLine>
        {(failure || problem) && (
          <p
            role="alert"
            className={cn("m-0 text-xs", failure ? "text-destructive" : "text-faint")}
          >
            {failure ?? problem}
          </p>
        )}
        {create.isError ? (
          <div className="flex gap-2.5">
            <Button
              variant="primary"
              size="lg"
              className="flex-1"
              onClick={() => create.mutate(intentKeys(intent, draft, chosenFlow))}
            >
              Retry
            </Button>
            <Button size="lg" onClick={() => reset(true)}>
              Discard and edit
            </Button>
          </div>
        ) : (
          <div className="flex gap-2.5">
            <Button
              variant="primary"
              size="lg"
              className="flex-1"
              disabled={problem !== null || (create.isPending && another)}
              loading={create.isPending && !another}
              onClick={() => submit(false)}
            >
              {create.isPending && !another ? "Creating…" : "Create ready task"}
            </Button>
            <Button
              size="lg"
              disabled={problem !== null || (create.isPending && !another)}
              loading={create.isPending && another}
              onClick={() => submit(true)}
            >
              {create.isPending && another ? "Creating…" : "Create & another"}
            </Button>
          </div>
        )}
        <span className="text-center font-mono text-[11px] text-faint">
          POST /v1/tasks · Idempotency-Key
        </span>
      </div>
    </aside>
  );
}

function IssuePicker({
  target,
  issues,
  picked,
  onPick,
  loading,
  error,
  more,
  fetchingMore,
}: {
  target: string | null;
  issues: readonly TrackerIssue[];
  picked: TrackerIssue | null;
  onPick: (issue: TrackerIssue) => void;
  loading: boolean;
  error: Error | null;
  more: (() => void) | null;
  fetchingMore: boolean;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-xs text-soft">Open issues{target ? ` in ${target}` : ""}</span>
      <div className="max-h-64 overflow-y-auto rounded-md border border-border">
        {loading ? (
          <p className="m-0 px-3 py-2.5 text-xs text-faint">Reading the tracker…</p>
        ) : error ? (
          <p role="alert" className="m-0 px-3 py-2.5 text-xs text-destructive">
            {describeError(error)}
          </p>
        ) : issues.length === 0 ? (
          <p className="m-0 px-3 py-2.5 text-xs text-faint">
            No open issue: describe the task instead.
          </p>
        ) : (
          issues.map((item) => {
            const on = picked?.external_id === item.external_id;
            return (
              <button
                key={item.external_id}
                type="button"
                aria-pressed={on}
                onClick={() => onPick(item)}
                className={cn(
                  "flex min-h-11 w-full cursor-pointer items-center gap-2.5 border-0 border-b border-border bg-transparent px-3 py-2 text-left font-[inherit] text-[13px] text-foreground last:border-b-0 hover:bg-surface-2",
                  on && "bg-surface-2",
                )}
              >
                <span className="w-12 flex-none font-mono text-[11.5px] text-faint">
                  {item.external_id.replace(/^.*(#\d+)$/, "$1")}
                </span>
                <span className="min-w-0 flex-1 truncate">{item.title}</span>
                {item.url && on && (
                  <a
                    href={item.url}
                    target="_blank"
                    rel="noreferrer"
                    aria-label="Open the issue"
                    onClick={(event) => event.stopPropagation()}
                    className="text-faint hover:text-foreground"
                  >
                    <ExternalLink className="size-3.5" aria-hidden />
                  </a>
                )}
              </button>
            );
          })
        )}
        {more && (
          <button
            type="button"
            onClick={more}
            disabled={fetchingMore}
            className="w-full cursor-pointer border-0 bg-transparent px-3 py-2 text-xs text-muted-foreground hover:bg-surface-2"
          >
            {fetchingMore ? "Reading…" : "More issues"}
          </button>
        )}
      </div>
      <Help>
        The task mirrors the issue: closing the issue closes nothing here, and the change links back
        to it. One issue feeds one task.
      </Help>
    </div>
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

function Help({ children, tone }: { children: ReactNode; tone?: "warn" | "error" }) {
  return (
    <p
      className={cn(
        "m-0 text-[11.5px] leading-[17px]",
        tone === "error"
          ? "text-destructive"
          : tone === "warn"
            ? "text-status-stale"
            : "text-faint",
      )}
    >
      {children}
    </p>
  );
}
