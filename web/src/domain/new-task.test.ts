import { describe, expect, it } from "vitest";
import type { TaskListItem } from "@/gen/TaskListItem";
import type { TrackerIssue } from "@/gen/TrackerIssue";
import {
  createTaskRequest,
  dependencyCandidates,
  draftFromIssue,
  issueConflictHint,
  LONGEST_DESCRIPTION,
  type NewTaskDraft,
  newTaskCommands,
  newTaskProblem,
  parseRequirement,
  requirementLabel,
  takersHint,
  withRequirement,
} from "./new-task";

const SHA = "c0ffee1c0ffee1c0ffee1c0ffee1c0ffee1c0ffe";

const issue: TrackerIssue = {
  external_id: "acme/app#142",
  title: "Checkout button stays disabled",
  description: "Re-enable it once totals recompute.",
  state: "open",
  url: "https://github.com/acme/app/issues/142",
  labels: [],
  assignees: [],
  updated_at: null,
  version: null,
};

const draft = (change: Partial<NewTaskDraft> = {}): NewTaskDraft => ({
  repositoryId: "repo-1",
  title: "Fix login",
  description: "",
  priority: "0",
  baseSha: SHA,
  issue: null,
  requirements: [],
  dependsOn: null,
  ...change,
});

describe("parseRequirement", () => {
  it("adds the requires. prefix when it is missing", () => {
    expect(parseRequirement("lang=ts")).toEqual({ key: "requires.lang", value: "ts" });
    expect(parseRequirement(" requires.lang = rust ")).toEqual({
      key: "requires.lang",
      value: "rust",
    });
  });

  it("keeps a bare requirement, which accepts any value", () => {
    expect(parseRequirement("requires.gpu")).toEqual({ key: "requires.gpu", value: "" });
    expect(requirementLabel({ key: "requires.gpu", value: "" })).toBe("requires.gpu");
  });

  it("keeps = signs inside the value", () => {
    expect(parseRequirement("env=a=b")).toEqual({ key: "requires.env", value: "a=b" });
  });

  it("refuses an empty key or one with spaces", () => {
    expect(typeof parseRequirement("")).toBe("string");
    expect(typeof parseRequirement("requires.=x")).toBe("string");
    expect(typeof parseRequirement("my lang=ts")).toBe("string");
  });
});

describe("withRequirement", () => {
  it("replaces a requirement with the same key", () => {
    const list = withRequirement([{ key: "requires.lang", value: "ts" }], {
      key: "requires.lang",
      value: "rust",
    });
    expect(list).toEqual([{ key: "requires.lang", value: "rust" }]);
  });
});

describe("draftFromIssue", () => {
  it("takes the issue's title and body", () => {
    expect(draftFromIssue(issue)).toEqual({
      title: issue.title,
      description: issue.description,
    });
  });

  it("cuts a body longer than the API accepts", () => {
    const long = { ...issue, description: "x".repeat(LONGEST_DESCRIPTION + 5) };
    expect(draftFromIssue(long).description).toHaveLength(LONGEST_DESCRIPTION);
  });
});

describe("newTaskProblem", () => {
  it("accepts a complete draft", () => {
    expect(newTaskProblem(draft())).toBeNull();
  });

  it("names what is missing or out of bounds", () => {
    expect(newTaskProblem(draft({ repositoryId: "" }))).toMatch(/repository/);
    expect(newTaskProblem(draft({ title: "  " }))).toMatch(/title/);
    expect(newTaskProblem(draft({ baseSha: "main" }))).toMatch(/SHA/);
    expect(newTaskProblem(draft({ priority: "101" }))).toMatch(/priority/);
    expect(newTaskProblem(draft({ priority: "1.5" }))).toMatch(/priority/);
    expect(newTaskProblem(draft({ description: "x".repeat(LONGEST_DESCRIPTION + 1) }))).toMatch(
      /instructions/,
    );
  });
});

describe("createTaskRequest", () => {
  it("leaves out what is empty or the default", () => {
    expect(createTaskRequest(draft({ title: " Fix login ", baseSha: SHA.toUpperCase() }))).toEqual({
      repository_id: "repo-1",
      title: "Fix login",
      base_sha: SHA,
    });
  });

  it("links the issue it mirrors", () => {
    const request = createTaskRequest(
      draft({ description: "Body", priority: "5", issue: { connectionId: "conn-1", issue } }),
    );
    expect(request).toEqual({
      repository_id: "repo-1",
      title: "Fix login",
      base_sha: SHA,
      description: "Body",
      priority: 5,
      external_link: {
        connection_id: "conn-1",
        external_id: "acme/app#142",
        url: "https://github.com/acme/app/issues/142",
      },
    });
  });
});

describe("newTaskCommands", () => {
  it("creates, then tags and links the new task", () => {
    const lines = newTaskCommands(
      draft({
        title: "Fix it's login",
        issue: { connectionId: "conn-1", issue: { ...issue, url: null } },
        requirements: [{ key: "requires.lang", value: "ts" }],
        dependsOn: "task-0",
      }),
    );
    expect(lines).toEqual([
      `task_id=$(magentos tasks create --repository-id repo-1 --title 'Fix it'\\''s login' --base-sha ${SHA} --external-connection-id conn-1 --external-id acme/app#142 | jq -r .id)`,
      'magentos tags set task "$task_id" requires.lang=ts',
      'magentos tasks depend --task-id "$task_id" --on task-0',
    ]);
  });
});

describe("dependencyCandidates", () => {
  it("offers unfinished tasks, newest first", () => {
    const task = (id: string, status: string) => ({ id, status }) as TaskListItem;
    const list = [task("a", "ready"), task("b", "completed"), task("c", "claimed")];
    expect(dependencyCandidates(list).map((t) => t.id)).toEqual(["c", "a"]);
  });
});

describe("issueConflictHint", () => {
  it("recognizes an issue that already feeds a task", () => {
    expect(issueConflictHint("external ticket is already linked to a task")).toMatch(/one task/);
    expect(issueConflictHint("connection is not usable by the project")).toBeNull();
  });
});

describe("takersHint", () => {
  const lang = [{ key: "requires.lang", value: "ts" }];
  const agent = (name: string, tags?: { key: string; value: string }[]) => ({ name, tags });

  it("says who matches, as task_next would", () => {
    expect(
      takersHint(lang, [
        agent("runner-1", [{ key: "requires.lang", value: "ts" }]),
        agent("runner-2", [{ key: "requires.lang", value: "rust" }]),
      ]),
    ).toMatch(/^Only runner-1 matches/);
    expect(
      takersHint([{ key: "requires.lang", value: "" }], [agent("a", lang), agent("b", lang)]),
    ).toMatch(/^Every agent matches/);
  });

  it("covers no agents, no requirements, no taker, and tags still loading", () => {
    expect(takersHint(lang, [])).toMatch(/No agent is enrolled/);
    expect(takersHint([], [agent("a")])).toMatch(/Any agent/);
    expect(takersHint(lang, [agent("a")])).toMatch(/Reading/);
    expect(takersHint(lang, [agent("a", [])])).toMatch(/waits/);
  });
});
