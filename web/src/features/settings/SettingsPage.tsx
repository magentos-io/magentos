import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { getUserLabel, setToken, setUserLabel } from "@/api/session";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Prop } from "@/components/ui/prop";
import { CATALOG, type Danger } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";

const DANGER: Record<Danger, { label: string; color: string; how: string }> = {
  safe: { label: "SAFE", color: "var(--status-done)", how: "runs at once, offers undo" },
  confirm: { label: "CONFIRM", color: "var(--status-validating)", how: "asks first" },
  destructive: {
    label: "DESTRUCTIVE",
    color: "var(--destructive)",
    how: "asks and names the loss",
  },
};
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export function SettingsPage() {
  const { me, can, isOperator, project } = useWorkspace();
  const queryClient = useQueryClient();
  const [label, setLabel] = useState(getUserLabel() ?? "");

  return (
    <div className="flex max-w-[1100px] flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Settings</h1>

      <Card aria-label="Session">
        <CardHeader>
          <CardTitle>Session</CardTitle>
          <CardDescription>as GET /v1/me describes this token</CardDescription>
        </CardHeader>
        <div className="flex flex-col gap-0.5 px-3.5 py-2.5">
          <Prop label="Principal">{me.principal.kind}</Prop>
          {me.principal.kind === "agent" && (
            <Prop label="Agent" mono>
              {me.principal.agent_id}
            </Prop>
          )}
          <Prop label="Project">{project?.name ?? "—"}</Prop>
          <Prop label="API version" mono>
            {me.server_version}
          </Prop>
        </div>
        <div className="flex flex-wrap gap-2 border-t border-border px-3.5 py-3">
          <Button
            size="lg"
            variant="danger"
            onClick={() => {
              queryClient.clear();
              setToken(null);
            }}
          >
            Sign out
          </Button>
        </div>
      </Card>

      {isOperator && (
        <Card aria-label="User label">
          <CardHeader>
            <CardTitle>Acting as</CardTitle>
            <CardDescription>
              sent as X-Magentos-User: a label for the change log, never an access decision
            </CardDescription>
          </CardHeader>
          <form
            className="flex flex-wrap items-center gap-2 px-3.5 py-3"
            onSubmit={(event) => {
              event.preventDefault();
              const value = label.trim();
              if (value && !UUID.test(value)) {
                toast.error("The label is a user ID (a UUID).");
                return;
              }
              setUserLabel(value || null);
              toast.success(value ? "Your writes are labelled with this user" : "Label cleared");
            }}
          >
            <label htmlFor="user-label" className="sr-only">
              User ID
            </label>
            <Input
              id="user-label"
              value={label}
              onChange={(event) => setLabel(event.target.value)}
              placeholder="user UUID, from magentos get users"
              className="w-[340px] max-w-full font-mono"
            />
            <Button type="submit" size="lg">
              Save
            </Button>
          </form>
        </Card>
      )}

      <Card aria-label="Operations catalog">
        <CardHeader>
          <CardTitle>Operations</CardTitle>
          <CardDescription>
            magentos_ops::CATALOG, exported to src/gen/ops.ts; the CLI and the TUI use the same one
          </CardDescription>
        </CardHeader>
        <div className="overflow-x-auto">
          <table className="w-full min-w-[640px] border-collapse text-xs">
            <thead>
              <tr className="text-left text-[11px] font-semibold text-faint">
                <th className="border-b border-row px-3.5 py-2 font-semibold">ID</th>
                <th className="border-b border-row px-3.5 py-2 font-semibold">TITLE</th>
                <th className="border-b border-row px-3.5 py-2 font-semibold">CAPABILITY</th>
                <th className="border-b border-row px-3.5 py-2 font-semibold">DANGER</th>
                <th className="border-b border-row px-3.5 py-2 font-semibold">OFFERED TO YOU</th>
              </tr>
            </thead>
            <tbody>
              {CATALOG.map((spec) => (
                <tr key={spec.id}>
                  <td className="border-b border-row px-3.5 py-2 font-mono text-soft">{spec.id}</td>
                  <td className="border-b border-row px-3.5 py-2">{spec.title}</td>
                  <td className="border-b border-row px-3.5 py-2 font-mono text-muted-foreground">
                    {spec.capability}
                  </td>
                  <td className="border-b border-row px-3.5 py-2">
                    <span
                      className="text-[11px] font-bold tracking-[0.06em]"
                      style={{ color: DANGER[spec.danger].color }}
                    >
                      {DANGER[spec.danger].label}
                    </span>{" "}
                    <span className="text-muted-foreground">{DANGER[spec.danger].how}</span>
                  </td>
                  <td className="border-b border-row px-3.5 py-2">
                    {can(spec.capability) ? "yes" : "no"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Card>

      <Card aria-label="Capabilities">
        <CardHeader>
          <CardTitle>Capabilities</CardTitle>
          <CardDescription>
            the console shows only what this list allows; the API still checks every call
          </CardDescription>
        </CardHeader>
        <div className="flex flex-wrap gap-1.5 px-3.5 py-3">
          {me.capabilities.map((capability) => (
            <span
              key={capability}
              className="rounded-full border border-border-strong px-2 font-mono text-[11px] leading-5 text-soft"
            >
              {capability}
            </span>
          ))}
        </div>
      </Card>
    </div>
  );
}
