import { describe, expect, it } from "vitest";
import { buckets, countBy } from "./buckets";

describe("buckets", () => {
  it("count items per bucket and fill empty buckets with zero", () => {
    const now = new Date(2026, 10, 11, 13, 30).getTime();
    const slots = buckets("24h", now);
    const inLast = new Date((slots.at(-1)?.start ?? 0) + 60_000).toISOString();

    const rows = countBy(
      [{ at: inLast }, { at: inLast }],
      (item) => item.at,
      () => "claims",
      ["claims", "proposals"],
      "24h",
      now,
    );

    expect(rows).toHaveLength(24);
    expect(rows.at(-1)).toMatchObject({ claims: 2, proposals: 0 });
    expect(rows[0]).toMatchObject({ claims: 0, proposals: 0 });
  });
});
