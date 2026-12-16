/**
 * The secrets of the organization the console shows, which every project it
 * owns passes to its agents (docs/SECRETS.md); the signed-in user's own,
 * when they own projects; and, per project, the secrets that override them.
 * A project's own secrets are edited on its settings page.
 */
import { Link, useNavigate } from "@tanstack/react-router";
import { useProjectSecrets, useSecrets } from "@/api/queries";
import { ExposureBadge, SecretEditor } from "@/components/operations/SecretEditor";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { overriddenNames } from "@/domain/project-settings";
import { SECRET_SET } from "@/gen/ops";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

export function SecretsPage() {
  const { me, organization, organizations, setOrganization, projects, allProjects, offers, can } =
    useWorkspace();
  const manages = offers(SECRET_SET);

  if (!manages) {
    return (
      <div className="px-[clamp(16px,3vw,40px)] py-6">
        <Empty>Secrets are managed by an administrator (io.magentos.secret.manage).</Empty>
      </div>
    );
  }
  if (!organization) {
    return (
      <div className="flex flex-col items-center gap-3 px-[clamp(16px,3vw,40px)] py-10">
        <Empty className="py-0">
          {organizations.length === 0
            ? "No organization yet: organization secrets belong to one."
            : "Organization secrets belong to one organization. Pick the one to show."}
        </Empty>
        {organizations.length === 0 && can(CATALOG_MANAGE) && (
          <Button asChild size="lg" variant="primary">
            <Link to="/setup">Set up an organization</Link>
          </Button>
        )}
        <div className="flex flex-wrap justify-center gap-2">
          {organizations.map((candidate) => (
            <Button key={candidate.id} size="lg" onClick={() => setOrganization(candidate.id)}>
              {candidate.name}
            </Button>
          ))}
        </div>
      </div>
    );
  }

  const userId = me.principal.kind === "user" ? me.principal.user_id : null;
  const ownsProjects =
    userId !== null &&
    allProjects.some(
      (project) => project.owner?.owner_type === "user" && project.owner.owner_id === userId,
    );

  return (
    <div className="flex flex-col">
      <header className="border-b border-border px-[clamp(16px,3vw,40px)] pt-[18px] pb-4">
        <div className="mb-1 text-xs text-muted-foreground">{organization.name} / Organization</div>
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Secrets</h1>
        <p className="m-0 mt-1 max-w-[720px] text-xs leading-[18px] text-muted-foreground">
          Environment variables an agent receives while it holds a lease. A project's secret wins
          over its owner's of the same name. Values go to the vault and are never shown again.
        </p>
      </header>

      <div className="flex max-w-[1100px] flex-col gap-8 px-[clamp(16px,3vw,40px)] pt-6 pb-16">
        <Section
          id="organization"
          title={`${organization.name}`}
          description={`Shared by the ${projects.length} project${projects.length === 1 ? "" : "s"} of the organization.`}
        >
          <SecretEditor
            scope="organizations"
            ownerId={organization.id}
            ownLabel="this organization"
            deleteConsequence={`The next lease on a project of ${organization.name} runs without it, unless the project holds a secret of the same name.`}
          />
        </Section>

        {ownsProjects && userId && (
          <Section
            id="personal"
            title="Yours"
            description="Shared by the projects you own, rather than an organization."
          >
            <SecretEditor
              scope="users"
              ownerId={userId}
              ownLabel="you"
              deleteConsequence="The next lease on a project you own runs without it, unless the project holds a secret of the same name."
            />
          </Section>
        )}

        <ProjectOverrides organizationId={organization.id} />
      </div>
    </div>
  );
}

/** Each project of the organization: how many secrets of its own it holds,
 * and which of the organization's they hide. */
function ProjectOverrides({ organizationId }: { organizationId: string }) {
  const { projects, setProject } = useWorkspace();
  const navigate = useNavigate();
  const owner = useSecrets("organizations", organizationId, true);
  const own = useProjectSecrets(
    projects.map((project) => project.id),
    owner.isSuccess,
  );

  // Without a secret store, the organization's editor already says so.
  if (!owner.isSuccess) return null;

  const open = (projectId: string) => {
    setProject(projectId);
    void navigate({ to: "/project", hash: "secrets" });
  };

  return (
    <Section
      id="projects"
      title="Projects"
      description="A project's own secrets, edited in its settings. Those named like an organization secret replace it for that project's agents."
    >
      <Card>
        {projects.length === 0 ? (
          <Empty>No project in this organization yet.</Empty>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[620px] border-collapse text-xs">
              <thead>
                <tr className="text-left text-[11px] font-semibold text-faint">
                  <th className="border-b border-row px-3.5 py-2 font-semibold">PROJECT</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">OWN SECRETS</th>
                  <th className="border-b border-row px-3.5 py-2 font-semibold">OVERRIDES</th>
                  <th className="border-b border-row px-3.5 py-2">
                    <span className="sr-only">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {projects.map((project, index) => {
                  const query = own[index];
                  const secrets = query?.data?.secrets ?? [];
                  const overrides = overriddenNames(secrets, owner.data.secrets);
                  return (
                    <tr key={project.id}>
                      <td className="border-b border-row px-3.5 py-2.5 font-medium text-foreground">
                        {project.name}
                      </td>
                      <td className="border-b border-row px-3.5 py-2.5 text-muted-foreground">
                        {query?.isPending ? (
                          "…"
                        ) : query?.isError ? (
                          <span className="text-destructive">unreadable</span>
                        ) : secrets.length === 0 ? (
                          "none"
                        ) : (
                          <span className="flex flex-wrap items-center gap-1.5">
                            {secrets.map((secret) => (
                              <span key={secret.name} className="inline-flex items-center gap-1">
                                <span className="font-mono text-foreground">{secret.name}</span>
                                <ExposureBadge exposure={secret.exposure} />
                              </span>
                            ))}
                          </span>
                        )}
                      </td>
                      <td className="border-b border-row px-3.5 py-2.5 font-mono text-muted-foreground">
                        {overrides.length === 0 ? "—" : overrides.join(", ")}
                      </td>
                      <td className="border-b border-row px-3.5 py-2.5 text-right">
                        <Button size="sm" variant="ghost" onClick={() => open(project.id)}>
                          Project settings
                        </Button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </Section>
  );
}
