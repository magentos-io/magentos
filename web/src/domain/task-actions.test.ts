import { describe, expect, it } from "vitest";
import { rankTaskActions, type TaskActionState } from "./task-actions";

const all = { release: true, review: true, requeue: true, talk: true, edit: true, delete: true };
const idle: TaskActionState = {
  stuck: false,
  live: false,
  changeOpen: false,
  requeueable: false,
  may: all,
};

describe("rankTaskActions", () => {
  it("leaves a ready task without a main action, deleting in the menu", () => {
    expect(rankTaskActions(idle)).toEqual({ primary: null, shown: ["edit"], more: ["delete"] });
  });

  it("asks to talk to the agent while it works, and keeps releasing at hand", () => {
    expect(rankTaskActions({ ...idle, live: true })).toEqual({
      primary: "talk",
      shown: ["edit"],
      more: ["release", "delete"],
    });
  });

  it("puts a stuck lease first, before a change to decide", () => {
    const ranked = rankTaskActions({ ...idle, stuck: true, changeOpen: true });
    expect(ranked.primary).toBe("release");
    expect(ranked.more).toEqual(["delete"]);
  });

  it("asks for a review when a change waits", () => {
    expect(rankTaskActions({ ...idle, live: true, changeOpen: true }).primary).toBe("review");
  });

  it("offers to requeue a failed task", () => {
    const ranked = rankTaskActions({ ...idle, requeueable: true });
    expect(ranked.primary).toBe("requeue");
    expect(ranked.more).toEqual(["delete"]);
  });

  it("offers only what the caller may do", () => {
    const none = { release: false, review: false, requeue: false, talk: false, edit: false };
    expect(
      rankTaskActions({
        stuck: true,
        live: false,
        changeOpen: true,
        requeueable: true,
        may: { ...none, delete: false },
      }),
    ).toEqual({ primary: null, shown: [], more: [] });
    expect(
      rankTaskActions({ ...idle, live: true, changeOpen: true, may: { ...all, review: false } })
        .primary,
    ).toBe("talk");
  });
});
