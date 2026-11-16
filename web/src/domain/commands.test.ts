import { describe, expect, it } from "vitest";
import { disableAgentCommand, enrollCommand, requeueCommand, updateTaskCommand } from "./commands";

describe("commands", () => {
  const id = "00000000-0000-0000-0000-000000000000";

  it("name the CLI command that makes the same request", () => {
    expect(requeueCommand(id, 2)).toBe(`magentos tasks requeue --task-id ${id} --extra-attempts 2`);
    expect(disableAgentCommand(id)).toBe(`magentos agents disable --agent-id ${id}`);
  });

  it("name what an edit changes, and quote what the shell would split", () => {
    expect(updateTaskCommand(id, { priority: -3 })).toBe(
      `magentos tasks update --task-id ${id} --priority -3`,
    );
    expect(updateTaskCommand(id, { title: "Fix it's login" })).toBe(
      String.raw`magentos tasks update --task-id ${id} --title 'Fix it'\''s login'`,
    );
    expect(enrollCommand(id, { name: "claude-1", harness: "claude-code", ttl: "8h" })).toBe(
      `magentos agents enroll claude-1 --project-id ${id} --harness claude-code --ttl 8h`,
    );
  });
});
