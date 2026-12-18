import { describe, expect, it } from "vitest";
import { freshNeeds, type Need, needHeadline, needKey, titleWith } from "./attention";

const need = (extra: Partial<Need>): Need => ({
  kind: "review",
  taskId: "t1",
  title: "Fix the build",
  since: 0,
  task: null,
  lease: null,
  changeId: null,
  changeStatus: null,
  ...extra,
});

describe("needKey", () => {
  it("tells needs apart, and a lease's epochs apart", () => {
    const lease = (epoch: number) => ({ epoch }) as unknown as NonNullable<Need["lease"]>;
    expect(needKey(need({ kind: "silent", lease: lease(1) }))).not.toBe(
      needKey(need({ kind: "silent", lease: lease(2) })),
    );
    expect(needKey(need({ changeId: "c1" }))).not.toBe(needKey(need({ changeId: "c2" })));
    expect(needKey(need({}))).toBe(needKey(need({})));
  });
});

describe("freshNeeds", () => {
  it("keeps only what was not seen", () => {
    const old = need({ taskId: "old" });
    const added = need({ taskId: "new" });
    expect(freshNeeds([old, added], new Set([needKey(old)]))).toEqual([added]);
    expect(freshNeeds([old], new Set([needKey(old)]))).toEqual([]);
  });

  it("drops a need once it is answered, so it is told again if it returns", () => {
    const n = need({});
    expect(freshNeeds([n], new Set())).toEqual([n]);
    expect(freshNeeds([], new Set([needKey(n)]))).toEqual([]);
  });
});

describe("titleWith", () => {
  it("puts the count first, and nothing for none", () => {
    expect(titleWith(0, "Magentos")).toBe("Magentos");
    expect(titleWith(3, "Magentos")).toBe("(3) Magentos");
    expect(titleWith(250, "Magentos")).toBe("(99+) Magentos");
  });
});

describe("needHeadline", () => {
  it("names the agent and the task", () => {
    expect(needHeadline(need({ kind: "silent" }), "Ada")).toBe("Ada went quiet on “Fix the build”");
    expect(needHeadline(need({ kind: "approve" }))).toBe("Ready to approve: “Fix the build”");
  });
});
