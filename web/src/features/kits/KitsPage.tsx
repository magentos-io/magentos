/**
 * Kits and access: the language packs a deployment knows, what each scope
 * allows of them, the images built for them, and who may do what, with the
 * requests agents make when they lack something.
 *
 * Every rule is the server's: this page shows where each value comes from and
 * asks. A scope can only narrow what the scopes above it allow.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import {
  keys,
  useAccessCapabilities,
  useAccessGrants,
  useAccessRequests,
  useDelegation,
  useKitCatalog,
  useKitImages,
  useKitLayers,
} from "@/api/queries";
import { useScopeTarget } from "@/components/ScopeTarget";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { CARD, H2, PAGE, PILL, PILL_ON } from "@/components/ui/layout";
import type { AccessRequest } from "@/gen/AccessRequest";
import type { ExecMode } from "@/gen/ExecMode";
import type { KitSettings } from "@/gen/KitSettings";
import type { KitSettingsResponse } from "@/gen/KitSettingsResponse";
import type { ScopeRef } from "@/gen/ScopeRef";
import { ACCESS_MANAGE, KIT_IMAGE_BUILD, KIT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const FIELD =
  "h-9 rounded-[7px] border border-border-strong bg-surface px-2 text-sm text-foreground";
const ERROR = "m-0 text-xs text-[#b4232a]";
const TABS = ["Packs", "Settings", "Images", "Access", "Requests"] as const;
type Tab = (typeof TABS)[number];
const MODES: ExecMode[] = ["preset", "allowlist", "any"];

export function KitsPage() {
  const [tab, setTab] = useState<Tab>("Packs");
  const target = useScopeTarget();
  const scope: ScopeRef | null =
    target.scopeId === null ? null : { scope: target.scope, id: target.scopeId };
  return (
    <div className={PAGE}>
      <p className="m-0 text-sm text-muted-foreground">
        A kit is a language pack as a scope enables it: its commands, tools, and the hosts its
        sandbox may reach. A scope can only narrow what the scopes above it allow.
      </p>
      <div className="flex flex-wrap items-center gap-2" role="tablist">
        {TABS.map((name) => (
          <button
            key={name}
            type="button"
            role="tab"
            aria-selected={tab === name}
            className={tab === name ? PILL_ON : PILL}
            onClick={() => setTab(name)}
          >
            {name}
          </button>
        ))}
      </div>
      {tab === "Packs" && <Packs />}
      {tab !== "Packs" && tab !== "Requests" && target.picker}
      {tab === "Settings" && <Settings scope={scope} />}
      {tab === "Images" && <Images scope={scope} />}
      {tab === "Access" && <Access scope={scope} />}
      {tab === "Requests" && <Requests />}
    </div>
  );
}

function Packs() {
  const catalog = useKitCatalog();
  if (catalog.isPending) return <Empty>Reading the catalog…</Empty>;
  if (catalog.isError) return <Empty>The catalog could not be read.</Empty>;
  const { packs, presets, tools } = catalog.data;
  return (
    <div className="flex flex-col gap-4">
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Language packs</h2>
        <p className="m-0 text-xs text-muted-foreground">
          Add a language by placing a pack document in the server's kits directory and reloading (
          <code>magentos kits packs reload</code>). No rebuild.
        </p>
        <table className="w-full text-left text-sm">
          <thead>
            <tr className="text-xs text-muted-foreground">
              <th>Pack</th>
              <th>Detects</th>
              <th>Build and test</th>
              <th>Requires</th>
              <th>Hosts</th>
              <th>Origin</th>
            </tr>
          </thead>
          <tbody>
            {packs.map((pack) => (
              <tr key={pack.id} className="align-top">
                <td>
                  <strong>{pack.name}</strong>
                  <div className="text-xs text-muted-foreground">
                    {pack.id} {pack.version}
                  </div>
                </td>
                <td className="text-xs">
                  {[...pack.detect.files, ...pack.detect.extensions].join(", ")}
                </td>
                <td className="text-xs">
                  {[...pack.commands.build, ...pack.commands.test]
                    .map((argv) => argv.join(" "))
                    .join(" · ")}
                </td>
                <td className="text-xs">
                  {Object.entries(pack.requires)
                    .map(([name, constraint]) => `${name} ${constraint}`)
                    .join(", ")}
                </td>
                <td className="text-xs">{pack.presets.join(", ") || "none"}</td>
                <td className="text-xs">{pack.origin}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Package host presets</h2>
        {Object.entries(presets).map(([name, preset]) => (
          <div key={name} className="text-sm">
            <strong>{name}</strong>{" "}
            <span className="text-xs text-muted-foreground">{preset.hosts.join(", ")}</span>
          </div>
        ))}
      </section>
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Tools</h2>
        {tools.length === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">
            The registry has none. Tools come with their SHA-256 checksum, from a document the
            operator places next to the packs.
          </p>
        ) : (
          tools.map((tool) => (
            <div key={`${tool.name}@${tool.version}`} className="text-sm">
              {tool.name} {tool.version}{" "}
              <span className="text-xs text-muted-foreground">{tool.platforms.join(", ")}</span>
            </div>
          ))
        )}
      </section>
    </div>
  );
}

const EMPTY: KitSettings = {
  enabled: null,
  kits: {},
  exec_mode: null,
  exec_allow: null,
  network_hosts: null,
  limits: { memory_mib: null, cpu_millis: null, timeout_seconds: null, processes: null },
  tools: null,
  image: { apt: [], tools: [], env: {} },
};

function Settings({ scope }: { scope: ScopeRef | null }) {
  const layers = useKitLayers(scope);
  const catalog = useKitCatalog();
  const { can } = useWorkspace();
  if (scope === null) return <Empty>Pick what the settings belong to.</Empty>;
  if (layers.isPending || catalog.isPending) return <Empty>Reading the settings…</Empty>;
  if (layers.isError || catalog.isError) return <Empty>The settings could not be read.</Empty>;
  const own = layers.data.layers.find(
    (layer) => layer.scope.scope === scope.scope && layer.scope.id === scope.id,
  );
  const above = layers.data.layers.filter((layer) => layer !== own);
  return (
    <div className="flex flex-col gap-4">
      {above.length > 0 && (
        <section className={`${CARD} flex flex-col gap-1 p-[18px]`}>
          <h2 className={H2}>Set above</h2>
          {above.map((layer) => (
            <p key={`${layer.scope.scope}:${layer.scope.id}`} className="m-0 text-xs">
              <strong>{layer.scope.scope}</strong> v{layer.version}: {summary(layer.settings)}
            </p>
          ))}
        </section>
      )}
      <Editor
        key={`${scope.scope}:${scope.id}:${own?.version ?? 0}`}
        scope={scope}
        current={own?.settings ?? EMPTY}
        packs={catalog.data.packs.map((pack) => pack.id)}
        canManage={can(KIT_MANAGE)}
      />
    </div>
  );
}

function summary(settings: KitSettings): string {
  const parts: string[] = [];
  if (settings.enabled !== null) parts.push(settings.enabled ? "kits on" : "kits off");
  for (const [pack, policy] of Object.entries(settings.kits))
    parts.push(`${pack.split(".").pop()} ${policy.enabled ? "on" : "off"}`);
  if (settings.exec_mode) parts.push(`commands: ${settings.exec_mode}`);
  if (settings.network_hosts) parts.push(`${settings.network_hosts.length} hosts`);
  return parts.join(", ") || "nothing";
}

function Editor({
  scope,
  current,
  packs,
  canManage,
}: {
  scope: ScopeRef;
  current: KitSettings;
  packs: string[];
  canManage: boolean;
}) {
  const client = useQueryClient();
  const [draft, setDraft] = useState<KitSettings>(current);
  const [hosts, setHosts] = useState((current.network_hosts ?? []).join(", "));
  const [failure, setFailure] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const save = async () => {
    setSaving(true);
    setFailure(null);
    const list = hosts
      .split(",")
      .map((host) => host.trim())
      .filter(Boolean);
    try {
      await api.put<KitSettingsResponse>(
        "/v1/kits/settings",
        { scope, settings: { ...draft, network_hosts: list.length > 0 ? list : null } },
        newIdempotencyKey("io.magentos.kit.settings"),
      );
      await client.invalidateQueries({ queryKey: keys.kitLayers(scope) });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The settings were not saved.");
    } finally {
      setSaving(false);
    }
  };
  const number = (label: string, key: keyof KitSettings["limits"]) => (
    <label className="flex items-center justify-between gap-3 text-sm">
      {label}
      <input
        type="number"
        min={1}
        className={`${FIELD} w-28`}
        value={draft.limits[key] ?? ""}
        placeholder="inherit"
        onChange={(event) =>
          setDraft((value) => ({
            ...value,
            limits: {
              ...value.limits,
              [key]: event.target.value === "" ? null : Number(event.target.value),
            },
          }))
        }
      />
    </label>
  );
  return (
    <section className={`${CARD} flex max-w-xl flex-col gap-3 p-[18px]`}>
      <h2 className={H2}>This scope</h2>
      <label className="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          checked={draft.enabled === true}
          onChange={(event) =>
            setDraft((value) => ({ ...value, enabled: event.target.checked }))
          }
        />
        Use kits here and below
      </label>
      {packs.map((pack) => (
        <label key={pack} className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={draft.kits[pack]?.enabled === true}
            onChange={(event) =>
              setDraft((value) => ({
                ...value,
                kits: {
                  ...value.kits,
                  [pack]: {
                    enabled: event.target.checked,
                    presets: value.kits[pack]?.presets ?? null,
                  },
                },
              }))
            }
          />
          {pack}
        </label>
      ))}
      <label className="flex items-center justify-between gap-3 text-sm">
        Widest command mode
        <select
          className={FIELD}
          value={draft.exec_mode ?? ""}
          onChange={(event) =>
            setDraft((value) => ({
              ...value,
              exec_mode: event.target.value === "" ? null : (event.target.value as ExecMode),
            }))
          }
        >
          <option value="">inherit</option>
          {MODES.map((mode) => (
            <option key={mode} value={mode}>
              {mode}
            </option>
          ))}
        </select>
      </label>
      <label className="flex items-center justify-between gap-3 text-sm">
        Hosts a sandbox may reach
        <input
          className={`${FIELD} w-64`}
          value={hosts}
          placeholder="inherit; or pypi.org, crates.io"
          onChange={(event) => setHosts(event.target.value)}
        />
      </label>
      {number("Memory (MiB)", "memory_mib")}
      {number("CPU (thousandths of a core)", "cpu_millis")}
      {number("Longest command (seconds)", "timeout_seconds")}
      {number("Processes", "processes")}
      {failure && (
        <p role="alert" className={ERROR}>
          {failure}
        </p>
      )}
      <div>
        <Button onClick={save} disabled={saving || !canManage}>
          {saving ? "Saving…" : "Save"}
        </Button>
        {!canManage && (
          <span className="ml-2 text-xs text-muted-foreground">Needs {KIT_MANAGE}.</span>
        )}
      </div>
    </section>
  );
}

function Images({ scope }: { scope: ScopeRef | null }) {
  const images = useKitImages(scope);
  const catalog = useKitCatalog();
  const client = useQueryClient();
  const { can } = useWorkspace();
  const [pack, setPack] = useState("");
  const [failure, setFailure] = useState<string | null>(null);
  if (scope === null) return <Empty>Pick what the image is for.</Empty>;
  if (images.isPending) return <Empty>Reading the images…</Empty>;
  if (images.isError) return <Empty>The images could not be read.</Empty>;
  const chosen = pack || catalog.data?.packs[0]?.id || "";
  const request = async () => {
    setFailure(null);
    try {
      await api.post(
        "/v1/kits/images",
        { scope, pack: chosen },
        newIdempotencyKey("io.magentos.kit.image.request"),
      );
      await client.invalidateQueries({ queryKey: keys.kitImages(scope) });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The build was not requested.");
    }
  };
  return (
    <div className="flex flex-col gap-4">
      <section className={`${CARD} flex flex-col gap-3 p-[18px]`}>
        <h2 className={H2}>Request an image</h2>
        <p className="m-0 text-xs text-muted-foreground">
          The server renders the Dockerfile from this scope's settings. An agent that holds{" "}
          <code>{KIT_IMAGE_BUILD}</code> builds it, and the image is used only if what it built is
          what the server rendered.
        </p>
        <div className="flex items-center gap-2">
          <select
            aria-label="Pack"
            className={FIELD}
            value={chosen}
            onChange={(event) => setPack(event.target.value)}
          >
            {(catalog.data?.packs ?? []).map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.name}
              </option>
            ))}
          </select>
          <Button onClick={request} disabled={!can(KIT_IMAGE_BUILD) || chosen === ""}>
            Request
          </Button>
        </div>
        {failure && (
          <p role="alert" className={ERROR}>
            {failure}
          </p>
        )}
      </section>
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Images</h2>
        {images.data.images.length === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">No image was requested.</p>
        ) : (
          images.data.images.map((image) => (
            <details key={image.id} className="text-sm">
              <summary>
                {image.pack_id} {image.pack_version} · <strong>{image.status}</strong>
                {image.image_ref ? ` · ${image.image_ref}` : ""}
                {image.reason ? ` · ${image.reason}` : ""}
              </summary>
              <pre className="overflow-x-auto text-xs">{image.dockerfile}</pre>
            </details>
          ))
        )}
      </section>
    </div>
  );
}

function Access({ scope }: { scope: ScopeRef | null }) {
  const grants = useAccessGrants();
  const capabilities = useAccessCapabilities();
  const delegation = useDelegation(scope);
  const client = useQueryClient();
  const { can } = useWorkspace();
  const [failure, setFailure] = useState<string | null>(null);
  const revoke = async (id: string) => {
    setFailure(null);
    try {
      await api.delete(`/v1/access/grants/${id}`, newIdempotencyKey("io.magentos.access.revoke"));
      await client.invalidateQueries({ queryKey: keys.accessGrants() });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The grant was not revoked.");
    }
  };
  const switchRequests = async (enabled: boolean) => {
    if (scope === null) return;
    setFailure(null);
    try {
      await api.put(
        "/v1/access/delegation",
        { scope, enabled },
        newIdempotencyKey("io.magentos.access.delegation"),
      );
      await client.invalidateQueries({ queryKey: keys.delegation(scope) });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The setting was not saved.");
    }
  };
  return (
    <div className="flex flex-col gap-4">
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Agents' requests</h2>
        {scope === null || delegation.isPending ? (
          <p className="m-0 text-sm text-muted-foreground">Pick a scope.</p>
        ) : (
          <>
            <p className="m-0 text-sm">
              Agents {delegation.data?.enabled ? "may" : "may not"} ask for capabilities here.
              {delegation.data?.settings.length
                ? ` Set at: ${delegation.data.settings.map((setting) => `${setting.scope.scope} (${setting.enabled ? "on" : "off"})`).join(", ")}.`
                : " Nothing sets it, so it is off."}
            </p>
            <div className="flex gap-2">
              <Button onClick={() => switchRequests(true)} disabled={!can(ACCESS_MANAGE)}>
                Allow requests
              </Button>
              <Button onClick={() => switchRequests(false)} disabled={!can(ACCESS_MANAGE)}>
                Stop requests
              </Button>
            </div>
          </>
        )}
        {failure && (
          <p role="alert" className={ERROR}>
            {failure}
          </p>
        )}
      </section>
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Grants</h2>
        {grants.isPending ? (
          <p className="m-0 text-sm text-muted-foreground">Reading the grants…</p>
        ) : grants.isError ? (
          <p className="m-0 text-sm text-muted-foreground">Grants are for administrators.</p>
        ) : grants.data.grants.length === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">
            No grant. Everyone has what their kind has by default.
          </p>
        ) : (
          grants.data.grants.map((grant) => (
            <div key={grant.id} className="flex items-center justify-between gap-3 text-sm">
              <span>
                <code>{grant.capability}</code> to {grant.subject.kind} {grant.subject.id} at{" "}
                {grant.scope.scope}
                {grant.expires_at ? `, until ${new Date(grant.expires_at).toLocaleString()}` : ""}
                {Object.keys(grant.params).length > 0 ? ` ${JSON.stringify(grant.params)}` : ""}
              </span>
              <Button onClick={() => revoke(grant.id)} disabled={!can(ACCESS_MANAGE)}>
                Revoke
              </Button>
            </div>
          ))
        )}
      </section>
      <section className={`${CARD} flex flex-col gap-2 p-[18px]`}>
        <h2 className={H2}>Capabilities</h2>
        {(capabilities.data?.capabilities ?? []).map((capability) => (
          <div key={capability.name} className="text-xs">
            <code>{capability.name}</code> · {capability.module} · {capability.risk}
            {capability.requestable ? " · agents may ask" : ""}
            {!capability.agent_grantable ? " · never an agent's" : ""}
          </div>
        ))}
      </section>
    </div>
  );
}

function Requests() {
  const requests = useAccessRequests("pending");
  const client = useQueryClient();
  const { can } = useWorkspace();
  const [failure, setFailure] = useState<string | null>(null);
  const answer = async (request: AccessRequest, body: unknown) => {
    setFailure(null);
    try {
      await api.post(
        `/v1/access/requests/${request.id}/answer`,
        body,
        newIdempotencyKey("io.magentos.access.answer"),
      );
      await client.invalidateQueries({ queryKey: ["access"] });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The answer was not saved.");
    }
  };
  if (requests.isPending) return <Empty>Reading the requests…</Empty>;
  if (requests.isError) return <Empty>Requests are for administrators.</Empty>;
  return (
    <section className={`${CARD} flex flex-col gap-3 p-[18px]`}>
      <h2 className={H2}>Waiting for you</h2>
      {requests.data.requests.length === 0 && (
        <p className="m-0 text-sm text-muted-foreground">No agent is waiting.</p>
      )}
      {requests.data.requests.map((request) => (
        <div key={request.id} className="flex flex-col gap-1 border-t border-border pt-2 text-sm">
          <div>
            Agent <code>{request.agent_id}</code> asks for <code>{request.capability}</code> at the{" "}
            {request.scope.scope} scope
            {Object.keys(request.params).length > 0
              ? ` with ${JSON.stringify(request.params)}`
              : ""}
            .
          </div>
          <blockquote className="m-0 text-xs text-muted-foreground">{request.reason}</blockquote>
          <div className="flex gap-2">
            <Button
              onClick={() => answer(request, { answer: "approve", ttl_seconds: null })}
              disabled={!can(ACCESS_MANAGE)}
            >
              Approve
            </Button>
            <Button
              onClick={() => answer(request, { answer: "deny" })}
              disabled={!can(ACCESS_MANAGE)}
            >
              Deny
            </Button>
          </div>
        </div>
      ))}
      {failure && (
        <p role="alert" className={ERROR}>
          {failure}
        </p>
      )}
    </section>
  );
}
