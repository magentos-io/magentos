import { describe, expect, it } from "vitest";
import { SHELL_CONNECTING, type ShellState, shellEnded, shellReducer, shellUrl } from "./shell";

const closed = { type: "closed" } as const;

describe("shellReducer", () => {
  it("opens on ready and ends with the exit code", () => {
    const open = shellReducer(SHELL_CONNECTING, { type: "message", message: { type: "ready" } });
    expect(open).toEqual({ kind: "open" });

    const exited = shellReducer(open, { type: "message", message: { type: "exit", code: 3 } });
    expect(exited).toEqual({ kind: "exited", code: 3 });
    // The close that follows an exit keeps the exit.
    expect(shellReducer(exited, closed)).toEqual(exited);
  });

  it("tells a missing shell from a lost connection", () => {
    expect(shellReducer(SHELL_CONNECTING, closed)).toEqual({ kind: "unreachable" });
    expect(shellReducer({ kind: "open" }, closed)).toEqual({ kind: "lost" });
  });

  it("keeps the server's refusal through the close", () => {
    const refused = shellReducer(SHELL_CONNECTING, {
      type: "message",
      message: { type: "error", code: "FORBIDDEN", message: "not for agents" },
    });
    expect(refused).toEqual({ kind: "refused", code: "FORBIDDEN", message: "not for agents" });
    expect(shellReducer(refused, closed)).toEqual(refused);
  });
});

describe("shellEnded", () => {
  it("is true once nothing runs any more", () => {
    const states: ShellState[] = [SHELL_CONNECTING, { kind: "open" }, { kind: "lost" }];
    expect(states.map(shellEnded)).toEqual([false, false, true]);
  });
});

describe("shellUrl", () => {
  it("uses wss behind https and keeps the port", () => {
    expect(shellUrl({ protocol: "https:", host: "magentos.example.com" })).toBe(
      "wss://magentos.example.com/shell/ws",
    );
    expect(shellUrl({ protocol: "http:", host: "localhost:8081" })).toBe(
      "ws://localhost:8081/shell/ws",
    );
  });
});
