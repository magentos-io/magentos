/**
 * Connecting GitHub through OAuth for an organization: the API names the
 * address to authorize at, the browser goes there, and GitHub sends it back
 * to `/oauth/callback`, which returns to the screen that started (see
 * `oauthReturn` in `domain/setup.ts`). No token ever reaches the console.
 */
import { useMutation } from "@tanstack/react-query";
import { Plug } from "lucide-react";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { describeError, request } from "@/api/client";
import { setOAuthReturn } from "@/api/session";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { isWebUrl } from "@/domain/code";
import type { OAuthReturn } from "@/domain/setup";
import type { StartOAuthConnectionRequest } from "@/gen/StartOAuthConnectionRequest";
import type { StartOAuthConnectionResponse } from "@/gen/StartOAuthConnectionResponse";

/** Starts the authorization: `beforeLeave` runs just before the browser
 * leaves for GitHub, to keep what the page needs when it comes back. */
export function useConnectGithub(organizationId: string | null, beforeLeave: () => void) {
  return useMutation({
    mutationFn: (name: string) => {
      if (organizationId === null) throw new Error("Choose an organization first.");
      // Owned by the organization: each of its projects can use it.
      const body: StartOAuthConnectionRequest = {
        owner: { owner_type: "organization", owner_id: organizationId },
        provider: "github",
        name,
        provider_config: {},
        client: "web",
      };
      return request<StartOAuthConnectionResponse>("POST", "/v1/connections/oauth/authorize", {
        body,
      });
    },
    onSuccess: ({ authorization_url }) => {
      // The API names where to go; never follow anything but a web address.
      if (!isWebUrl(authorization_url)) {
        toast.error("The API returned an address the console will not open.");
        return;
      }
      beforeLeave();
      window.location.assign(authorization_url);
    },
  });
}

/** A connection name and the button that starts the authorization. */
export function ConnectGithubForm({
  organizationId,
  returnTo,
  id = "connection-name",
}: {
  organizationId: string | null;
  /** The screen the callback comes back to. */
  returnTo: OAuthReturn;
  id?: string;
}) {
  const [name, setName] = useState("github");
  const start = useConnectGithub(organizationId, () => setOAuthReturn(returnTo));
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (name.trim()) start.mutate(name.trim());
  };

  return (
    <form className="flex flex-wrap items-center gap-2" onSubmit={submit}>
      <label className="sr-only" htmlFor={id}>
        Connection name
      </label>
      <Input
        id={id}
        value={name}
        onChange={(event) => setName(event.target.value)}
        maxLength={100}
        autoComplete="off"
        className="w-[240px] max-w-full"
      />
      <Button
        type="submit"
        variant="primary"
        size="lg"
        disabled={start.isPending || start.isSuccess || !name.trim() || organizationId === null}
      >
        <Plug className="size-4" aria-hidden />
        {start.isSuccess ? "Opening GitHub…" : "Connect GitHub"}
      </Button>
      {start.error && (
        <p role="alert" className="m-0 basis-full text-xs text-destructive">
          {describeError(start.error)}
        </p>
      )}
    </form>
  );
}
