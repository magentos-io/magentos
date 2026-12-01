/**
 * The secrets an agent receives as environment variables while it holds a
 * lease on one of the project's tasks: the project's own and its owner's
 * (docs/SECRETS.md). Values go to the vault and never come back.
 */
import { type SecretOwner, useSecrets } from "@/api/queries";
import { SecretEditor } from "@/components/operations/SecretEditor";
import { Section } from "@/components/Section";
import { SECRET_SET } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { useWorkspace } from "@/workspace/context";

export function SecretsSection({ project }: { project: ProjectResponse }) {
  const { offers } = useWorkspace();
  const manages = offers(SECRET_SET);
  const ownerScope: SecretOwner | null =
    project.owner?.owner_type === "organization"
      ? "organizations"
      : project.owner?.owner_type === "user"
        ? "users"
        : null;
  const inherited = useSecrets(
    ownerScope ?? "organizations",
    project.owner?.owner_id ?? null,
    manages && ownerScope !== null,
  );

  if (!manages) return null;

  return (
    <Section
      id="secrets"
      title="Secrets"
      description="Environment variables an agent receives while it holds a lease on this project's tasks. A project secret wins over its owner's of the same name."
    >
      <SecretEditor
        scope="projects"
        ownerId={project.id}
        inherited={inherited.data?.secrets ?? []}
        ownLabel="this project"
        deleteConsequence={`The next lease on ${project.name} runs without it, or with its owner's secret of the same name if there is one.`}
      />
    </Section>
  );
}
