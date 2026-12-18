/**
 * The environments and variables of the project, which its agents may read as
 * far as each environment allows (docs/SECRETS.md, ADR 0017).
 */
import { EnvironmentsEditor } from "@/components/operations/EnvironmentsEditor";
import { SyncLinks } from "@/components/operations/SyncLinks";
import { Section } from "@/components/Section";
import { VARIABLE_SET } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { useWorkspace } from "@/workspace/context";

export function EnvironmentsSection({ project }: { project: ProjectResponse }) {
  const { offers } = useWorkspace();
  if (!offers(VARIABLE_SET)) return null;
  return (
    <Section
      id="environments"
      title="Environments and variables"
      description="A named set of variables and secrets, such as test. Each repository picks the one its agents run with; a new environment gives agents no access until you open it."
    >
      <EnvironmentsEditor scope="projects" ownerId={project.id} />
      <h3 className="mt-6 mb-2 text-sm font-semibold text-foreground">Sync</h3>
      <SyncLinks scope="projects" ownerId={project.id} />
    </Section>
  );
}
