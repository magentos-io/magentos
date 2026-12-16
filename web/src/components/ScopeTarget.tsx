/**
 * The scope a setting belongs to (an organization, a project, or a repository)
 * and the selects that choose it, shared by every screen that sets something
 * per scope.
 */
import { type ReactNode, useState } from "react";
import { useRepositories } from "@/api/queries";
import type { GuardrailScope } from "@/gen/GuardrailScope";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const FIELD =
  "h-7 rounded-[7px] border border-border-strong bg-surface px-2 text-xs text-foreground";

export type ScopeTarget = {
  scope: GuardrailScope;
  /** What the scope belongs to, or `null` while none is picked. */
  scopeId: string | null;
  picker: ReactNode;
  allowed: boolean;
};

/** Which organization, project, or repository a setting is shown for, with the selects that choose it. */
export function useScopeTarget(): ScopeTarget {
  const { can, organization, projects } = useWorkspace();
  const [scope, setScope] = useState<GuardrailScope>("project");
  const [projectId, setProjectId] = useState<string | null>(null);
  const [repositoryId, setRepositoryId] = useState<string | null>(null);
  const project = projectId ?? projects[0]?.id ?? null;
  const repositories = useRepositories(scope === "repository" ? project : null);
  const scopeId =
    scope === "organization"
      ? (organization?.id ?? null)
      : scope === "project"
        ? project
        : (repositoryId ?? repositories.data?.repositories[0]?.id ?? null);
  const picker = (
    <div className="flex flex-wrap items-center gap-2">
      <select
        aria-label="Scope"
        className={FIELD}
        value={scope}
        onChange={(event) => setScope(event.target.value as GuardrailScope)}
      >
        <option value="organization">Organization</option>
        <option value="project">Project</option>
        <option value="repository">Repository</option>
      </select>
      {scope !== "organization" && (
        <select
          aria-label="Project"
          className={FIELD}
          value={project ?? ""}
          onChange={(event) => {
            setProjectId(event.target.value);
            setRepositoryId(null);
          }}
        >
          {projects.map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.name}
            </option>
          ))}
        </select>
      )}
      {scope === "repository" && (
        <select
          aria-label="Repository"
          className={FIELD}
          value={scopeId ?? ""}
          onChange={(event) => setRepositoryId(event.target.value)}
        >
          {(repositories.data?.repositories ?? []).map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.name}
            </option>
          ))}
        </select>
      )}
    </div>
  );
  return { scope, scopeId, picker, allowed: can(CATALOG_MANAGE) };
}
