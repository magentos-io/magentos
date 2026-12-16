/**
 * The demo's fake kits and access: language packs, a few kit settings and
 * images, capability grants, and an agent's pending request, all in memory.
 */
import type { AccessRequest } from "@/gen/AccessRequest";
import type { CapabilityInfo } from "@/gen/CapabilityInfo";
import type { Grant } from "@/gen/Grant";
import type { KitCatalogResponse } from "@/gen/KitCatalogResponse";
import type { KitImage } from "@/gen/KitImage";
import type { KitSettings } from "@/gen/KitSettings";
import type { KitSettingsResponse } from "@/gen/KitSettingsResponse";
import type { ScopeRef } from "@/gen/ScopeRef";
import { type DemoState, uuid } from "./data";

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const pack = (
  id: string,
  name: string,
  files: string[],
  extensions: string[],
  base: string,
  commands: { build: string[][]; test: string[][]; lint: string[][] },
  presets: string[],
) => ({
  id,
  version: "1.0.0",
  name,
  origin: "built-in",
  detect: { files, extensions, priority: 10 },
  commands: { setup: [], ...commands },
  requires: {},
  presets,
  image_base: base,
  results: { format: "plain" as const, path: null },
});

export const CATALOG: KitCatalogResponse = {
  packs: [
    pack(
      "rust",
      "Rust",
      ["Cargo.toml"],
      ["rs"],
      "rust:1-bookworm",
      {
        build: [["cargo", "build"]],
        test: [["cargo", "test"]],
        lint: [["cargo", "clippy"]],
      },
      ["crates"],
    ),
    pack(
      "node",
      "Node.js",
      ["package.json"],
      ["ts", "tsx", "js"],
      "node:22-bookworm",
      {
        build: [["npm", "run", "build"]],
        test: [["npm", "test"]],
        lint: [["npm", "run", "lint"]],
      },
      ["npm"],
    ),
    pack(
      "python",
      "Python",
      ["pyproject.toml"],
      ["py"],
      "python:3.13-bookworm",
      { build: [], test: [["pytest"]], lint: [["ruff", "check"]] },
      ["pypi"],
    ),
  ],
  presets: {
    crates: { description: "The crates.io registry.", hosts: ["crates.io", "static.crates.io"] },
    npm: { description: "The npm registry.", hosts: ["registry.npmjs.org"] },
    pypi: {
      description: "The Python package index.",
      hosts: ["pypi.org", "files.pythonhosted.org"],
    },
  },
  tools: [
    { name: "terraform", version: "1.9.5", platforms: ["linux-amd64", "linux-arm64"] },
    { name: "kubectl", version: "1.31.0", platforms: ["linux-amd64", "linux-arm64"] },
  ],
};

const empty = (): KitSettings => ({
  enabled: null,
  kits: {},
  exec_mode: null,
  exec_allow: null,
  network_hosts: null,
  limits: { memory_mib: null, cpu_millis: null, timeout_seconds: null, processes: null },
  tools: null,
  image: { apt: [], tools: [], env: {} },
});

const CAPABILITIES: CapabilityInfo[] = [
  ["io.magentos.task.create", "core", "low", true],
  ["io.magentos.change.approve", "core", "high", false],
  ["io.magentos.kit.manage", "kits", "low", false],
  ["io.magentos.kit.image.build", "kits", "high", true],
  ["io.magentos.secret.read", "secrets", "high", true],
].map(([name, module, risk, requestable]) => ({
  name: name as string,
  module: module as string,
  scopes: ["deployment", "organization", "project", "repository"],
  risk: risk as "low" | "high",
  agent_grantable: true,
  requestable: requestable as boolean,
  max_ttl_seconds: 3600,
  params: [],
}));

export class DemoKits {
  layers: KitSettingsResponse[];
  images: KitImage[];
  grants: Grant[];
  requests: AccessRequest[];
  delegation = new Map<string, boolean>();

