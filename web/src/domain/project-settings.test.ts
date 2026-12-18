import { describe, expect, it } from "vitest";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { SecretResponse } from "@/gen/SecretResponse";
import {
  descendantCounts,
  effectiveSecrets,
  eligibleConnections,
  leaseSecondsProblem,
  nameProblem,
  overriddenNames,
  secretNameProblem,
} from "./project-settings";

const secret = (name: string, kind: "project" | "organization"): SecretResponse => ({
  name,
  scope: { kind, id: kind === "project" ? "p" : "o" },
  environment: null,
  exposure: "checks",
  version: 1,
  created_at: "2026-11-24T10:00:00Z",
  updated_at: "2026-11-24T10:00:00Z",
});

describe("leaseSecondsProblem", () => {
  it("accepts the bounds the API accepts", () => {
    expect(leaseSecondsProblem("60")).toBeNull();
    expect(leaseSecondsProblem("1800")).toBeNull();
  });

  it("refuses what the API refuses", () => {
    expect(leaseSecondsProblem("59")).not.toBeNull();
    expect(leaseSecondsProblem("1801")).not.toBeNull();
    expect(leaseSecondsProblem("90.5")).not.toBeNull();
    expect(leaseSecondsProblem("")).not.toBeNull();
  });
});

describe("nameProblem", () => {
  it("wants a printable name of at most 200 characters", () => {
    expect(nameProblem("checkout")).toBeNull();
    expect(nameProblem("  ")).not.toBeNull();
    expect(nameProblem("a".repeat(201))).not.toBeNull();
    expect(nameProblem("bad\nname")).not.toBeNull();
  });
});

describe("secretNameProblem", () => {
  it("accepts an upper-case environment variable", () => {
    expect(secretNameProblem("STRIPE_TEST_KEY")).toBeNull();
    expect(secretNameProblem("_X1")).toBeNull();
  });

  it("refuses other shapes and the runner's names", () => {
    expect(secretNameProblem("lower")).not.toBeNull();
    expect(secretNameProblem("1ABC")).not.toBeNull();
    expect(secretNameProblem("PATH")).not.toBeNull();
    expect(secretNameProblem("GIT_TOKEN")).not.toBeNull();
    expect(secretNameProblem("MAGENTOS_TOKEN")).not.toBeNull();
  });
});

describe("eligibleConnections", () => {
  const connection = (id: string, owner: ConnectionResponse["owner"]): ConnectionResponse => ({
    id,
    mrn: `mrn:io.magentos:connection:${id}`,
    owner,
    provider: "github",
    auth_method: "o_auth",
    provider_config: {},
    name: id,
    status: "active",
    created_at: "2026-11-24T10:00:00Z",
  });
  const project: ProjectResponse = {
    id: "p1",
    mrn: "mrn:io.magentos:project:p1",
    name: "checkout",
    owner: { owner_type: "organization", owner_id: "o1" },
    max_lease_seconds: 300,
    created_at: "2026-11-24T10:00:00Z",
  };

  it("keeps the project's own connections and its owner's", () => {
    const result = eligibleConnections(
      [
        connection("own", { owner_type: "project", owner_id: "p1" }),
        connection("org", { owner_type: "organization", owner_id: "o1" }),
        connection("other-org", { owner_type: "organization", owner_id: "o2" }),
        connection("other-project", { owner_type: "project", owner_id: "p2" }),
        connection("user", { owner_type: "user", owner_id: "o1" }),
      ],
      project,
    );
    expect(result.map((entry) => entry.id)).toEqual(["own", "org"]);
  });
});

describe("descendantCounts", () => {
  it("counts every node below the root by kind", () => {
    const counts = descendantCounts({
      resource: "project",
      id: "p",
      name: "checkout",
      children: [
        {
          resource: "repository",
          id: "r",
          name: "app",
          children: [
            { resource: "task", id: "t1", name: "a", children: [] },
            { resource: "task", id: "t2", name: "b", children: [] },
          ],
        },
      ],
    });
    expect(counts).toEqual({ repository: 1, task: 2 });
  });
});

describe("effectiveSecrets", () => {
  it("lets a project secret hide the owner's of the same name", () => {
    const result = effectiveSecrets(
      [secret("NPM_TOKEN", "project")],
      [secret("NPM_TOKEN", "organization"), secret("SENTRY_DSN", "organization")],
    );
    expect(result.map((entry) => [entry.name, entry.inherited])).toEqual([
      ["NPM_TOKEN", false],
      ["SENTRY_DSN", true],
    ]);
  });
});

describe("overriddenNames", () => {
  it("lists the owner's names the project's own secrets hide", () => {
    const own = [secret("B", "project"), secret("A", "project"), secret("C", "project")];
    const owner = [
      secret("A", "organization"),
      secret("B", "organization"),
      secret("D", "organization"),
    ];
    expect(overriddenNames(own, owner)).toEqual(["A", "B"]);
    expect(overriddenNames(own, [])).toEqual([]);
  });
});
