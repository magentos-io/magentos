// @vitest-environment jsdom
import { expect, test } from "vitest";
import { installMockApi, simulate } from "./mock-api";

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

test("analytics answers with figures for the whole console", async () => {
  const now = Date.now();
  const time = {
    from: new Date(now - 30 * 86_400_000).toISOString(),
    to: new Date(now + 3_600_000).toISOString(),
  };
  const query = (body: object) => call("POST", "/analytics/v1/query", body);

  const headline = await query({
    metrics: ["attempt.success_rate", "usage.cost", "change.throughput"],
    group_by: [],
    filters: [],
    time,
  });
  expect(headline.status).toBe(200);
  const [rate, cost, shipped] = headline.body.rows[0];
  expect(rate).toBeGreaterThan(0.4);
  expect(rate).toBeLessThan(1);
  expect(cost).toBeGreaterThan(0);
  expect(shipped).toBeGreaterThan(20);

  const agents = await query({
    metrics: ["attempt.ended"],
    group_by: ["agent"],
    filters: [],
    time,
  });
  expect(agents.body.rows.length).toBeGreaterThan(2);

  const skills = await query({
    metrics: ["skill.deliveries"],
    group_by: ["skill"],
    filters: [],
    time,
  });
  expect(skills.body.rows.length).toBeGreaterThan(2);

  const nodes = await query({
    metrics: ["guardrail.node_matches", "guardrail.node_evaluations"],
    group_by: ["guardrail", "node"],
    filters: [],
    time,
  });
  expect(nodes.body.rows.some((row: unknown[]) => row[1] === "when")).toBe(true);

  expect((await query({ metrics: ["nope"], group_by: [], filters: [], time })).status).toBe(400);
  const alerts = (await call("GET", "/analytics/v1/alerts")).body.rules;
  expect(alerts.some((rule: { state: { firing: boolean } }) => rule.state.firing)).toBe(true);
});

test("the pretend agents tell a story with a silent worker, a stuck lease, a refused change and a failure", async () => {
  for (let i = 0; i < 6; i += 1) {
    await call("POST", "/v1/tasks", { title: `Story ${i}`, repository_id: "r", base_sha: "abc" });
  }
  for (let i = 0; i < 60; i += 1) simulate();
  const tasks = (await call("GET", "/v1/tasks")).body.tasks as {
    status: string;
    lease: { expires_at: string; renewed_at: string } | null;
  }[];
  expect(tasks.some((task) => task.status === "failed")).toBe(true);
  expect(tasks.some((task) => task.status === "blocked")).toBe(true);
  const now = Date.now();
  const leased = tasks.filter((t) => ["claimed", "running"].includes(t.status) && t.lease);
  expect(leased.some((t) => Date.parse(t.lease?.expires_at ?? "") < now)).toBe(true);
});
