// @vitest-environment jsdom
import { expect, test } from "vitest";
import { installMockApi } from "./mock-api";

installMockApi();
const call = async (method: string, path: string, body?: unknown) => {
  const response = await fetch(path, { method, body: body ? JSON.stringify(body) : undefined });
  return { status: response.status, body: await response.json() };
};

test("the inventory works against the fake API", async () => {
  const org = (await call("GET", "/v1/organizations")).body.organizations[0].id;
  const list = (await call("GET", `/v1/organizations/${org}/skills`)).body.skills;
  expect(list.length).toBeGreaterThan(2);
  const draft = list.find((s: { status: string }) => s.status === "draft");
  const approved = await call("POST", `/v1/skills/${draft.id}/approve`, {
    content_hash: draft.content_hash,
  });
  expect(approved.body.status).toBe("approved");

  const project = (await call("GET", "/v1/projects")).body.projects[0].id;
  const set = (await call("GET", `/v1/guardrails/project/${project}`)).body;
  expect(set.document.guardrails.length).toBe(5);
  const verdict = await call("POST", "/v1/guardrails/simulate", {
    scope: "project",
    scope_id: project,
    draft: null,
    moment: "propose",
    target_ref: "refs/heads/feature",
    paths: ["infra/main.tf"],
    lines_changed: 10,
    actor: "agent",
    checks: {},
  });
  expect(verdict.body.verdict.type).toBe("deny");
  const saved = await call("PUT", `/v1/guardrails/project/${project}`, { guardrails: [] });
  expect(saved.body.version).toBe(4);
});
