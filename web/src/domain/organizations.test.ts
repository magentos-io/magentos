import { describe, expect, it } from "vitest";
import type { OrganizationResponse } from "@/gen/OrganizationResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import {
  ALL_PROJECTS,
  initials,
  organizationNeeds,
  organizationScope,
  setupSteps,
  summarizeProject,
} from "./organizations";

const org = (id: string, name = id): OrganizationResponse => ({
  id,
  mrn: `mrn:io.magentos:organization:${id}`,
  name,
  created_at: "2026-11-24T10:00:00Z",
});

const project = (id: string, owner: string | null): ProjectResponse => ({
  id,
  mrn: `mrn:io.magentos:project:${id}`,
  name: id,
  owner: owner ? { owner_type: "organization", owner_id: owner } : null,
  max_lease_seconds: 300,
  created_at: "2026-11-24T10:00:00Z",
});

const NOW = Date.parse("2026-11-24T12:00:00Z");

const task = (id: string, status: string, lease: TaskListItem["lease"] = null): TaskListItem =>
  ({
    id,
    title: id,
    status,
    lease,
    created_at: "2026-11-24T10:00:00Z",
  }) as TaskListItem;

describe("organizationScope", () => {
  const organizations = [org("o1"), org("o2")];
  const projects = [project("p1", "o1"), project("p2", "o2"), project("p3", null)];

  it("keeps the stored organization and its projects", () => {
    const scope = organizationScope(organizations, projects, "o2", null);
    expect(scope.organizationId).toBe("o2");
    expect(scope.projects.map((p) => p.id)).toEqual(["p2"]);
  });

  it("falls back to the organization of the stored project", () => {
    expect(organizationScope(organizations, projects, "gone", "p2").organizationId).toBe("o2");
  });

  it("falls back to the first organization that owns a project", () => {
    const scope = organizationScope([org("empty"), ...organizations], projects, null, null);
    expect(scope.organizationId).toBe("o1");
  });

  it("shows the first organization while no project exists yet", () => {
    const scope = organizationScope(organizations, [], null, null);
    expect(scope.organizationId).toBe("o1");
    expect(scope.projects).toEqual([]);
  });

  it("shows every project when asked, or without organizations", () => {
    expect(organizationScope(organizations, projects, ALL_PROJECTS, null).projects).toHaveLength(3);
    expect(organizationScope([], projects, "o1", null)).toEqual({
      organizationId: null,
      projects,
    });
  });
});

describe("initials", () => {
  it("takes the first letters of two words, or of one", () => {
    expect(initials("Acme Engineering")).toBe("AE");
    expect(initials("platform")).toBe("PL");
    expect(initials("  ")).toBe("?");
  });
});

describe("summarizeProject", () => {
  it("counts open tasks and live leases, and says unknown while loading", () => {
    const live = {
      holder_id: "a",
      epoch: 1,
      expires_at: "2026-11-24T12:05:00Z",
    } as TaskListItem["lease"];
    const summary = summarizeProject(
      project("p1", "o1"),
      {
        tasks: [task("t1", "done"), task("t2", "claimed", live), task("t3", "ready")],
        repositories: 2,
      },
      NOW,
    );
    expect(summary.openTasks).toBe(2);
    expect(summary.working).toBe(1);
    expect(summary.repositories).toBe(2);
    expect(summary.agents).toBeNull();
    expect(summarizeProject(project("p1", "o1"), {}, NOW).openTasks).toBeNull();
  });
});

describe("organizationNeeds", () => {
  it("sums needs across projects and names the first project of each", () => {
    const needs = organizationNeeds(
      [
        { projectId: "p1", tasks: [task("a", "ready")], changes: [] },
        { projectId: "p2", tasks: [task("b", "failed"), task("c", "blocked")], changes: [] },
      ],
      NOW,
    );
    expect(needs.failed).toEqual({ count: 2, projectId: "p2" });
    expect(needs.lease).toEqual({ count: 0, projectId: null });
  });
});

describe("setupSteps", () => {
  it("leaves out secrets when the deployment has no secret store", () => {
    const steps = setupSteps({
      connections: 1,
      projects: 1,
      repositories: 0,
      agents: 0,
      secrets: null,
    });
    expect(steps.map((step) => step.done)).toEqual([true, true, true, false, false]);
  });
});
