// @vitest-environment jsdom
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PHASES } from "@/domain/atelier";
import { AgentCharacter, softOf, tintOf } from "./AgentCharacter";

describe("AgentCharacter", () => {
  it("keeps an agent's colour and its ground from one render to the next", () => {
    expect(tintOf("agent-1")).toBe(tintOf("agent-1"));
    expect(softOf("agent-1")).toBe(softOf("agent-1"));
  });

  it("is decorative and carries its phase", () => {
    const { container } = render(<AgentCharacter phase="stuck" tint="#d1246e" />);
    const svg = container.querySelector("svg");
    expect(svg?.getAttribute("aria-hidden")).toBe("true");
    expect(svg?.getAttribute("data-phase")).toBe("stuck");
  });

  it("draws every phase", () => {
    for (const phase of PHASES) {
      const { container, unmount } = render(<AgentCharacter phase={phase} tint="#2f6feb" />);
      expect(container.querySelector(`svg[data-phase="${phase}"]`)).not.toBeNull();
      unmount();
    }
  });
});
