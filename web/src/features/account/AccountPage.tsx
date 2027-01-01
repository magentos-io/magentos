import { useQueryClient } from "@tanstack/react-query";
import { signOut } from "@/api/sign-in";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Prop } from "@/components/ui/prop";
import { CATALOG, type Danger } from "@/gen/ops";
import { useWorkspace } from "@/workspace/context";
import { ConnectedAppsCard } from "./ConnectedAppsCard";
import { PreferencesCard } from "./PreferencesCard";

const DANGER: Record<Danger, { label: string; color: string; how: string }> = {
  safe: { label: "SAFE", color: "var(--status-done)", how: "runs at once, offers undo" },
  confirm: { label: "CONFIRM", color: "var(--status-validating)", how: "asks first" },
  destructive: {
    label: "DESTRUCTIVE",
    color: "var(--destructive)",
    how: "asks and names the loss",
  },
};

export function AccountPage() {
  const { me, can, project } = useWorkspace();
  const queryClient = useQueryClient();

  return (
    <div className="flex max-w-[1100px] flex-col gap-4 px-[clamp(16px,3vw,40px)] pt-[18px] pb-8">
      <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Account &amp; token</h1>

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
          {me.principal.kind === "user" && (
            <>
              <Prop label="User" mono>
                {me.principal.user_id}
              </Prop>
              <Prop label="Role">{me.principal.admin ? "administrator" : "member"}</Prop>
            </>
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
              void signOut();
            }}
          >
            Sign out
          </Button>
        </div>
      </Card>

      {me.principal.kind === "user" && <PreferencesCard />}
      {me.principal.kind === "user" && <ConnectedAppsCard />}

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
