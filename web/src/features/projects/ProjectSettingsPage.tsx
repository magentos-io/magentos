/**
 * The settings of the project the console shows: every write the CLI can make
 * on a project has a form here, and each form names its CLI command.
 */
import { Link } from "@tanstack/react-router";
import { useOrganizations } from "@/api/queries";
import { TagEditor } from "@/components/operations/TagEditor";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { DangerZone } from "./DangerZone";
import { GeneralSection } from "./GeneralSection";
import { RepositoriesSection } from "./RepositoriesSection";
import { SecretsSection } from "./SecretsSection";

const ANCHORS = [
  { id: "general", label: "General" },
  { id: "repositories", label: "Repositories" },
  { id: "secrets", label: "Secrets" },
  { id: "tags", label: "Tags" },
  { id: "danger", label: "Danger zone" },
] as const;

export function ProjectSettingsPage() {
  const { project, can } = useWorkspace();
  const manages = can(CATALOG_MANAGE);
  const organizations = useOrganizations(manages);

  if (!manages) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Project settings need the catalog capability (io.magentos.catalog.manage).</Empty>
      </div>
    );
  }
  if (!project) {
    return (
      <div className="px-[22px] py-6">
        <Empty>No project yet. Create one with magentos projects create.</Empty>
      </div>
    );
  }

  const ownerName =
    project.owner?.owner_type === "organization"
      ? (organizations.data?.organizations.find((o) => o.id === project.owner?.owner_id)?.name ??
        "organization")
      : project.owner?.owner_type === "user"
        ? "user"
        : "no owner";

  return (
    <div className="flex flex-col">
      <header className="flex flex-wrap items-end justify-between gap-4 border-b border-border px-[22px] pt-[18px] pb-4">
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

      <div className="flex flex-wrap items-start gap-8 px-[22px] pt-6 pb-16">
        <nav
          aria-label="Settings sections"
          className="flex flex-[0_1_160px] flex-col gap-0.5 md:sticky md:top-4"
        >
          {ANCHORS.map((anchor) => (
            <a
              key={anchor.id}
              href={`#${anchor.id}`}
              className={
                anchor.id === "danger"
                  ? "rounded-md px-2.5 py-1.5 text-[13px] text-destructive no-underline hover:bg-surface-2"
                  : "rounded-md px-2.5 py-1.5 text-[13px] text-soft no-underline hover:bg-surface-2 hover:text-foreground"
              }
            >
              {anchor.label}
            </a>
          ))}
        </nav>

        <div className="flex min-w-0 max-w-[900px] flex-[999_1_560px] flex-col gap-9">
          <GeneralSection
            key={`${project.id}:${project.name}:${project.max_lease_seconds}`}
            project={project}
          />
          <RepositoriesSection project={project} />
          <SecretsSection key={project.id} project={project} />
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