  constructor(state: DemoState) {
    const project: ScopeRef = { scope: "project", id: state.project.id };
    this.layers = [
      {
        scope: project,
        version: 1,
        settings: {
          ...empty(),
          enabled: true,
          kits: {
            rust: { enabled: true, presets: ["crates"] },
            node: { enabled: true, presets: null },
          },
          exec_mode: "preset",
          network_hosts: ["crates.io", "static.crates.io", "registry.npmjs.org"],
          limits: { memory_mib: 4096, cpu_millis: 2000, timeout_seconds: 1800, processes: null },
        },
        defined_by: null,
        defined_at: ago(60 * 24 * 3),
      },
    ];
    this.images = [
      this.image(project, "rust", "built", ago(90), "demo/kit-rust:3f9a1c", "sha256:3f9a1c0de5"),
      this.image(project, "node", "building", ago(2), null, null),
    ];
    const agent = state.agents[0];
    this.grants = agent
      ? [
          {
            id: uuid(),
            subject: { kind: "agent", id: agent.id },
            capability: "io.magentos.task.create",
            params: {},
            scope: project,
            expires_at: null,
            granted_by: null,
            source: { kind: "manual" },
            granted_at: ago(60 * 24),
          },
        ]
      : [];
    this.requests = agent
      ? [
          {
            id: uuid(),
            agent_id: agent.id,
            capability: "io.magentos.kit.image.build",
            params: {},
            scope: project,
            reason: "The Python checks need an image with ruff and pytest.",
            task_id: null,
            status: "pending",
            requested_at: ago(8),
            answered_by: null,
            answered_at: null,
            grant_id: null,
          },
        ]
      : [];
  }

  private image(
    scope: ScopeRef,
    packId: string,
    status: KitImage["status"],
    at: string,
    ref: string | null,
    digest: string | null,
  ): KitImage {
    const base = CATALOG.packs.find((p) => p.id === packId)?.image_base ?? "debian:bookworm";
    return {
      id: uuid(),
      scope,
      pack_id: packId,
      pack_version: "1.0.0",
      dockerfile: `FROM ${base}\nRUN apt-get update && apt-get install -y --no-install-recommends git\n`,
      dockerfile_sha256: "9b1f0c2d".repeat(8),
      base,
      baked: [],
      status,
      requested_by: null,
      requested_at: at,
      built_by: null,
      image_ref: ref,
      digest,
      reason: null,
      verified_at: status === "verified" ? at : null,
    };
  }

  layersFor(scope: ScopeRef) {
    const wider = (s: ScopeRef) => s.scope !== "repository" || scope.scope === "repository";
    return { layers: this.layers.filter((layer) => wider(layer.scope)) };
  }

  putSettings(body: { scope: ScopeRef; settings: KitSettings }): KitSettingsResponse {
    const key = (s: ScopeRef) => `${s.scope}:${s.id ?? ""}`;
    const existing = this.layers.find((l) => key(l.scope) === key(body.scope));
    const next: KitSettingsResponse = {
      scope: body.scope,
      version: (existing?.version ?? 0) + 1,
      settings: body.settings,
      defined_by: null,
      defined_at: new Date().toISOString(),
    };
    this.layers = [...this.layers.filter((l) => l !== existing), next];
    return next;
  }

  requestImage(body: { scope: ScopeRef; pack: string }): KitImage {
    const image = this.image(
      body.scope,
      body.pack,
      "requested",
      new Date().toISOString(),
      null,
      null,
    );
    this.images.unshift(image);
    // A pretend runner builds it a little later.
    setTimeout(() => {
      image.status = "building";
      setTimeout(() => {
        image.status = "verified";
        image.image_ref = `demo/kit-${body.pack}:${image.id.slice(0, 6)}`;
        image.digest = `sha256:${image.dockerfile_sha256.slice(0, 12)}`;
        image.verified_at = new Date().toISOString();
      }, 6000);
    }, 3000);
    return image;
  }

  answer(id: string, body: { answer?: string }) {
    const request = this.requests.find((r) => r.id === id);
    if (!request) return {};
    const approved = body.answer === "approve";
    request.status = approved ? "approved" : "denied";
    request.answered_at = new Date().toISOString();
    if (approved) {
      const grant: Grant = {
        id: uuid(),
        subject: { kind: "agent", id: request.agent_id },
        capability: request.capability,
        params: request.params,
        scope: request.scope,
        expires_at: new Date(Date.now() + 3600_000).toISOString(),
        granted_by: null,
        source: { kind: "request", request_id: request.id },
        granted_at: request.answered_at,
      };
      this.grants.unshift(grant);
      request.grant_id = grant.id;
    }
    return request;
  }

  delegationFor(scope: ScopeRef) {
    const enabled = this.delegation.get(`${scope.scope}:${scope.id ?? ""}`) ?? true;
    return { settings: [{ scope, enabled }], enabled };
  }

  setDelegation(body: { scope: ScopeRef; enabled: boolean }) {
    this.delegation.set(`${body.scope.scope}:${body.scope.id ?? ""}`, body.enabled);
    return this.delegationFor(body.scope);
  }

  capabilities() {
    return { capabilities: CAPABILITIES };
  }
}
