import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Plug } from "lucide-react";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { api, describeError, request } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { scopes, useConnections, useDiscoveredRepositories, useRepositories } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Tag } from "@/components/ui/tag";
import { isWebUrl, remoteKey, remoteOf } from "@/domain/code";
import { age } from "@/domain/format";
import type { ConnectionAuthMethod } from "@/gen/ConnectionAuthMethod";
import type { ConnectionResponse } from "@/gen/ConnectionResponse";
import type { RepositoryResponse } from "@/gen/RepositoryResponse";
import type { StartOAuthConnectionRequest } from "@/gen/StartOAuthConnectionRequest";
import type { StartOAuthConnectionResponse } from "@/gen/StartOAuthConnectionResponse";
import type { TrackerContainer } from "@/gen/TrackerContainer";
import { CATALOG_MANAGE, CODE_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const AUTH_LABEL: Record<ConnectionAuthMethod, string> = {
  o_auth: "OAuth",
  personal_access_token: "access token",
  public: "public",
  https_token: "HTTPS token",
  ssh_key: "SSH key",
};

/**
 * The accounts Magentos reads Git hosts through, and the repositories each can
 * reach. "Connect GitHub" sends the browser to GitHub, which returns to
 * `/oauth/callback`; the API exchanges the code and keeps the token encrypted,
 * so no token ever reaches this page.
 */
export function ConnectionsPage() {
  const { can, project, projectId, organization } = useWorkspace();
  const allowed = can(CATALOG_MANAGE);
  const connections = useConnections(allowed);
  const [browsing, setBrowsing] = useState<string | null>(null);

  if (!allowed) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Managing connections needs the operator token.</Empty>
      </div>
    );
  }

  const list = connections.data?.connections ?? [];
  return (
    <div className="flex max-w-[1100px] flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Connections</h1>
        <span className="text-xs text-muted-foreground">
          how Magentos reads Git hosts for {project?.name ?? "the project"}
        </span>
      </div>

      <ConnectGithub organizationId={organization?.id ?? null} />

      <Card aria-label="Connections">
        <CardHeader>
          <CardTitle>Connections</CardTitle>
          <CardDescription>
            credentials stay encrypted on the API and are never shown
          </CardDescription>
        </CardHeader>
        {connections.isPending ? (
          <Empty>Loading connections…</Empty>
        ) : connections.isError ? (
          <Empty>
            <span role="alert">{describeError(connections.error)}</span>
          </Empty>
        ) : list.length === 0 ? (
          <Empty>No connection yet. Connect GitHub above.</Empty>
        ) : (
          <ul className="m-0 list-none p-0">
            {list.map((connection) => (
              <ConnectionRow
                key={connection.id}
                connection={connection}
                browsing={browsing === connection.id}
                onBrowse={() => setBrowsing(browsing === connection.id ? null : connection.id)}
                projectId={projectId}
              />
            ))}
          </ul>
        )}
      </Card>
    </div>
  );
}

