/**
 * New project, in three steps (its name, its repositories, its first agents),
 * or a new organization, in one. The same requests as the setup wizard, each
 * keyed by what it creates, so a retry after a lost answer creates nothing twice.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Check, X } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { scopes, useConnections, useDiscoveredRepositories, useRepositories } from "@/api/queries";
import { ConnectGithubForm } from "@/components/operations/ConnectGithub";
import { usableConnections } from "@/components/operations/ProjectForm";
import {
  DEFAULT_POLICY,
  isRegistered,
  RepositoryPicker,
  registerRepositories,
} from "@/components/operations/RepositoryPicker";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { HARNESSES, launchCommand } from "@/domain/atelier";
import { nameProblem } from "@/domain/setup";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import { CATALOG_CREATE } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { useIntentKeys } from "@/hooks/use-intent-keys";
import { cn } from "@/lib/utils";
import { useWorkspace } from "@/workspace/context";

export type Creating = "project" | "organization";

const PRIMARY =
  "min-h-11 cursor-pointer rounded-[10px] border-0 bg-ink px-5 font-[inherit] text-sm font-semibold text-white disabled:cursor-not-allowed disabled:opacity-50";
const SECONDARY =
  "min-h-11 cursor-pointer rounded-[10px] border border-border bg-surface px-4 font-[inherit] text-sm font-semibold text-foreground";
const FIELD =
  "box-border h-12 w-full rounded-xl border border-border bg-surface px-3.5 font-[inherit] text-[15px] text-foreground";

export function CreateDialog({ kind, onClose }: { kind: Creating; onClose: () => void }) {
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[calc(100%-32px)] max-w-[600px] gap-5 overflow-y-auto rounded-[20px] border-0 p-7 shadow-[0_24px_60px_rgba(20,22,27,0.25)]">
        {kind === "organization" ? (
          <NewOrganization onClose={onClose} />
        ) : (
          <NewProject onClose={onClose} />
        )}
      </DialogContent>
    </Dialog>
  );
}

function Heading({
  eyebrow,
  title,
  onClose,
}: {
  eyebrow: string;
  title: string;
  onClose: () => void;
}) {
  return (
    <div className="flex items-start gap-3">
      <div className="flex flex-1 flex-col gap-1.5">
        <span className="text-xs font-semibold text-accent-foreground">{eyebrow}</span>
        <DialogTitle className="m-0 font-display text-[22px] leading-tight font-bold">
          {title}
        </DialogTitle>
      </div>
      <button
        type="button"
        aria-label="Close"
        onClick={onClose}
        className="flex size-10 cursor-pointer items-center justify-center rounded-[10px] border-0 bg-background"
      >
        <X className="size-[18px]" aria-hidden />
      </button>
    </div>
  );
}

function Failure({ error }: { error: unknown }) {
  return error ? (
    <p role="alert" className="m-0 text-xs text-destructive">
      {describeError(error)}
    </p>
  ) : null;
}

function NewOrganization({ onClose }: { onClose: () => void }) {
  const { setOrganization } = useWorkspace();
  const queryClient = useQueryClient();
  const keyFor = useIntentKeys();
  const [name, setName] = useState("");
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
      void queryClient.invalidateQueries({ queryKey: scopes.organizations });
      setOrganization(created.id);
      toast.success(`${created.name} created`);
      onClose();
    },
  });
  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(event) => {
        event.preventDefault();
        if (!problem && !create.isPending) create.mutate();
      }}
    >
      <Heading eyebrow="New organization" title="New organization" onClose={onClose} />
      <label className="flex flex-col gap-1.5 text-[13px] font-semibold">
        Organization name
        <input
          value={name}
          autoComplete="off"
          placeholder="e.g. My team"
          aria-invalid={trimmed && problem ? true : undefined}
          onChange={(event) => {
            setName(event.target.value);
            create.reset();
          }}
          className={cn(FIELD, "font-normal")}
        />
      </label>
      <DialogDescription className="m-0 text-[13px] text-muted-foreground">
        {trimmed && problem
          ? problem
          : "You will own it. Invite members afterwards, from Settings › Members and groups."}
      </DialogDescription>
      <Failure error={create.error} />
      <div className="flex justify-end gap-2">
        <button type="submit" className={PRIMARY} disabled={problem !== null || create.isPending}>
          {create.isPending ? "Creating…" : create.isError ? "Retry" : "Create the organization"}
        </button>
      </div>
    </form>
  );
}

const STEP_TITLES = ["Name the project", "Choose its repositories", "Start the first agents"];

function NewProject({ onClose }: { onClose: () => void }) {
  const { organization, setProject } = useWorkspace();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const keyFor = useIntentKeys();
  const [step, setStep] = useState(1);
  const [name, setName] = useState("");
  const [project, setCreated] = useState<ProjectResponse | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [harness, setHarness] = useState<string>(HARNESSES[0].id);

  const connections = useConnections(true);
  const usable = usableConnections(
    connections.data?.connections ?? [],
    organization?.id ?? "",
    project?.id ?? null,
  );
  const connection = usable.at(-1) ?? null;
  const registered = useRepositories(project?.id ?? null).data?.repositories ?? [];
  const found = useDiscoveredRepositories(connection?.id ?? "", connection !== null && step === 2);
  const items = found.data?.pages.flatMap((page) => page.items) ?? [];
  const chosen = items.filter((item) => picked.has(item.target) && !isRegistered(item, registered));

  const trimmed = name.trim();
  const problem = nameProblem(name, "project");

  const create = useMutation({
    mutationFn: async () => {
      if (!organization) throw new Error("Pick an organization first.");
      let target = project;
      if (!target) {
        target = await api.post<ProjectResponse>(
          "/v1/projects",
          { name: trimmed, owner: { owner_type: "organization", owner_id: organization.id } },
          keyFor(CATALOG_CREATE.id, `project:${organization.id}:${trimmed}`),
        );
        // Kept before the repositories, so a retry reuses the project.
        setCreated(target);
        void queryClient.invalidateQueries({ queryKey: scopes.projects });
      }
      await registerRepositories({
        projectId: target.id,
        items: chosen,
        connection,
        policy: DEFAULT_POLICY,
        keyFor,
      });
      return target;
    },
    onSuccess: () => {
      if (chosen.length > 0) void queryClient.invalidateQueries({ queryKey: scopes.repositories });
      setStep(3);
    },
  });

  if (!organization) {
    return (
      <>
        <Heading eyebrow="New project" title="Pick an organization first" onClose={onClose} />
        <DialogDescription className="m-0 text-[13px] text-muted-foreground">
          A project belongs to an organization. Pick one in the switcher, or create one.
        </DialogDescription>
      </>
    );
  }

  const finish = () => {
    if (project) {
      setProject(project.id);
      toast.success(`Project ${project.name} created`);
    }
    onClose();
    void navigate({ to: "/" });
  };

  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(event) => {
        event.preventDefault();
        if (step === 1 && !problem) setStep(2);
        else if (step === 2 && !create.isPending) create.mutate();
        else if (step === 3) finish();
      }}
    >
      <Heading
        eyebrow={`New project · step ${step} of 3`}
        title={STEP_TITLES[step - 1] ?? ""}
        onClose={onClose}
      />
      <div className="grid grid-cols-3 gap-1.5" aria-hidden>
        {[1, 2, 3].map((index) => (
          <div
            key={index}
            className={cn("h-1 rounded-sm", index <= step ? "bg-primary" : "bg-border")}
          />
        ))}
      </div>

      {step === 1 && (
        <>
          <label className="flex flex-col gap-1.5 text-[13px] font-semibold">
            Project name
            <input
              value={name}
              autoComplete="off"
              placeholder="e.g. marketing-site"
              aria-invalid={trimmed && problem ? true : undefined}
              onChange={(event) => setName(event.target.value)}
              className={cn(FIELD, "font-normal")}
            />
          </label>
          <DialogDescription className="m-0 text-[13px] text-muted-foreground">
            {trimmed && problem ? (
              problem
            ) : (
              <>
                In the organization <b>{organization.name}</b>. A project groups one or more
                repositories and the agents that work on them.
              </>
            )}
          </DialogDescription>
        </>
      )}

      {step === 2 && (
        <>
          {connections.isPending ? (
            <p className="m-0 text-[13px] text-muted-foreground">Looking for a connection…</p>
          ) : connection ? (
            <>
              <div className="flex items-center gap-2.5 rounded-xl bg-[#e1f3f0] px-3 py-2.5 text-[13px] font-semibold text-[#0a5e56]">
                <Check className="size-4" aria-hidden />
                GitHub connected · {connection.name}
              </div>
              <RepositoryPicker
                id="new-project-filter"
                connection={connection}
                registered={registered}
                picked={picked}
                onPicked={setPicked}
                disabled={create.isPending}
              />
            </>
          ) : (
            <div className="flex flex-col gap-2 rounded-xl border border-dashed border-border-strong p-3.5">
              <p className="m-0 text-[13px] leading-5 text-soft">
                {organization.name} has no GitHub connection yet. Connect one to pick repositories,
                or create the project now and add them later.
              </p>
              <ConnectGithubForm
                id="new-project-connect"
                organizationId={organization.id}
                returnTo="/organization"
              />
            </div>
          )}
          <DialogDescription className="m-0 text-xs text-muted-foreground">
            Agents never get direct access: they clone and push through the Git proxy, on their own
            branches.
          </DialogDescription>
          <Failure error={create.error} />
        </>
      )}

      {step === 3 && project && (
        <>
          <fieldset className="m-0 grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-2 border-0 p-0">
            <legend className="mb-2 p-0 text-[13px] font-semibold">
              What will your agents code with?
            </legend>
            {HARNESSES.map((choice) => (
              <button
                key={choice.id}
                type="button"
                aria-pressed={harness === choice.id}
                onClick={() => setHarness(choice.id)}
                className={cn(
                  "flex cursor-pointer flex-col items-start gap-1 rounded-xl bg-surface px-3.5 py-3 text-left font-[inherit] text-foreground",
                  harness === choice.id ? "border-2 border-primary" : "border border-border",
                )}
              >
                <span className="text-sm font-semibold">{choice.name}</span>
                <span className="text-xs leading-[1.35] text-muted-foreground">{choice.info}</span>
              </button>
            ))}
          </fieldset>
          <span className="text-[13px] font-semibold">Start them on your machine</span>
          <pre className="m-0 overflow-x-auto rounded-xl bg-ink px-3.5 py-3 font-mono text-[13px] leading-[1.6] whitespace-pre text-[#f2f3f5]">
            {launchCommand(project, harness)}
          </pre>
          <DialogDescription className="m-0 text-xs text-muted-foreground">
            They use the account already signed in on the machine (claude login or an API key). You
            can add a team machine later.
          </DialogDescription>
        </>
      )}

      <div className="flex justify-end gap-2">
        {step === 2 && !project && (
          <button type="button" className={SECONDARY} onClick={() => setStep(1)}>
            Back
          </button>
        )}
        <button
          type="submit"
          className={PRIMARY}
          disabled={(step === 1 && problem !== null) || (step === 2 && create.isPending)}
        >
          {step === 1
            ? "Continue"
            : step === 2
              ? create.isPending
                ? "Creating…"
                : create.isError
                  ? "Retry"
                  : chosen.length
                    ? `Create the project with ${chosen.length} repositor${chosen.length === 1 ? "y" : "ies"}`
                    : "Create the project"
              : "Done"}
        </button>
      </div>
    </form>
  );
}
