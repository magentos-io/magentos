/**
 * The setup wizard (`/setup`): an organization, its GitHub connection, a
 * first project with repositories, and an enrolled agent, one step at a
 * time. The rules are in `domain/setup.ts`; every request is one the CLI
 * makes too, shown under each step.
 *
 * Each request keeps one idempotency key per intent (what it creates and with
 * which name), so a retry after a lost answer creates nothing twice. What
 * exists is kept in the tab's storage, because connecting GitHub leaves the
 * console and comes back through `/oauth/callback`.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Check, Minus, Plug, Plus } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { toast } from "sonner";
import { api, describeError, request } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import {
  keys,
  scopes,
  useAgents,
  useConnections,
  useDiscoveredRepositories,
  useOrganizations,
  useRepositories,
} from "@/api/queries";
import { getStoredSetup, setStoredSetup } from "@/api/session";
import { issueKey, Snippet } from "@/components/operations/AgentToken";
import { CommandLine } from "@/components/operations/OperationDialog";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { isWebUrl, remoteKey, remoteOf } from "@/domain/code";
import { envFile, mcpConfig, TOKEN_LIFETIMES } from "@/domain/enroll";
import { MAX_REQUIRED_APPROVALS, MERGE_METHODS, type MergeMethod } from "@/domain/project-settings";
import {
  approvalHint,
  NO_PROGRESS,
  nameProblem,
  parseProgress,
  SETUP_DONE,
  SETUP_STEPS,
  type SetupProgress,
  setupCommand,
  setupTree,
} from "@/domain/setup";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AgentTokenResponse } from "@/gen/AgentTokenResponse";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import { CATALOG_CREATE, REPOSITORY_UPDATE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { RepositoryResponse } from "@/gen/RepositoryResponse";
import type { StartOAuthConnectionRequest } from "@/gen/StartOAuthConnectionRequest";
import type { StartOAuthConnectionResponse } from "@/gen/StartOAuthConnectionResponse";
import type { TrackerContainer } from "@/gen/TrackerContainer";
import { cn } from "@/lib/utils";
import { AGENT_MANAGE, CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const AGENT_CREATE = "io.magentos.agent.create";
const TOKEN_ISSUE = "io.magentos.agent.token.issue";

/** One key per intent, kept while the page is open. */
function useIntentKeys() {
  const [store] = useState(() => new Map<string, string>());
  return (operation: string, intent: string) => {
    const id = `${operation}\u0000${intent}`;
    let key = store.get(id);
    if (!key) {
      key = newIdempotencyKey(operation);
      store.set(id, key);
    }
    return key;
  };
}
type KeyFor = ReturnType<typeof useIntentKeys>;

type Lifetime = (typeof TOKEN_LIFETIMES)[number];
type Enrolled = { agent: AgentResponse; token: AgentTokenResponse };

