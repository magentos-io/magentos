import { describe, expect, it } from "vitest";
import type { RepositoryHeadResponse } from "@/gen/RepositoryHeadResponse";
import type { TrackerIssue } from "@/gen/TrackerIssue";
import {
  type AskDraft,
  askIssueRequest,
  askProblem,
  askTaskRequest,
  askTitle,
  discusses,
  LONGEST_TITLE,
} from "./ask";

const head: RepositoryHeadResponse = {
  repository_id: "r",
  ref: "refs/heads/main",
  sha: "a".repeat(40),
  connection_id: "c",
  target: "acme/app",
};
const draft = (changes: Partial<AskDraft> = {}): AskDraft => ({
  mode: "task",
  agentId: "agent-1",
  agentName: "Ada",
  message: "Speed up the login\nIt takes 4 seconds on the staging box.",
  repositoryId: "r",
  head,
  openIssue: false,
  ...changes,
});
const issue: TrackerIssue = {
  external_id: "acme/app#12",
  title: "Speed up the login",
  description: "",
  state: "open",
  url: "https://github.com/acme/app/issues/12",
  labels: [],
  assignees: [],
  updated_at: null,
  version: null,
};

describe("askTitle", () => {
  it("takes the first line that says something", () => {
    expect(askTitle("\n  Fix the build  \nthen the docs")).toBe("Fix the build");
  });

  it("cuts a long line at a word", () => {
    const title = askTitle(`${"word ".repeat(40)}end`);
    expect([...title].length).toBeLessThanOrEqual(LONGEST_TITLE);
    expect(title.endsWith("word…")).toBe(true);
  });
});

describe("askProblem", () => {
  it("asks for a message, a repository, and its head in turn", () => {
    expect(askProblem(draft({ message: "  " }))).toBe("Tell Ada what to do.");
    expect(askProblem(draft({ repositoryId: "" }))).toBe("Pick the repository it works in.");
    expect(askProblem(draft({ head: null }))).toMatch(/Reading/);
    expect(askProblem(draft())).toBeNull();
  });
});

describe("a discussion", () => {
  it("is what a message opens unless a task is asked for", () => {
    const hello = draft({ mode: undefined, message: "hello", openIssue: true });
    expect(discusses(hello)).toBe(true);
    expect(askTaskRequest(hello, head, null)).toEqual({
      repository_id: "r",
      title: "hello",
      description: "hello",
      base_sha: head.sha,
      assigned_agent_id: "agent-1",
      kind: "discussion",
    });
    expect(askProblem(draft({ mode: "discuss", message: " " }))).toBe("Say something to Ada.");
  });
});

describe("askTaskRequest", () => {
  it("assigns the task to the agent on the head commit", () => {
    expect(askTaskRequest(draft(), head, null)).toEqual({
      repository_id: "r",
      title: "Speed up the login",
      description: "Speed up the login\nIt takes 4 seconds on the staging box.",
      base_sha: head.sha,
      assigned_agent_id: "agent-1",
    });
  });

  it("links the issue it opened through the repository's connection", () => {
    expect(askTaskRequest(draft(), head, issue).external_link).toEqual({
      connection_id: "c",
      external_id: "acme/app#12",
      url: "https://github.com/acme/app/issues/12",
    });
  });

  it("opens the issue in the repository's tracker, saying who was asked", () => {
    const request = askIssueRequest(draft(), head);
    expect(request.target).toBe("acme/app");
    expect(request.title).toBe("Speed up the login");
    expect(request.description).toMatch(/Asked of Ada from Magentos/);
  });
});