function ConnectGithub({ organizationId }: { organizationId: string | null }) {
  const [name, setName] = useState("github");
  const start = useMutation({
    mutationFn: () => {
      if (organizationId === null) throw new Error("Choose an organization first.");
      // Owned by the organization, like the setup wizard's: each of its projects can use it.
      const body: StartOAuthConnectionRequest = {
        owner: { owner_type: "organization", owner_id: organizationId },
        provider: "github",
        name: name.trim(),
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
      window.location.assign(authorization_url);
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (name.trim()) start.mutate();
  };

  return (
    <Card aria-label="Connect GitHub">
      <CardHeader>
        <CardTitle>Connect GitHub</CardTitle>
        <CardDescription>
          opens GitHub to authorize, then returns here; the token is kept by the API only
        </CardDescription>
      </CardHeader>
      <form className="flex flex-wrap items-center gap-2 px-3.5 py-3" onSubmit={submit}>
        <label className="sr-only" htmlFor="connection-name">
          Connection name
        </label>
        <Input
          id="connection-name"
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
        {organizationId === null && (
          <p className="m-0 basis-full text-xs text-muted-foreground">
            A connection belongs to an organization, and there is none yet.{" "}
            <Link to="/setup" className="text-foreground underline">
              Set one up
            </Link>{" "}
            first.
          </p>
        )}
        {start.error && (
          <p role="alert" className="m-0 basis-full text-xs text-destructive">
            {describeError(start.error)}
          </p>
        )}
      </form>
    </Card>
  );
}

function ConnectionRow({
  connection,
  browsing,
  onBrowse,
  projectId,
}: {
  connection: ConnectionResponse;
  browsing: boolean;
  onBrowse: () => void;
  projectId: string | null;
}) {
  const github = connection.provider === "github";
  return (
    <li className="border-b border-row last:border-b-0">
      <div className="flex min-h-12 flex-wrap items-center gap-x-3 gap-y-1 px-3.5 py-2 text-[13px]">
        <span className="font-semibold text-foreground">{connection.name}</span>
        <Tag>{connection.provider}</Tag>
        <Tag>{AUTH_LABEL[connection.auth_method]}</Tag>
        <span className="text-xs text-muted-foreground">
          owned by {connection.owner.owner_type}
        </span>
        <span
          className={
            connection.status === "active"
              ? "text-xs text-status-done"
              : "text-xs text-status-stale"
          }
        >
          {connection.status}
        </span>
        <span className="font-mono text-xs text-faint">{age(connection.created_at)}</span>
        {github && connection.status === "active" && (
          <Button size="sm" className="ml-auto" aria-expanded={browsing} onClick={onBrowse}>
            {browsing ? "Hide repositories" : "Repositories"}
          </Button>
        )}
      </div>
      {browsing && <Discover connection={connection} projectId={projectId} />}
    </li>
  );
}

/** The repositories a connection can reach, each one registering in a click. */
function Discover({
  connection,
  projectId,
}: {
  connection: ConnectionResponse;
  projectId: string | null;
}) {
  const found = useDiscoveredRepositories(connection.id, true);
  const registered = useRepositories(projectId);
  const known = new Map(
    (registered.data?.repositories ?? []).map((repo) => [remoteKey(repo.git_remote_url), repo]),
  );
  const items = found.data?.pages.flatMap((page) => page.items) ?? [];

  return (
    <div className="border-t border-row bg-panel">
      {found.isPending ? (
        <Empty>Asking GitHub what this account can reach…</Empty>
      ) : found.isError ? (
        <Empty>
          <span role="alert">{describeError(found.error)}</span>
        </Empty>
      ) : items.length === 0 ? (
        <Empty>This account reaches no repository.</Empty>
      ) : (
        <ul className="m-0 list-none p-0">
          {items.map((item) => (
            <DiscoveredRow
              key={item.target}
              item={item}
              connection={connection}
              projectId={projectId}
              existing={known.get(remoteKey(remoteOf(item.url) ?? ""))}
            />
          ))}
        </ul>
      )}
      {found.hasNextPage && (
        <div className="px-3.5 py-2.5">
          <Button
            size="sm"
            disabled={found.isFetchingNextPage}
            onClick={() => void found.fetchNextPage()}
          >
            {found.isFetchingNextPage ? "Loading…" : "Load more"}
          </Button>
        </div>
      )}
    </div>
  );
}

function DiscoveredRow({
  item,
  connection,
  projectId,
  existing,
}: {
  item: TrackerContainer;
  connection: ConnectionResponse;
  projectId: string | null;
  existing: RepositoryResponse | undefined;
}) {
  const { can } = useWorkspace();
  const queryClient = useQueryClient();
  // One intent per row: a retry after a lost answer cannot register twice.
  const [key] = useState(() => newIdempotencyKey("repository.create"));
  const remote = remoteOf(item.url);
  const register = useMutation({
    mutationFn: () =>
      api.post<RepositoryResponse>(
        "/v1/repositories",
        {
          project_id: projectId,
          name: item.name,
          git_remote_url: remote,
          default_ref: item.default_ref,
          connection_id: connection.id,
        },
        key,
      ),
    onSuccess: () => {
      toast.success(`${item.target} registered`);
      void queryClient.invalidateQueries({ queryKey: scopes.repositories });
    },
  });

  return (
    <li className="flex min-h-10 flex-wrap items-center gap-x-3 gap-y-1 border-b border-row px-3.5 py-1.5 text-xs last:border-b-0">
      <span className="font-mono text-soft">{item.target}</span>
      {item.default_ref && <span className="text-faint">{item.default_ref}</span>}
      <span className="ml-auto flex items-center gap-2">
        {register.error && (
          <span role="alert" className="text-destructive">
            {describeError(register.error)}
          </span>
        )}
        {existing ? (
          <>
            <Tag>registered</Tag>
            {can(CODE_READ) && existing.connection_id && (
              <Button asChild size="sm">
                <Link to="/code" search={{ repo: existing.id }}>
                  Browse code
                </Link>
              </Button>
            )}
          </>
        ) : (
          <Button
            size="sm"
            variant="primary"
            disabled={register.isPending || remote === null || projectId === null}
            onClick={() => register.mutate()}
          >
            {register.isPending ? "Registering…" : "Register"}
          </Button>
        )}
      </span>
    </li>
  );
}
