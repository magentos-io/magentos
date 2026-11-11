import { describe, expect, it } from "vitest";
import { disableAgentCommand, requeueCommand } from "./commands";

describe("commands", () => {
  const id = "00000000-0000-0000-0000-000000000000";

  it("name the CLI command that makes the same request", () => {
    expect(requeueCommand(id, 2)).toBe(`magentos tasks requeue --task-id ${id} --extra-attempts 2`);
    expect(disableAgentCommand(id)).toBe(`magentos agents disable --agent-id ${id}`);
  });
});
