/**
 * The settings of the project the console shows: every write the CLI can make
 * on a project has a form here, and each form names its CLI command. The
 * sidebar's Settings sub-menu leads to each section.
 */
import { Link } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { useState } from "react";
import { useOrganizations } from "@/api/queries";
import { getOAuthReopen, setOAuthReopen } from "@/api/session";
import { ProjectForm } from "@/components/operations/ProjectForm";
import { TagEditor } from "@/components/operations/TagEditor";
import { ProjectInstructions } from "@/components/ScopeInstructions";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { SidePanel } from "@/components/ui/dialog";
import { Empty } from "@/components/ui/empty";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { DangerZone } from "./DangerZone";
import { EnvironmentsSection } from "./EnvironmentsSection";
import { GeneralSection } from "./GeneralSection";
import { RepositoriesSection } from "./RepositoriesSection";
import { SecretsSection } from "./SecretsSection";

export function ProjectSettingsPage() {
  const { project, can } = useWorkspace();
  const manages = can(CATALOG_MANAGE);
  const organizations = useOrganizations(manages);

  if (!manages) {
    return (
      <div className="px-[clamp(16px,3vw,40px)] py-6">
        <Empty>Project settings need the catalog capability (io.magentos.catalog.manage).</Empty>
      </div>
    );
  }
  if (!project) return <NoProject />;

  const ownerName =
    project.owner?.owner_type === "organization"
      ? (organizations.data?.organizations.find((o) => o.id === project.owner?.owner_id)?.name ??
        "organization")
      : project.owner?.owner_type === "user"
        ? "user"
        : "no owner";

  return (
    <div className="flex flex-col">
      <header className="flex flex-wrap items-end justify-between gap-4 border-b border-border px-[clamp(16px,3vw,40px)] pt-[18px] pb-4">
        <div className="min-w-0">
          <div className="mb-1 text-xs text-muted-foreground">{ownerName} / Projects</div>
          <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">{project.name}</h1>
        </div>
        <div className="flex gap-2">
          <Button asChild size="lg">
            <Link to="/tasks">Open tasks</Link>
          </Button>
          <Button asChild size="lg">
            <Link to="/agents">Agents</Link>
          </Button>
        </div>
      </header>

      <div className="flex flex-wrap items-start gap-8 px-[clamp(16px,3vw,40px)] pt-6 pb-16">
        <div className="flex min-w-0 max-w-[900px] flex-[999_1_560px] flex-col gap-9">
          <GeneralSection
            key={`${project.id}:${project.name}:${project.max_lease_seconds}`}
            project={project}
          />
          <RepositoriesSection project={project} />
          <SecretsSection key={project.id} project={project} />
          <EnvironmentsSection key={`${project.id}:environments`} project={project} />
          <Section
            id="instructions"
            title="Instructions"
            description="The blocks every task here receives at the head of its prompt, for the project, one of its repositories, or one of its agents."
          >
            <ProjectInstructions key={project.id} project={project} />
          </Section>
          <Section
            id="tags"
            title="Tags"
            description={
              <>
                Filter projects with <span className="font-mono">?tag=key=value</span>. Setting a
                tag runs at once; the toast offers undo.
              </>
            }
          >
            <Card className="p-3.5">
              <TagEditor resource="project" id={project.id} />
            </Card>
          </Section>
          <DangerZone key={project.id} project={project} />
        </div>
      </div>
    </div>
  );
}

/** No project to show: create one here, or the organization first. */
function NoProject() {
  const { organization, setProject } = useWorkspace();
  // Back from GitHub, the panel the connection was started from opens again.
  // The flag stays until the panel is closed, so reading it has no side effect.
  const [creating, setCreatingState] = useState(getOAuthReopen);
  const setCreating = (open: boolean) => {
    if (!open) setOAuthReopen(false);
    setCreatingState(open);
  };
  return (
    <div className="flex flex-col items-center gap-3 px-[clamp(16px,3vw,40px)] py-10">
      <Empty className="py-0">
        {organization
          ? `${organization.name} has no project yet.`
          : "No organization yet: a project belongs to one."}
      </Empty>
      {organization ? (
        <>
          <Button size="lg" variant="primary" onClick={() => setCreating(true)}>
            <Plus className="size-3.5" aria-hidden /> New project
          </Button>
          <SidePanel
            open={creating}
            onOpenChange={setCreating}
            title={`New project in ${organization.name}`}
          >
            <ProjectForm
              organization={organization}
              project={null}
              returnTo="/project"
              onLeave={() => setOAuthReopen(true)}
              onDone={(created) => {
                setProject(created.id);
                setCreating(false);
              }}
            />
          </SidePanel>
        </>
      ) : (
        <Button asChild size="lg" variant="primary">
          <Link to="/setup">Set up an organization</Link>
        </Button>
      )}
    </div>
  );
}
