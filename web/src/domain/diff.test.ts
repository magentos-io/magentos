import { describe, expect, it } from "vitest";
import { patchLines, totals } from "./diff";

describe("patchLines", () => {
  it("reads each line by its first character", () => {
    const patch = [
      "@@ -1,3 +1,3 @@ fn main()",
      " let a = 1;",
      "-let retries = 2;",
      "+let retries = 3;",
      "\\ No newline at end of file",
      "",
    ].join("\n");

    expect(patchLines(patch)).toEqual([
      { kind: "hunk", text: "@@ -1,3 +1,3 @@ fn main()" },
      { kind: "context", text: " let a = 1;" },
      { kind: "removed", text: "-let retries = 2;" },
      { kind: "added", text: "+let retries = 3;" },
      { kind: "note", text: "\\ No newline at end of file" },
    ]);
  });

  it("keeps a blank line inside a hunk and drops only the trailing newline", () => {
    expect(patchLines("@@ -1 +1 @@\n\n+x\n").map((line) => line.kind)).toEqual([
      "hunk",
      "context",
      "added",
    ]);
  });

  it("reads a line of a removed `--` comment as removed, not as a header", () => {
    expect(patchLines("--- a comment")[0]?.kind).toBe("removed");
  });

  it("has no lines for an empty patch", () => {
    expect(patchLines("")).toEqual([]);
  });
});

describe("totals", () => {
  it("adds what each file reports", () => {
    expect(
      totals([
        { additions: 4, deletions: 1 },
        { additions: 0, deletions: 1 },
      ]),
    ).toEqual({ additions: 4, deletions: 2 });
    expect(totals([])).toEqual({ additions: 0, deletions: 0 });
  });
});
