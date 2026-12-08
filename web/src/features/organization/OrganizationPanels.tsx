/**
 * The side panels of the organization's home: what each step of its setup
 * list and each entry of "Create" opens, so connecting GitHub, creating a
 * project with its repositories, enrolling an agent, or adding a secret
 * happens over this screen rather than on another one.
 */
import { useState } from "react";
import { ConnectGithubForm } from "@/components/operations/ConnectGithub";
import { EnrollAgentPanel } from "@/components/operations/EnrollAgentPanel";
import { ProjectForm } from "@/components/operations/ProjectForm";
import { SecretEditor } from "@/components/operations/SecretEditor";
import { Button } from "@/components/ui/button";
import { Dialog, DialogTitle, SheetContent, SidePanel } from "@/components/ui/dialog";
import { Select } from "@/components/ui/input";
import type { SetupAction } from "@/domain/organizations";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import { useWorkspace } from "@/workspace/context";

export function OrganizationPanels({
  organization,
  panel,
  onPanel,
  agentsOf,
}: {
  organization: OrganizationResponse;
  panel: SetupAction | null;
  onPanel: (panel: SetupAction | null) => void;
  agentsOf: (projectId: string) => readonly AgentResponse[];
}) {
  const { projects, project, setProject } = useWorkspace();
  const close = (open: boolean) => {
    if (!open) onPanel(null);
  };
  const first = project?.id ?? projects[0]?.id ?? "";

  if (panel === "agent" && projects.length > 0) {
    return (
      <Dialog open onOpenChange={close}>
        <SheetContent className="max-w-[440px]" aria-describedby={undefined}>
          <DialogTitle className="sr-only">Enroll an agent</DialogTitle>
          <EnrollAgentPanel
            projects={projects}
            agentsOf={agentsOf}
            initial={{ projectId: first }}
            onClose={() => onPanel(null)}
          />
        </SheetContent>
      </Dialog>
    );
  }

  return (
    <>
      <SidePanel
        open={panel === "connection"}
        onOpenChange={close}
        title="Connect a Git host"
        description={`The connection belongs to ${organization.name}, so each of its projects can use it. GitHub opens to authorize Magentos, then comes back here.`}
      >
        <ConnectGithubForm
          id="panel-connection-name"
          organizationId={organization.id}
          returnTo="/organization"
        />
        <p className="m-0 text-xs leading-[18px] text-faint">
          GitLab, or any Git over HTTPS or SSH: register it with{" "}
          <span className="font-mono">magentos connections create</span>.
        </p>
      </SidePanel>

      <SidePanel
        open={panel === "project"}
        onOpenChange={close}
        title={`New project in ${organization.name}`}
      >
        <ProjectForm
          organization={organization}
          project={null}
          returnTo="/organization"
          onDone={(created) => {
            setProject(created.id);
            onPanel(null);
          }}
        />
      </SidePanel>

      <SidePanel open={panel === "repository"} onOpenChange={close} title="Register repositories">
        {panel === "repository" && (
          <RegisterRepositories organization={organization} onDone={() => onPanel(null)} />
        )}
      </SidePanel>

      <SidePanel
        open={panel === "agent"}
        onOpenChange={close}
        title="Enroll an agent"
        description="An agent works in a project: create the project first."
      >
        <div>
          <Button size="lg" variant="primary" onClick={() => onPanel("project")}>
            New project
          </Button>
        </div>
      </SidePanel>

      <SidePanel
        open={panel === "secret"}
        onOpenChange={close}
        title={`Secrets of ${organization.name}`}
        description="Environment variables an agent receives while it holds a lease on a task of one of the organization's projects. A project's secret of the same name wins."
      >
        {panel === "secret" && <OrganizationSecrets organization={organization} />}
      </SidePanel>
    </>
  );
}

/** The repositories of a project the operator picks; with no project yet,
 * the form creates one. */
function RegisterRepositories({
  organization,
  onDone,
}: {
  organization: OrganizationResponse;
  onDone: () => void;
}) {
  const { projects, project, setProject } = useWorkspace();
  const [projectId, setProjectId] = useState(project?.id ?? projects[0]?.id ?? "");
  const target = projects.find(({ id }) => id === projectId) ?? null;
  return (
    <>
      {projects.length > 1 && (
        <div className="flex flex-col gap-1.5">
          <label htmlFor="panel-repository-project" className="text-xs font-medium text-soft">
            Project
          </label>
          <Select
            id="panel-repository-project"
            value={projectId}
            onChange={(event) => setProjectId(event.target.value)}
            className="h-9 w-full"
          >
            {projects.map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.name}
              </option>
            ))}
          </Select>
        </div>
      )}
      <ProjectForm
        // Another project is another form: nothing picked carries over.
        key={target?.id ?? "new"}
        organization={organization}
        project={target}
        returnTo="/organization"
        onDone={(done) => {
          setProject(done.id);
          onDone();
        }}
      />
    </>
  );
}

function OrganizationSecrets({ organization }: { organization: OrganizationResponse }) {
  return (
    <SecretEditor
      scope="organizations"
      ownerId={organization.id}
      ownLabel="this organization"
      deleteConsequence={`The next lease on a project of ${organization.name} runs without it, unless the project holds a secret of the same name.`}
    />
  );
}
