import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useRef } from "react";
import { toast } from "sonner";
import { describeError, request } from "@/api/client";
import { scopes } from "@/api/queries";
import { getStoredSetup } from "@/api/session";
import { Card, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { returnsToSetup } from "@/domain/setup";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";

/**
 * Where GitHub sends the browser back. The page hands the one-time `state` and
 * `code` to the API, which exchanges them for a token it keeps encrypted, and
 * returns to Connections. The code works once and only with the PKCE verifier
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

  const complete = useMutation({
    mutationFn: () =>
      request<ConnectionResponse>("POST", "/v1/connections/oauth/complete", {
        body: { state, code },
      }),
    onSuccess: (connection) => {
      toast.success(`${connection.name} connected`);
      void queryClient.invalidateQueries({ queryKey: scopes.connections });
      // Back to the setup wizard when it sent the browser to GitHub.
      void navigate({
        to: returnsToSetup(getStoredSetup()) ? "/setup" : "/connections",
        replace: true,
      });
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
    <div className="flex max-w-[640px] flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <Card aria-label="Finishing the connection">
        <CardHeader>
          <CardTitle>Connecting GitHub</CardTitle>
        </CardHeader>
        {problem ? (
          <Empty>
            <p role="alert" className="mb-2 text-destructive">
              {problem}
            </p>
            {returnsToSetup(getStoredSetup()) ? (
              <Link to="/setup" replace className="text-foreground underline">
                Back to the setup
              </Link>
            ) : (
              <Link to="/connections" replace className="text-foreground underline">
                Back to Connections
              </Link>
            )}
          </Empty>
        ) : (
          <Empty>Finishing the connection…</Empty>
        )}
      </Card>
    </div>
  );
}
