/**
 * The web shell's connection, as the Shell screen shows it. The server's
 * messages are in `gen/ShellServerMessage`; this only folds them into a state.
 */
import type { ShellErrorCode } from "@/gen/ShellErrorCode";
import type { ShellServerMessage } from "@/gen/ShellServerMessage";
import type { Tone } from "./status";

export type ShellState =
  | { kind: "connecting" }
  | { kind: "open" }
  | { kind: "exited"; code: number | null }
  | { kind: "refused"; code: ShellErrorCode; message: string }
  /** The socket closed before the shell answered: no shell runs behind this origin. */
  | { kind: "unreachable" }
  /** The socket closed after the session started, without an exit. */
  | { kind: "lost" };

export type ShellEvent = { type: "message"; message: ShellServerMessage } | { type: "closed" };

export const SHELL_CONNECTING: ShellState = { kind: "connecting" };

export function shellReducer(state: ShellState, event: ShellEvent): ShellState {
  if (event.type === "closed") {
    if (state.kind === "connecting") return { kind: "unreachable" };
    if (state.kind === "open") return { kind: "lost" };
    return state;
  }
  const { message } = event;
  switch (message.type) {
    case "ready":
      return state.kind === "connecting" ? { kind: "open" } : state;
    case "exit":
      return { kind: "exited", code: message.code };
    case "error":
      return { kind: "refused", code: message.code, message: message.message };
  }
}

/** Whether the session is over, so the screen offers a new one. */
export function shellEnded(state: ShellState): boolean {
  return state.kind !== "connecting" && state.kind !== "open";
}

/** The status line under the terminal. */
export function describeShell(state: ShellState): { label: string; tone: Tone } {
  switch (state.kind) {
    case "connecting":
      return { label: "Connecting…", tone: "validating" };
    case "open":
      return { label: "Connected", tone: "done" };
    case "exited":
      return {
        label: state.code === null ? "Ended by a signal" : `Exited with code ${state.code}`,
        tone: state.code === 0 ? "ready" : "stale",
      };
    case "refused":
      return { label: state.message, tone: "failed" };
    case "unreachable":
      return {
        label: "No shell answers on this origin. It runs only where the deployment offers it.",
        tone: "failed",
      };
    case "lost":
      return { label: "Connection lost", tone: "stale" };
  }
}

/** The shell's WebSocket URL on the console's own origin. */
export function shellUrl(location: { protocol: string; host: string }): string {
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  return `${scheme}//${location.host}/shell/ws`;
}
