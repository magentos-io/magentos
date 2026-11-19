/**
 * The web shell's socket (docs/SHELL.md). The token goes in the first
 * message, never in the URL, so it stays out of proxy and server logs.
 */
import { SHELL_CONNECTING, type ShellState, shellReducer, shellUrl } from "@/domain/shell";
import type { ShellClientMessage } from "@/gen/ShellClientMessage";
import type { ShellServerMessage } from "@/gen/ShellServerMessage";
import { getToken, getUserLabel } from "./session";

/** WebSocket subprotocol, `SHELL_PROTOCOL` in magentos-contracts. */
const SHELL_PROTOCOL = "io.magentos.shell.v1";

export type ShellConnection = {
  /** Sends what the person typed or pasted. */
  write: (data: string) => void;
  resize: (cols: number, rows: number) => void;
  close: () => void;
};

export function openShell({
  cols,
  rows,
  onOutput,
  onState,
}: {
  cols: number;
  rows: number;
  onOutput: (bytes: Uint8Array) => void;
  onState: (state: ShellState) => void;
}): ShellConnection {
  const socket = new WebSocket(shellUrl(window.location), SHELL_PROTOCOL);
  socket.binaryType = "arraybuffer";
  const encoder = new TextEncoder();
  let state: ShellState = SHELL_CONNECTING;
  const update = (next: ShellState) => {
    state = next;
    onState(state);
  };
  const control = (message: ShellClientMessage) => {
    if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
  };

  socket.addEventListener("open", () => {
    control({ type: "start", token: getToken() ?? "", user: getUserLabel(), cols, rows });
  });
  socket.addEventListener("message", (event: MessageEvent<ArrayBuffer | string>) => {
    if (typeof event.data === "string") {
      update(
        shellReducer(state, {
          type: "message",
          message: JSON.parse(event.data) as ShellServerMessage,
        }),
      );
    } else {
      onOutput(new Uint8Array(event.data));
    }
  });
  socket.addEventListener("close", () => update(shellReducer(state, { type: "closed" })));

  return {
    write: (data) => {
      if (socket.readyState === WebSocket.OPEN && state.kind === "open") {
        socket.send(encoder.encode(data));
      }
    },
    resize: (cols, rows) => control({ type: "resize", cols, rows }),
    close: () => socket.close(),
  };
}
