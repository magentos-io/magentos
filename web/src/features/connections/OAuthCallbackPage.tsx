import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { describeError, request } from "@/api/client";
import { scopes } from "@/api/queries";
import { getOAuthReturn, getStoredSetup, setOAuthReturn } from "@/api/session";
import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { oauthReturn } from "@/domain/setup";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";

const BACK_LABEL: Record<ReturnType<typeof oauthReturn>, string> = {
  "/setup": "Back to the setup",
  "/connections": "Back to Connections",
  "/organization": "Back to the organization",
  "/project": "Back to Project settings",
};

/**
 * Where GitHub sends the browser back. The page hands the one-time `state` and
 * `code` to the API, which exchanges them for a token it keeps encrypted, and
 * returns to the screen that sent the browser to GitHub. The code works once and only with the PKCE verifier
 * the API holds, so having it in the address bar is not a risk worth a hop.
 */
export function OAuthCallbackPage() {
  const {
    code,
    state,
    error,
    error_description: description,
  } = useSearch({
    from: "/oauth/callback",
  });
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const started = useRef(false);
  // Read once: the success below clears it.
  const [back] = useState(() => oauthReturn(getStoredSetup(), getOAuthReturn()));

  const complete = useMutation({
    mutationFn: () =>
      request<ConnectionResponse>("POST", "/v1/connections/oauth/complete", {
        body: { state, code },
      }),
    onSuccess: (connection) => {
      toast.success(`${connection.name} connected`);
      void queryClient.invalidateQueries({ queryKey: scopes.connections });
      setOAuthReturn(null);
      void navigate({ to: back, replace: true });
    },
  });

  // Once only: the code is single use, and development renders effects twice.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the guard is the point
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    if (code && state && !error) complete.mutate();
  }, []);

  const problem = error
    ? `GitHub did not authorize the connection: ${description ?? error}.`
    : !code || !state
      ? "This page is where GitHub returns after you authorize. Start from Connections."
      : complete.error
        ? describeError(complete.error)
        : null;

  return (
    <div className="flex max-w-[640px] flex-col gap-4 px-[clamp(16px,3vw,40px)] pt-[18px] pb-8">
      <Card aria-label="Finishing the connection">
        <CardHeader>
          <CardTitle>Connecting GitHub</CardTitle>
        </CardHeader>
        {problem ? (
          <Empty>
            <p role="alert" className="mb-2 text-destructive">
              {problem}
            </p>
            <Link to={back} replace className="text-foreground underline">
              {BACK_LABEL[back]}
            </Link>
          </Empty>
        ) : (
          <Empty>Finishing the connection…</Empty>
        )}
      </Card>
    </div>
  );
}