export function SetupPage() {
  const { can, allProjects, setOrganization, setProject } = useWorkspace();
  const queryClient = useQueryClient();
  const allowed = can(CATALOG_MANAGE) && can(AGENT_MANAGE);
  const organizations = useOrganizations(allowed);
  const connections = useConnections(allowed);
  const keyFor = useIntentKeys();

  const [progress, setProgress] = useState<SetupProgress>(() => parseProgress(getStoredSetup()));
  const save = (next: SetupProgress) => {
    setProgress(next);
    setStoredSetup(next.step >= SETUP_DONE ? null : JSON.stringify(next));
  };

  const organization =
    organizations.data?.organizations.find(({ id }) => id === progress.organizationId) ?? null;
  const project = allProjects.find(({ id }) => id === progress.projectId) ?? null;
  // Progress naming an organization that is gone (deleted, or another
  // deployment's) starts over. Not while the list refetches: right after the
  // creation it is stale and does not name the new organization yet.
  const lost =
    organizations.isSuccess &&
    !organizations.isFetching &&
    progress.organizationId !== null &&
    !organization;
  useEffect(() => {
    if (lost) {
      setProgress(NO_PROGRESS);
      setStoredSetup(null);
    }
  }, [lost]);
  // Back from GitHub: the callback has returned here once, which is all the flag is for.
  useEffect(() => {
    if (progress.awaitingGithub) save({ ...progress, awaitingGithub: false });
  });

  const [organizationName, setOrganizationName] = useState("");
  const [connectionName, setConnectionName] = useState("github");
  const [projectName, setProjectName] = useState("");
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [approvals, setApprovals] = useState(1);
  const [merge, setMerge] = useState<MergeMethod>("squash");
  const [agentName, setAgentName] = useState("claude-runner-1");
  const [lifetime, setLifetime] = useState<Lifetime>(TOKEN_LIFETIMES[1]);
  const [enrolled, setEnrolled] = useState<Enrolled | null>(null);

  // The newest active GitHub connection the organization owns.
  const connection =
    (connections.data?.connections ?? [])
      .filter(
        (candidate) =>
          candidate.owner.owner_type === "organization" &&
          candidate.owner.owner_id === organization?.id &&
          candidate.provider === "github" &&
          candidate.status === "active",
      )
      .at(-1) ?? null;
  // Shared with the project step, which lists them.
  const found = useDiscoveredRepositories(connection?.id ?? "", connection !== null);
  const discovered = found.data?.pages.flatMap((page) => page.items) ?? [];

  if (!allowed) {
    return (
      <div className="px-[22px] py-6">
        <Empty>
          Setting up an organization needs the operator token or an administrator: it creates the
          organization, its connection and project, and an agent.
        </Empty>
      </div>
    );
  }

  const step = progress.step;
  const reachable = (index: number) =>
    index === 0 || (index <= 2 && organization !== null) || (index === 3 && project !== null);

  const command = setupCommand(step, {
    organizationName: organization?.name ?? organizationName,
    organizationId: organization?.id ?? null,
    connectionName: connection?.name ?? connectionName,
    projectName: project?.name ?? projectName,
    projectId: project?.id ?? null,
    agentName,
    ttl: lifetime.ttl,
  });

  const tree = setupTree({
    organization: { name: organization?.name ?? organizationName, created: organization !== null },
    connection:
      progress.skippedConnection && !connection
        ? null
        : { name: connection?.name ?? connectionName, created: connection !== null },
    project: { name: project?.name ?? projectName, created: project !== null },
    repositories: discovered
      .filter((item) => picked.has(item.target))
      .map((item) => ({ name: item.target, created: project !== null })),
    agent: { name: enrolled?.agent.name ?? agentName, created: enrolled !== null },
  });

  return (
    <div className="flex min-h-full flex-col">
      <header className="flex flex-wrap items-center justify-between gap-4 border-b border-border px-[22px] pt-[18px] pb-4">
        <div className="min-w-0">
          <div className="mb-1 text-xs text-muted-foreground">Set up your workspace</div>
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">
            {organization?.name ?? "New organization"}
          </h1>
        </div>
        <div className="flex items-center gap-4 text-xs text-muted-foreground">
          {step < SETUP_DONE && (
            <span>
              Step {step + 1} of {SETUP_STEPS.length}
            </span>
          )}
          <Link to="/organization" className="text-muted-foreground underline">
            Skip: I'll do it later
          </Link>
        </div>
      </header>

      <div className="flex flex-1 flex-wrap">
        <nav
          aria-label="Setup steps"
          className="w-full border-border px-[22px] py-6 lg:w-[260px] lg:flex-none lg:border-r"
        >
          <ol className="m-0 flex list-none flex-col gap-1 p-0">
            {SETUP_STEPS.map((meta, index) => {
              const done = index < step;
              const current = index === step;
              return (
                <li key={meta.label}>
                  <button
                    type="button"
                    disabled={!reachable(index) || step === SETUP_DONE}
                    aria-current={current ? "step" : undefined}
                    onClick={() => save({ ...progress, step: index })}
                    className={cn(
                      "flex min-h-11 w-full cursor-pointer items-start gap-3 rounded-lg border-0 bg-transparent px-3 py-2.5 text-left font-[inherit] text-foreground disabled:cursor-default",
                      current && "bg-surface-2",
                    )}
                  >
                    <span
                      className={cn(
                        "flex size-6 flex-none items-center justify-center rounded-full text-[12px] font-semibold",
                        done
                          ? "bg-status-done text-primary-foreground"
                          : current
                            ? "bg-primary text-primary-foreground"
                            : "border border-border-strong text-muted-foreground",
                      )}
                    >
                      {done ? <Check className="size-3.5" aria-label="done" /> : index + 1}
                    </span>
                    <span className="flex flex-col gap-0.5">
                      <span
                        className={cn(
                          "text-[13px]",
                          current ? "font-semibold" : "font-medium",
                          !current && !done && "text-soft",
                        )}
                      >
                        {meta.label}
                      </span>
                      <span className="text-xs text-muted-foreground">{meta.hint}</span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ol>
          <p className="mt-6 mb-0 rounded-lg border border-border bg-panel p-3 text-xs leading-[18px] text-soft">
            Every step is also a CLI command. Each shows the one it runs, so the next organization
            can be scripted.
          </p>
        </nav>

        <main className="min-w-0 flex-[999_1_480px] px-[22px] py-6 lg:px-10">
          <div className="flex max-w-[620px] flex-col">
            {step === 0 && (
              <OrganizationStep
                organization={organization}
                name={organizationName}
                onName={setOrganizationName}
                keyFor={keyFor}
                command={command}
                onCreated={(created) => {
                  void queryClient.invalidateQueries({ queryKey: scopes.organizations });
                  setOrganization(created.id);
                  save({ ...progress, organizationId: created.id, step: 1 });
                }}
                onNext={() => save({ ...progress, step: 1 })}
              />
            )}
            {step === 1 && organization && (
              <ConnectionStep
                organization={organization}
                connection={connection}
                loading={connections.isPending}
                name={connectionName}
                onName={setConnectionName}
                command={command}
                onLeave={() => save({ ...progress, step: 1, awaitingGithub: true })}
                onBack={() => save({ ...progress, step: 0 })}
                onNext={(skipped) => save({ ...progress, skippedConnection: skipped, step: 2 })}
              />
            )}
            {step === 2 && organization && (
              <ProjectStep
                organization={organization}
                project={project}
                connection={connection}
                name={projectName}
                onName={setProjectName}
                picked={picked}
                onPicked={setPicked}
                approvals={approvals}
                onApprovals={setApprovals}
                merge={merge}
                onMerge={setMerge}
                keyFor={keyFor}
                command={command}
                onProject={(created) => {
                  void queryClient.invalidateQueries({ queryKey: scopes.projects });
                  setProject(created.id);
                  save({ ...progress, projectId: created.id, step: 2 });
                }}
                onBack={() => save({ ...progress, step: 1 })}
                onNext={(created) => {
                  void queryClient.invalidateQueries({ queryKey: scopes.repositories });
                  save({ ...progress, projectId: created.id, step: 3 });
                }}
              />
            )}
            {step === 3 && project && (
              <AgentStep
                project={project}
                name={agentName}
                onName={setAgentName}
                lifetime={lifetime}
                onLifetime={setLifetime}
                enrolled={enrolled}
                onEnrolled={setEnrolled}
                keyFor={keyFor}
                command={command}
                onBack={() => save({ ...progress, step: 2 })}
                onNext={() => save({ ...progress, step: SETUP_DONE })}
              />
            )}
            {step === SETUP_DONE && (
              <Done
                name={organization?.name ?? "The organization"}
                onRestart={() => {
                  setEnrolled(null);
                  setOrganizationName("");
                  setProjectName("");
                  setPicked(new Set());
                  save(NO_PROGRESS);
                }}
              />
            )}
          </div>
        </main>

        <aside
          aria-label="What the setup creates"
          className="w-full border-border bg-panel px-[22px] py-6 xl:w-[300px] xl:flex-none xl:border-l"
        >
          <p className="mt-0 mb-3 text-[11px] font-semibold tracking-[0.06em] text-muted-foreground uppercase">
            {step === SETUP_DONE ? "Created" : "Will be created"}
          </p>
          <ul className="m-0 flex list-none flex-col p-0 text-[13px]">
            {tree.map((node) => (
              <li
                key={`${node.kind}:${node.name}`}
                className={cn("flex items-start gap-2.5 py-1.5", !node.created && "opacity-50")}
                style={{ paddingLeft: node.depth * 18 }}
              >
                <span
                  aria-hidden
                  className={cn(
                    "mt-[5px] size-2 flex-none rounded-[2px]",
                    node.created ? "bg-primary" : "bg-border-strong",
                  )}
                />
                <span className="flex min-w-0 flex-col gap-0.5">
                  <span className="truncate text-foreground">{node.name}</span>
                  <span className="font-mono text-[11px] text-faint">
                    {node.kind}
                    {node.created ? "" : " · to create"}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </aside>
      </div>
    </div>
  );
}

function StepHeading({
  eyebrow,
  title,
  children,
}: {
  eyebrow: string;
  title: string;
  children: ReactNode;
}) {
  return (
    <>
      <p className="m-0 mb-1.5 text-xs font-medium text-primary">{eyebrow}</p>
      <h2 className="m-0 mb-2 text-[22px] font-semibold tracking-[-0.02em]">{title}</h2>
      <p className="m-0 mb-6 text-[13px] leading-5 text-soft">{children}</p>
    </>
  );
}

/** The command line, the error if any, and the buttons under each step. */
function StepFooter({
  command,
  error,
  onBack,
  children,
}: {
  command: string | null;
  error?: unknown;
  onBack?: () => void;
  children: ReactNode;
}) {
  return (
    <div className="mt-8 flex flex-col gap-3 border-t border-border pt-4">
      {error ? (
        <p role="alert" className="m-0 text-xs text-destructive">
          {describeError(error)}
        </p>
      ) : null}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 flex-1">{command && <CommandLine>{command}</CommandLine>}</div>
        <div className="flex gap-2">
          {onBack && (
            <Button size="lg" onClick={onBack}>
              Back
            </Button>
          )}
          {children}
        </div>
      </div>
    </div>
  );
}

function TextField({
  id,
  label,
  value,
  onChange,
  readOnly,
  problem,
  help,
}: {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  readOnly?: boolean;
  problem?: string | null;
  help?: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-xs font-medium text-soft">
        {label}
      </label>
      <Input
        id={id}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        readOnly={readOnly}
        autoComplete="off"
        aria-invalid={problem ? true : undefined}
        className="h-9 bg-panel text-[13px]"
      />
      {problem ? (
        <span className="text-xs text-destructive">{problem}</span>
      ) : help ? (
        <span className="text-xs leading-[18px] text-faint">{help}</span>
      ) : null}
    </div>
  );
}

/** Something that exists already, in a green box. */
function Created({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-3 rounded-lg border border-status-done/40 bg-status-done/10 px-4 py-3 text-[13px]">
      <span aria-hidden className="size-2 flex-none rounded-full bg-status-done" />
      <div className="min-w-0 flex-1">{children}</div>
      {action}
    </div>
  );
}

function OrganizationStep({
  organization,
  name,
  onName,
  keyFor,
  command,
  onCreated,
  onNext,
}: {
  organization: OrganizationResponse | null;
  name: string;
  onName: (name: string) => void;
  keyFor: KeyFor;
  command: string | null;
  onCreated: (organization: OrganizationResponse) => void;
  onNext: () => void;
}) {
  const trimmed = name.trim();
  const problem = nameProblem(name, "organization");
  const create = useMutation({
    mutationFn: () =>
      api.post<OrganizationResponse>(
        "/v1/organizations",
        { name: trimmed },
        keyFor(CATALOG_CREATE.id, `organization:${trimmed}`),
      ),
    onSuccess: (created) => {
      toast.success(`${created.name} created`);
      onCreated(created);
    },
  });
  return (
    <>
      <StepHeading eyebrow="Organization" title="Create your organization">
        An organization owns projects, Git connections, groups, and the secrets agents receive. More
        can be created later.
      </StepHeading>
      {organization ? (
        <Created>
          <strong>{organization.name}</strong> exists{" "}
          <span className="font-mono text-[11px] text-faint">{organization.mrn}</span>
        </Created>
      ) : (
        <TextField
          id="setup-organization"
          label="Organization name"
          value={name}
          onChange={(value) => {
            onName(value);
            create.reset();
          }}
          readOnly={create.isPending}
          problem={trimmed && problem}
          help="It can be renamed later. Invite people from Members & groups once it exists."
        />
      )}
      <StepFooter command={command} error={create.error}>
        {organization ? (
          <Button size="lg" variant="primary" onClick={onNext}>
            Continue
          </Button>
        ) : (
          <Button
            size="lg"
            variant="primary"
            disabled={problem !== null || create.isPending}
            onClick={() => create.mutate()}
          >
            {create.isPending ? "Creating…" : create.isError ? "Retry" : "Create organization"}
          </Button>
        )}
      </StepFooter>
    </>
  );
}

function ConnectionStep({
  organization,
  connection,
  loading,
  name,
  onName,
  command,
  onLeave,
  onBack,
  onNext,
}: {
  organization: OrganizationResponse;
  connection: ConnectionResponse | null;
  loading: boolean;
  name: string;
  onName: (name: string) => void;
  command: string | null;
  /** Called before the browser leaves for GitHub. */
  onLeave: () => void;
  onBack: () => void;
  onNext: (skipped: boolean) => void;
}) {
  const trimmed = name.trim();
  const authorize = useMutation({
    mutationFn: () => {
      const body: StartOAuthConnectionRequest = {
        owner: { owner_type: "organization", owner_id: organization.id },
        provider: "github",
        name: trimmed,
        provider_config: {},
        client: "web",
      };
      return request<StartOAuthConnectionResponse>("POST", "/v1/connections/oauth/authorize", {
        body,
      });
    },
    onSuccess: ({ authorization_url }) => {
      // The API names where to go; never follow anything but a web address.
      if (!isWebUrl(authorization_url)) {
        toast.error("The API returned an address the console will not open.");
        return;
      }
      onLeave();
      window.location.assign(authorization_url);
    },
  });
  return (
    <>
      <StepHeading eyebrow="Git connection" title="Connect where your code lives">
        The connection belongs to <strong className="text-foreground">{organization.name}</strong>,
        so each of its projects can use it. The API keeps its credential encrypted and never shows
        it again; runners never receive it.
      </StepHeading>
      {loading ? (
        <Empty>Looking for a connection…</Empty>
      ) : connection ? (
        <Created>
          <strong>Connected: {connection.name}</strong>{" "}
          <span className="text-soft">· GitHub, through OAuth</span>
        </Created>
      ) : (
        <div className="flex flex-col gap-4">
          <TextField
            id="setup-connection"
            label="Connection name"
            value={name}
            onChange={onName}
            readOnly={authorize.isPending || authorize.isSuccess}
            problem={trimmed ? null : "Name the connection."}
          />
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-dashed border-border-strong p-4">
            <p className="m-0 max-w-[340px] text-[13px] leading-5 text-soft">
              Opens GitHub to authorize Magentos, then comes back to this step.
            </p>
            <Button
              size="lg"
              variant="primary"
              disabled={!trimmed || authorize.isPending || authorize.isSuccess}
              onClick={() => authorize.mutate()}
            >
              <Plug className="size-4" aria-hidden />
              {authorize.isSuccess ? "Opening GitHub…" : "Authorize on GitHub"}
            </Button>
          </div>
          <p className="m-0 text-xs leading-[18px] text-faint">
            GitLab, or any Git over HTTPS or SSH: register it with{" "}
            <span className="font-mono">magentos connections create</span>, then continue.
          </p>
        </div>
      )}
      <StepFooter command={connection ? null : command} error={authorize.error} onBack={onBack}>
        {connection ? (
          <Button size="lg" variant="primary" onClick={() => onNext(false)}>
            Continue
          </Button>
        ) : (
          <Button size="lg" onClick={() => onNext(true)}>
            Continue without
          </Button>
        )}
      </StepFooter>
    </>
  );
}

function ProjectStep({
  organization,
  project,
  connection,
  name,
  onName,
  picked,
  onPicked,
  approvals,
  onApprovals,
  merge,
  onMerge,
  keyFor,
  command,
  onProject,
  onBack,
  onNext,
}: {
  organization: OrganizationResponse;
  project: ProjectResponse | null;
  connection: ConnectionResponse | null;
  name: string;
  onName: (name: string) => void;
  picked: ReadonlySet<string>;
  onPicked: (picked: ReadonlySet<string>) => void;
  approvals: number;
  onApprovals: (approvals: number) => void;
  merge: MergeMethod;
  onMerge: (merge: MergeMethod) => void;
  keyFor: KeyFor;
  command: string | null;
  onProject: (project: ProjectResponse) => void;
  onBack: () => void;
  onNext: (project: ProjectResponse) => void;
}) {
  const found = useDiscoveredRepositories(connection?.id ?? "", connection !== null);
  const registered = useRepositories(project?.id ?? null);
  const [filter, setFilter] = useState("");
  const items = found.data?.pages.flatMap((page) => page.items) ?? [];
  const known = new Set(
    (registered.data?.repositories ?? []).map((repository) => remoteKey(repository.git_remote_url)),
  );
  const isRegistered = (item: TrackerContainer) => known.has(remoteKey(remoteOf(item.url) ?? ""));

  const trimmed = name.trim();
  const problem = project ? null : nameProblem(name, "project");
  const chosen = items.filter((item) => picked.has(item.target) && !isRegistered(item));

  const create = useMutation({
    mutationFn: async () => {
      const owned =
        project ??
        (await api.post<ProjectResponse>(
          "/v1/projects",
          { name: trimmed, owner: { owner_type: "organization", owner_id: organization.id } },
          keyFor(CATALOG_CREATE.id, `project:${organization.id}:${trimmed}`),
        ));
      // Kept before the repositories, so a retry reuses the project.
      if (!project) onProject(owned);
      for (const item of chosen) {
        const repository = await api.post<RepositoryResponse>(
          "/v1/repositories",
          {
            project_id: owned.id,
            name: item.name,
            git_remote_url: remoteOf(item.url),
            default_ref: item.default_ref,
            connection_id: connection?.id,
          },
          keyFor(CATALOG_CREATE.id, `repository:${owned.id}:${item.target}`),
        );
        if (repository.required_approvals !== approvals || repository.merge_method !== merge) {
          await api.patch<RepositoryResponse>(
            `/v1/repositories/${repository.id}`,
            { required_approvals: approvals, merge_method: merge },
            keyFor(REPOSITORY_UPDATE.id, `${repository.id}:${approvals}:${merge}`),
          );
        }
      }
      return owned;
    },
    onSuccess: (owned) => {
      if (chosen.length > 0) {
        toast.success(
          `${chosen.length} repositor${chosen.length === 1 ? "y" : "ies"} registered in ${owned.name}`,
        );
      }
      onNext(owned);
    },
  });

  const shown = items.filter((item) => item.target.toLowerCase().includes(filter.toLowerCase()));
  const toggle = (target: string) => {
    const next = new Set(picked);
    if (next.has(target)) next.delete(target);
    else next.add(target);
    onPicked(next);
  };

  return (
    <>
      <StepHeading eyebrow="Project & repositories" title="Your first project">
        A project groups repositories, their tasks, and the agents that work on them.
      </StepHeading>
      <div className="flex flex-col gap-6">
        {project ? (
          <Created>
            <strong>{project.name}</strong> exists in {organization.name}
          </Created>
        ) : (
          <TextField
            id="setup-project"
            label="Project name"
            value={name}
            onChange={(value) => {
              onName(value);
              create.reset();
            }}
            readOnly={create.isPending}
            problem={trimmed && problem}
          />
        )}

        <div className="flex flex-col gap-1.5">
          <span className="text-xs font-medium text-soft">
            {connection ? `Repositories ${connection.name} reaches` : "Repositories"}
          </span>
          {!connection ? (
            <p className="m-0 text-[13px] leading-5 text-soft">
              No connection: register repositories later, from Connections.
            </p>
          ) : (
            <div className="overflow-hidden rounded-lg border border-border">
              <div className="border-b border-border bg-panel px-3 py-2">
                <label htmlFor="setup-repo-filter" className="sr-only">
                  Filter repositories
                </label>
                <Input
                  id="setup-repo-filter"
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
                    const done = isRegistered(item);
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
                            disabled={done || !usable || create.isPending}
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
          )}
        </div>

        {connection && (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0">
              <legend className="mb-1.5 p-0 text-xs font-medium text-soft">
                Approvals before merge
              </legend>
              <div className="flex items-center gap-2">
                <Button
                  size="icon"
                  className="size-9"
                  aria-label="Fewer approvals"
                  disabled={approvals === 0}
                  onClick={() => onApprovals(approvals - 1)}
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
                  onClick={() => onApprovals(approvals + 1)}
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
                    onClick={() => onMerge(method)}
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
        )}
      </div>
      <StepFooter command={command} error={create.error} onBack={onBack}>
        <Button
          size="lg"
          variant="primary"
          disabled={problem !== null || create.isPending}
          onClick={() => create.mutate()}
        >
          {create.isPending
            ? "Creating…"
            : create.isError
              ? "Retry"
              : project && chosen.length === 0
                ? "Continue"
                : chosen.length > 0
                  ? `${project ? "Register" : "Create project and register"} ${chosen.length}`
                  : "Create project"}
        </Button>
      </StepFooter>
    </>
  );
}

function AgentStep({
  project,
  name,
  onName,
  lifetime,
  onLifetime,
  enrolled,
  onEnrolled,
  keyFor,
  command,
  onBack,
  onNext,
}: {
  project: ProjectResponse;
  name: string;
  onName: (name: string) => void;
  lifetime: Lifetime;
  onLifetime: (lifetime: Lifetime) => void;
  enrolled: Enrolled | null;
  onEnrolled: (enrolled: Enrolled) => void;
  keyFor: KeyFor;
  command: string | null;
  onBack: () => void;
  onNext: () => void;
}) {
  const queryClient = useQueryClient();
  const agents = useAgents(project.id, true);
  const trimmed = name.trim();
  const existing = agents.data?.agents.find((agent) => agent.name === trimmed);
  const problem = !trimmed
    ? "Name the agent, such as claude-runner-1."
    : [...trimmed].length > 100
      ? "At most 100 characters."
      : existing?.disabled_at
        ? `${existing.name} is disabled; pick another name.`
        : null;

  const enroll = useMutation({
    mutationFn: async (): Promise<Enrolled> => {
      const agent =
        existing ??
        (await api.post<AgentResponse>(
          `/v1/projects/${project.id}/agents`,
          { name: trimmed },
          keyFor(AGENT_CREATE, `${project.id}:${trimmed}`),
        ));
      const token = await issueKey(
        agent.id,
        lifetime.seconds,
        keyFor(TOKEN_ISSUE, `${agent.id}:${lifetime.ttl}`),
      );
      return { agent, token };
    },
    onSuccess: (result) => {
      toast.success(`${result.agent.name} is enrolled`);
      void queryClient.invalidateQueries({ queryKey: keys.agents(project.id) });
      onEnrolled(result);
    },
  });

  const apiUrl = window.location.origin;
  return (
    <>
      <StepHeading eyebrow="First agent" title="Enroll an agent">
        An agent claims tasks in <strong className="text-foreground">{project.name}</strong>. Its
        token can claim, renew, and propose; it can never push to a protected branch.
      </StepHeading>
      {enrolled ? (
        enrolled.token.token ? (
          <div className="flex flex-col gap-4">
            <p className="m-0 rounded-lg border border-status-validating/40 bg-status-validating/10 px-3.5 py-2.5 text-xs text-status-validating">
              Shown once: copy these into the working copy now. Magentos keeps only the token's
              hash.
            </p>
            <Snippet
              file=".env"
              note="keep it git-ignored; it holds the token"
              text={envFile(enrolled.token.token, apiUrl)}
            />
            <Snippet
              file=".mcp.json"
              note="holds no secret; it can be committed"
              text={mcpConfig(apiUrl)}
            />
            <p className="m-0 text-xs leading-[18px] text-soft">
              Then run <span className="font-mono text-foreground">magentos run</span> in the
              repository, or start a harness that reads <span className="font-mono">.mcp.json</span>
              .
            </p>
          </div>
        ) : (
          <p role="alert" className="m-0 text-[13px] text-destructive">
            Token {enrolled.token.prefix}… was issued to {enrolled.agent.name}, but its answer did
            not arrive, and Magentos shows a secret only once. Revoke it from Agents and enroll
            again there.
          </p>
        )
      ) : (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <TextField
            id="setup-agent"
            label="Agent name"
            value={name}
            onChange={(value) => {
              onName(value);
              enroll.reset();
            }}
            readOnly={enroll.isPending}
            problem={trimmed ? problem : null}
            help={existing ? `${existing.name} exists: it gets a new token.` : undefined}
          />
          <fieldset className="m-0 flex flex-col gap-1.5 border-0 p-0">
            <legend className="mb-1.5 p-0 text-xs font-medium text-soft">Token works for</legend>
            <div className="flex flex-wrap gap-1.5">
              {TOKEN_LIFETIMES.map((option) => (
                <Button
                  key={option.ttl}
                  size="lg"
                  variant={option.ttl === lifetime.ttl ? "primary" : "outline"}
                  aria-pressed={option.ttl === lifetime.ttl}
                  disabled={enroll.isPending}
                  onClick={() => {
                    onLifetime(option);
                    enroll.reset();
                  }}
                >
                  {option.label}
                </Button>
              ))}
            </div>
          </fieldset>
        </div>
      )}
      <StepFooter
        command={enrolled ? null : command}
        error={enroll.error}
        onBack={enrolled ? undefined : onBack}
      >
        {enrolled ? (
          <Button size="lg" variant="primary" onClick={onNext}>
            Finish
          </Button>
        ) : (
          <>
            <Button size="lg" onClick={onNext}>
              Skip
            </Button>
            <Button
              size="lg"
              variant="primary"
              disabled={problem !== null || enroll.isPending}
              onClick={() => enroll.mutate()}
            >
              {enroll.isPending
                ? "Enrolling…"
                : enroll.isError
                  ? "Retry"
                  : "Enroll and create token"}
            </Button>
          </>
        )}
      </StepFooter>
    </>
  );
}

function Done({ name, onRestart }: { name: string; onRestart: () => void }) {
  return (
    <>
      <span className="mb-5 flex size-12 items-center justify-center rounded-full border border-status-done/40 bg-status-done/10">
        <Check className="size-5 text-status-done" aria-hidden />
      </span>
      <h2 className="m-0 mb-2 text-[22px] font-semibold tracking-[-0.02em]">{name} is ready</h2>
      <p className="m-0 mb-6 text-[13px] leading-5 text-soft">
        Create a task for the agent, or invite the people who review its changes.
      </p>
      <div className="flex flex-wrap gap-2.5">
        <Button asChild size="lg" variant="primary">
          <Link to="/tasks">Open tasks</Link>
        </Button>
        <Button asChild size="lg">
          <Link to="/members">Invite people</Link>
        </Button>
        <Button asChild size="lg">
          <Link to="/organization">Open the organization</Link>
        </Button>
        <Button size="lg" variant="ghost" onClick={onRestart}>
          Set up another
        </Button>
      </div>
    </>
  );
}
