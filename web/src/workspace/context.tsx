/**
 * Who is signed in, what they may do, and which project the console shows.
 */
import { useQueryClient } from "@tanstack/react-query";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
} from "react";
import { startLive, stopLive } from "@/api/live";
import { useAgents, useMe, useOrganizations, useProjects } from "@/api/queries";
import {
  getStoredOrganization,
  getStoredProject,
  setStoredOrganization,
  setStoredProject,
} from "@/api/session";
import { ALL_PROJECTS, organizationScope } from "@/domain/organizations";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { MeResponse } from "@/gen/MeResponse";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import type { OperationSpec } from "@/gen/ops";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import { AGENT_MANAGE, LOG_READ } from "./capabilities";
import { getUrlScope, onUrlScopeChange, setUrlScope } from "./url-scope";

export type Workspace = {
  me: MeResponse;
  /** Sees every project, as the operator and signed-in users do; an agent sees its own. */
  readsCatalog: boolean;
  /** The organizations of the deployment; empty for an agent. */
  organizations: OrganizationResponse[];
  /** The organization shown, or null for every project the caller reads. */
  organization: OrganizationResponse | null;
  /** Shows `id`'s projects, or every project for null. */
  setOrganization: (id: string | null) => void;
  /** Every project the caller reads, whatever the organization. */
  allProjects: ProjectResponse[];
  /** The projects of the organization shown. */
  projects: ProjectResponse[];
  project: ProjectResponse | null;
  projectId: string | null;
  setProject: (id: string) => void;
  /** Whether `GET /v1/me` lists `capability` for this caller. */
  can: (capability: string) => boolean;
  /** Whether the caller is offered `spec`; screens hide what it is not. */
  offers: (spec: OperationSpec) => boolean;
  /** An agent's name, or a short form of its ID while names are unknown. */
  agentName: (id: string | null | undefined) => string;
  agents: AgentResponse[];
};

const WorkspaceContext = createContext<Workspace | null>(null);

export function useWorkspace(): Workspace {
  const workspace = useContext(WorkspaceContext);
  if (!workspace) throw new Error("useWorkspace outside WorkspaceProvider");
  return workspace;
}

/** Renders `children` once the caller is known, `fallback` until then. */
export function WorkspaceProvider({
  children,
  fallback,
}: {
  children: ReactNode;
  fallback: (state: { error: unknown }) => ReactNode;
}) {
  const queryClient = useQueryClient();
  const me = useMe();
  const principal = me.data?.principal;
  // A signed-in user reads the catalog as the operator does; only an
  // agent is confined to its project.
  const readsCatalog = principal?.kind === "operator" || principal?.kind === "user";
  const projects = useProjects(readsCatalog);
  const organizations = useOrganizations(readsCatalog);
  // The address names the scope when it can; the browser's memory only fills in.
  const [selected, setSelected] = useState<string | null>(
    () => getUrlScope().project ?? getStoredProject(),
  );
  const [selectedOrganization, setSelectedOrganization] = useState<string | null>(
    () => getUrlScope().org ?? getStoredOrganization(),
  );
  // A link, or the back button, may bring another organization or project.
  useEffect(
    () =>
      onUrlScopeChange((source) => {
        if (source !== "address") return;
        const { org, project: named } = getUrlScope();
        if (org !== undefined) setSelectedOrganization(org);
        if (named !== undefined) setSelected(named);
      }),
    [],
  );

  const allProjects = projects.data?.projects ?? [];
  const organizationList = organizations.data?.organizations ?? [];
  const scope = useMemo(
    () => organizationScope(organizationList, allProjects, selectedOrganization, selected),
    [organizationList, allProjects, selectedOrganization, selected],
  );
  const projectList = scope.projects;
  const organization =
    organizationList.find((candidate) => candidate.id === scope.organizationId) ?? null;
  const agentProject = me.data?.principal.kind === "agent" ? me.data.principal.project_id : null;
  const projectId =
    agentProject ??
    (projectList.some((project) => project.id === selected)
      ? selected
      : (projectList[0]?.id ?? null));
  const project = projectList.find((candidate) => candidate.id === projectId) ?? null;

  const capabilities = useMemo(() => new Set(me.data?.capabilities ?? []), [me.data]);
  const agents = useAgents(projectId, capabilities.has(AGENT_MANAGE));

  const canReadLog = capabilities.has(LOG_READ);
  useEffect(() => {
    if (!canReadLog) return;
    startLive(queryClient);
    return () => stopLive();
  }, [canReadLog, queryClient]);

  const setProject = useCallback((id: string) => {
    setStoredProject(id);
    setSelected(id);
    setUrlScope({ project: id }, "selection");
  }, []);
  const setOrganization = useCallback((id: string | null) => {
    setStoredOrganization(id ?? ALL_PROJECTS);
    setSelectedOrganization(id ?? ALL_PROJECTS);
    setUrlScope({ org: id ?? ALL_PROJECTS }, "selection");
  }, []);

  // Whatever the scope turned out to be, the links and the address say so.
  const shownOrganization = organization?.id ?? ALL_PROJECTS;
  useEffect(() => {
    if (!me.data) return;
    setUrlScope(
      projectId === null
        ? { org: shownOrganization }
        : { org: shownOrganization, project: projectId },
      "selection",
    );
  }, [me.data, shownOrganization, projectId]);

  const agentList = agents.data?.agents ?? [];
  const value = useMemo<Workspace | null>(() => {
    if (!me.data) return null;
    const names = new Map(agentList.map((agent) => [agent.id, agent.name]));
    return {
      me: me.data,
      readsCatalog,
      organizations: organizationList,
      organization,
      setOrganization,
      allProjects,
      projects: projectList,
      project,
      projectId,
      setProject,
      can: (capability) => capabilities.has(capability),
      offers: (spec) => capabilities.has(spec.capability),
      agentName: (id) => (id ? (names.get(id) ?? `agent ${id.slice(0, 8)}`) : "—"),
      agents: agentList,
    };
  }, [
    me.data,
    readsCatalog,
    organizationList,
    organization,
    setOrganization,
    allProjects,
    projectList,
    project,
    projectId,
    setProject,
    capabilities,
    agentList,
  ]);

  if (!value || (readsCatalog && projects.isPending)) {
    return <>{fallback({ error: me.error ?? projects.error })}</>;
  }
  return <WorkspaceContext.Provider value={value}>{children}</WorkspaceContext.Provider>;
}
