import { describe, expect, it } from "vitest";
import { envFile, mcpConfig } from "./enroll";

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
});
