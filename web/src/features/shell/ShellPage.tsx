import "@xterm/xterm/css/xterm.css";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import { useEffect, useRef, useState } from "react";
import { openShell } from "@/api/shell";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { StatusDot } from "@/components/ui/status-dot";
import { describeShell, SHELL_CONNECTING, type ShellState, shellEnded } from "@/domain/shell";
import { SHELL_USE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

/** The console's colors, read from its design tokens. */
function terminalTheme(element: HTMLElement) {
  const style = getComputedStyle(element);
  const token = (name: string) => style.getPropertyValue(name).trim() || undefined;
  return {
    background: token("--panel"),
    foreground: token("--foreground"),
    cursor: token("--foreground"),
    selectionBackground: token("--selected"),
    blue: token("--status-claimed"),
    green: token("--status-done"),
    magenta: token("--status-proposed"),
    red: token("--status-failed"),
    yellow: token("--status-validating"),
  };
}

/** One session in one terminal; a new key starts a new session. */
function ShellTerminal({ onState }: { onState: (state: ShellState) => void }) {
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const element = host.current;
    if (!element) return;
    const terminal = new Terminal({
      cursorBlink: true,
      fontFamily: '"JetBrains Mono Variable", ui-monospace, monospace',
      fontSize: 13,
      scrollback: 5000,
      theme: terminalTheme(element),
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.open(element);
    fit.fit();
    onState(SHELL_CONNECTING);
    const connection = openShell({
      cols: terminal.cols,
      rows: terminal.rows,
      onOutput: (bytes) => terminal.write(bytes),
      onState,
    });
    const typing = terminal.onData(connection.write);
    const sizing = terminal.onResize(({ cols, rows }) => connection.resize(cols, rows));
    const observer = new ResizeObserver(() => fit.fit());
    observer.observe(element);
    terminal.focus();
    return () => {
      observer.disconnect();
      typing.dispose();
      sizing.dispose();
      connection.close();
      terminal.dispose();
    };
  }, [onState]);

  return <div ref={host} className="min-h-0 flex-1 p-2" />;
}

export function ShellPage() {
  const { can } = useWorkspace();
  // Bumped to start a new session once one has ended.
  const [session, setSession] = useState(0);
  const [state, setState] = useState<ShellState>(SHELL_CONNECTING);

  if (!can(SHELL_USE)) {
    return (
      <div className="px-[clamp(16px,3vw,40px)] py-6">
        <Empty>
          The web shell is not offered here: it is for the operator, on a deployment that turns it
          on.
        </Empty>
      </div>
    );
  }

  const status = describeShell(state);
  return (
    <div className="flex flex-col gap-3 px-[clamp(16px,3vw,40px)] pt-[18px] pb-6">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Shell</h1>
        <span className="text-xs text-muted-foreground">
          <code className="font-mono">magentos</code> in a container, under your token · the session
          and its files end when you leave
        </span>
      </div>
      <div className="flex h-[70dvh] min-h-[320px] flex-col overflow-hidden rounded-lg border border-border bg-panel">
        <ShellTerminal key={session} onState={setState} />
        <div className="flex min-h-9 items-center gap-2 border-t border-border px-3 text-xs text-soft">
          <StatusDot tone={status.tone} />
          <span className="truncate" role="status">
            {status.label}
          </span>
          <span className="flex-1" />
          {shellEnded(state) && (
            <Button size="sm" onClick={() => setSession((count) => count + 1)}>
              New session
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}
