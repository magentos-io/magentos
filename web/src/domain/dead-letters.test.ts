import { describe, expect, it } from "vitest";
import type { DeadLetterResponse } from "@/gen/DeadLetterResponse";
import { deadLetterTarget, destinationCounts, destinationLabel } from "./dead-letters";

const letter = (
  aggregate_type: string,
  destination = "io.magentos.integration",
): DeadLetterResponse => ({
  id: "0f3c9a2e-1111-4222-8333-444455556666",
  mrn: "mrn:io.magentos:delivery:0f3c9a2e-1111-4222-8333-444455556666",
  destination,
  event_type: "io.magentos.change.proposed.v1",
  aggregate_type,
  aggregate_id: "7f3a0000-1111-4222-8333-444455556666",
  attempts: 8,
  last_error: "timeout",
  dead_lettered_at: "2026-11-27T10:00:00Z",
});

describe("deadLetterTarget", () => {
  it("opens tasks and changes", () => {
    expect(deadLetterTarget(letter("task"))).toEqual({
      kind: "task",
      id: "7f3a0000-1111-4222-8333-444455556666",
      label: "TSK-7F3A",
    });
    expect(deadLetterTarget(letter("change"))).toMatchObject({ kind: "change", label: "CHG-7F3A" });
  });

  it("names any other resource by its type and a short ID", () => {
    expect(deadLetterTarget(letter("repository"))).toEqual({
      kind: "other",
      label: "repository 7f3a0000…",
    });
  });
});

describe("destinationLabel", () => {
  it("drops the namespace only", () => {
    expect(destinationLabel("io.magentos.integration")).toBe("integration");
    expect(destinationLabel("webhook")).toBe("webhook");
  });
});

describe("destinationCounts", () => {
  it("puts the fullest destination first, then by name", () => {
    const letters = [
      letter("task", "io.magentos.b"),
      letter("task", "io.magentos.a"),
      letter("task", "io.magentos.c"),
      letter("task", "io.magentos.c"),
    ];
    expect(destinationCounts(letters)).toEqual([
      { destination: "io.magentos.c", count: 2 },
      { destination: "io.magentos.a", count: 1 },
      { destination: "io.magentos.b", count: 1 },
    ]);
  });
});
