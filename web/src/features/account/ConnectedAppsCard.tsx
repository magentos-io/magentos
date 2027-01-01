/**
 * The programs a person let act as one of their agents, such as an MCP
 * client that signed in through the browser. Each holds a session that ends
 * when the person ends it here, when the agent is disabled, or when it
 * expires (`GET /identity/v1/oauth/sessions`).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import {
  OperationDialog,
  OperationError,
  OperationFooter,
} from "@/components/operations/OperationDialog";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { AlertDialogDescription, AlertDialogTitle } from "@/components/ui/dialog";
import { age, shortId } from "@/domain/format";
import type { ConnectedSessionResponse } from "@/gen/ConnectedSessionResponse";
import type { ListConnectedSessionsResponse } from "@/gen/ListConnectedSessionsResponse";

const SESSIONS = ["identity", "connected-sessions"] as const;
const SESSION_END = "io.magentos.connected-session.end";

const sessionPath = (id: string) => `/identity/v1/oauth/sessions/${id}`;

/** The agent a session acts as: its name, or its short identifier. */
const agentLabel = (session: ConnectedSessionResponse) =>
  session.agent_name ?? shortId("AGT", session.agent_id);

export function ConnectedAppsCard() {
  const sessions = useQuery({
    queryKey: SESSIONS,
    queryFn: ({ signal }) =>
      api.get<ListConnectedSessionsResponse>("/identity/v1/oauth/sessions", undefined, signal),
  });
  const [ending, setEnding] = useState<ConnectedSessionResponse | null>(null);
  const live = sessions.data?.sessions ?? [];

  return (
    <Card aria-label="Connected apps">
      <CardHeader>
        <CardTitle>Connected apps</CardTitle>
        <CardDescription>
          Programs you let act as one of your agents. Ending one stops it at its next refresh, a few
          minutes at most
        </CardDescription>
      </CardHeader>
      <div className="flex flex-col px-3.5 py-1">
        {sessions.isError && (
          <p role="alert" className="m-0 py-2 text-xs text-destructive">
            The connected apps could not be read. Try again.
          </p>
        )}
        {sessions.isSuccess && live.length === 0 && (
          <p className="m-0 py-2 text-xs text-muted-foreground">No app is connected.</p>
        )}
        {live.map((session) => (
          <div
            key={session.id}
            className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-row py-2.5 text-xs last:border-b-0"
          >
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              {/* The client names itself when it registers: text, never markup. */}
              <span className="truncate font-semibold">{session.client_name}</span>
              <span className="text-faint">
                acts as <span className="text-soft">{agentLabel(session)}</span> · used{" "}
                {age(session.last_used_at)} ago · approved {age(session.created_at)} ago
              </span>
            </div>
            <Button
              size="lg"
              variant="danger"
              aria-label={`End ${session.client_name}`}
              onClick={() => setEnding(session)}
            >
              End
            </Button>
          </div>
        ))}
      </div>
      <OperationDialog
        open={ending !== null}
        onOpenChange={(open) => !open && setEnding(null)}
        destructive
      >
        {(done) => ending && <EndSession session={ending} onDone={done} />}
      </OperationDialog>
    </Card>
  );
}

function EndSession({
  session,
  onDone,
}: {
  session: ConnectedSessionResponse;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [key] = useState(() => newIdempotencyKey(SESSION_END));
  const end = useMutation({
    mutationFn: () => api.delete<ConnectedSessionResponse>(sessionPath(session.id), key),
    onSuccess: () => {
      toast.success(`${session.client_name} was disconnected`);
      void queryClient.invalidateQueries({ queryKey: SESSIONS });
      onDone();
    },
  });

  return (
    <>
      <AlertDialogTitle>Disconnect {session.client_name}?</AlertDialogTitle>
      <AlertDialogDescription>
        It stops acting as {agentLabel(session)} at its next refresh. It can ask to connect again,
        and you would approve it again.
      </AlertDialogDescription>
      <OperationError call={end} />
      <OperationFooter
        call={end}
        onConfirm={() => end.mutate()}
        label="Disconnect"
        retryLabel="Retry disconnect"
        variant="danger"
      />
    </>
  );
}
