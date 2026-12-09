import { describe, expect, it } from "vitest";
import { enrolledFiles, envFile, isFileName, mcpConfig, runnerAgentFile } from "./enroll";

const agent = { id: "a1", name: "claude-1", harness: "claude-code", model: null };
const token = { token: "mag_x", expires_at: "2026-11-27T20:00:00Z" };

describe("enroll", () => {
  it("puts the token in .env only", () => {
    expect(envFile("mag_x", "http://localhost:8080/")).toBe(
      "MAGENTOS_TOKEN=mag_x\nMAGENTOS_API_URL=http://localhost:8080\n",
    );
    const config = JSON.parse(mcpConfig("http://localhost:8080/"));
    expect(config.mcpServers.magentos.env).toEqual({
      MAGENTOS_API_URL: "http://localhost:8080",
      // biome-ignore lint/suspicious/noTemplateCurlyInString: the harness expands it, not JavaScript
      MAGENTOS_TOKEN: "${MAGENTOS_TOKEN}",
    });
    expect(mcpConfig("http://x")).not.toContain("mag_");
  });

  it("writes the runner's agent file as the CLI does, without empty variables", () => {
    expect(runnerAgentFile(agent, token, "http://localhost:8080/")).toBe(
      "MAGENTOS_API_URL=http://localhost:8080\n" +
        "MAGENTOS_AGENT_ID=a1\n" +
        "MAGENTOS_AGENT_NAME=claude-1\n" +
        "MAGENTOS_AGENT_HARNESS=claude-code\n" +
        "MAGENTOS_TOKEN=mag_x\n" +
        "MAGENTOS_TOKEN_EXPIRES_AT=2026-11-27T20:00:00Z\n",
    );
  });

  it("hands the runner its files and an MCP harness its own, the token in one only", () => {
    const runner = enrolledFiles("runner", agent, token, "http://x");
    expect(runner.map((file) => file.path)).toEqual([
      ".magentos/agents/claude-1.env",
      ".magentos.toml",
    ]);
    expect(runner[1]?.text).not.toContain("mag_");
    expect(runner[1]?.text).toMatch(/^version = 1/);
    const mcp = enrolledFiles("mcp", agent, token, "http://x");
    expect(mcp.map((file) => file.path)).toEqual([".env", ".mcp.json"]);
    expect(mcp.filter((file) => file.text.includes("mag_x"))).toHaveLength(1);
  });

  it("takes only names the runner can make a file of", () => {
    expect(isFileName("claude-runner-1")).toBe(true);
    expect(isFileName("a.b_c")).toBe(true);
    expect(isFileName(".hidden")).toBe(false);
    expect(isFileName("two words")).toBe(false);
    expect(isFileName("a/b")).toBe(false);
  });
});
