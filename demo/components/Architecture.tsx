"use client";

import { useState } from "react";

type Node = {
  id: string;
  title: string;
  sub: string;
  x: number;
  y: number;
  h?: number;
  kind: "client" | "core" | "data" | "service" | "untrusted" | "external";
  about: string;
};

const W = 200;

const NODES: Node[] = [
  { id: "web", title: "Web console", sub: "React · what you just used", x: 20, y: 40, kind: "client", about: "Renders and asks. Every rule stays in the API; it holds a token and nothing else." },
  { id: "cli", title: "CLI · TUI", sub: "terminal clients", x: 20, y: 120, kind: "client", about: "Typed calls with idempotency keys, built on the same Rust client as the MCP adapter." },
  { id: "mcp", title: "MCP adapter", sub: "stdio · Streamable HTTP", x: 20, y: 200, kind: "client", about: "Lets Claude Code, Codex, and Cursor claim, renew, and propose tasks with their own token." },
  { id: "runner", title: "Runners", sub: "untrusted · no Git credentials", x: 20, y: 330, kind: "untrusted", about: "Run each harness in a Git worktree without a Magentos token. They get no repository-wide or protected-ref credentials." },
  { id: "providers", title: "Providers", sub: "trackers · Git hosts · secrets", x: 270, y: 40, kind: "core", about: "Adapters for GitHub and OpenBao. They hold no credentials of their own and never run inside a database transaction." },
  { id: "api", title: "API", sub: "Axum · idempotent REST", x: 270, y: 150, h: 84, kind: "core", about: "The single door. Verifies access tokens, enforces policy, fences stale leases, and forwards /identity to the identity service." },
  { id: "worker", title: "Worker", sub: "outbox · fenced claims", x: 270, y: 330, kind: "core", about: "Drains the PostgreSQL outbox with backoff and dead letters, outside any transaction, and publishes events." },
  { id: "git", title: "Git host · tracker", sub: "GitHub today", x: 520, y: 30, kind: "external", about: "Source history stays in Git. Magentos checks branches, reads checks, and merges only a pinned commit." },
  { id: "bao", title: "OpenBao", sub: "scoped secrets", x: 520, y: 105, kind: "external", about: "Secret values live here, handed only to the runner holding a task's lease, with redacted logs." },
  { id: "pg", title: "PostgreSQL", sub: "the authority", x: 520, y: 215, kind: "data", about: "Transactions guard state changes, leases, evidence, and accepted refs. Every write lands in the change log." },
  { id: "nats", title: "NATS JetStream", sub: "durable events", x: 520, y: 330, kind: "data", about: "Events named io.magentos.<aggregate>.<event>.v<n> fan out to services that learn from them." },
  { id: "identity", title: "Identity", sub: "own DB · signs JWTs", x: 770, y: 140, kind: "service", about: "Alone holds credentials and signs short-lived Ed25519 access tokens, published as a JWKS every service verifies." },
  { id: "analytics", title: "Analytics", sub: "own DB · from events", x: 770, y: 330, kind: "service", about: "Metrics and estimates built only from events. Nothing depends on it: the others work without it." },
];

const EDGES: [string, string, string][] = [
  ["web", "api", "REST"],
  ["cli", "api", "REST"],
  ["mcp", "api", "tools"],
  ["runner", "api", "claim · renew · propose"],
  ["api", "providers", "checks"],
  ["providers", "git", "branches · PRs"],
  ["providers", "bao", "secrets"],
  ["api", "pg", "transactions"],
  ["worker", "pg", "outbox"],
  ["worker", "nats", "publish"],
  ["api", "identity", "tokens"],
  ["identity", "nats", "events"],
  ["nats", "analytics", "events"],
];

const byId = Object.fromEntries(NODES.map((node) => [node.id, node]));

function anchor(node: Node, side: "l" | "r" | "t" | "b") {
  const h = node.h ?? 64;
  if (side === "l") return [node.x, node.y + h / 2] as const;
  if (side === "r") return [node.x + W, node.y + h / 2] as const;
  if (side === "t") return [node.x + W / 2, node.y] as const;
  return [node.x + W / 2, node.y + h] as const;
}

function path(from: Node, to: Node) {
  let a: readonly [number, number];
  let b: readonly [number, number];
  if (from.x === to.x) {
    const down = from.y < to.y;
    a = anchor(from, down ? "b" : "t");
    b = anchor(to, down ? "t" : "b");
    return `M${a[0]} ${a[1]} L${b[0]} ${b[1]}`;
  }
  const right = from.x < to.x;
  a = anchor(from, right ? "r" : "l");
  b = anchor(to, right ? "l" : "r");
  const dx = Math.max(30, Math.abs(b[0] - a[0]) / 2);
  const sign = right ? 1 : -1;
  return `M${a[0]} ${a[1]} C${a[0] + sign * dx} ${a[1]} ${b[0] - sign * dx} ${b[1]} ${b[0]} ${b[1]}`;
}

const COLUMNS: [string, number][] = [
  ["Clients", 20],
  ["Control plane", 270],
  ["Data & providers", 520],
  ["Own-database services", 770],
];

export function Architecture() {
  const [active, setActive] = useState("api");
  const focus = byId[active] ?? NODES[0];
  const touching = (from: string, to: string) => from === active || to === active;

  return (
    <div className="arch-wrap">
      <svg viewBox="0 0 1000 420" role="img" aria-label="Magentos services and how they connect" className="arch">
        {COLUMNS.map(([label, x]) => (
          <text key={label} x={x} y="16" className="col">
            {label}
          </text>
        ))}
        <g>
          {EDGES.map(([from, to, label], i) => {
            const a = byId[from];
            const b = byId[to];
            if (!a || !b) return null;
            const d = path(a, b);
            const on = touching(from, to);
            return (
              <g key={`${from}-${to}`} className={on ? "edge on" : "edge"}>
                <path id={`e${i}`} d={d} />
                <circle r="3.5">
                  <animateMotion dur={`${2.4 + (i % 4) * 0.5}s`} repeatCount="indefinite" begin={`${(i % 5) * 0.3}s`}>
                    <mpath href={`#e${i}`} />
                  </animateMotion>
                </circle>
              </g>
            );
          })}
        </g>
        {NODES.map((node) => (
          <g
            key={node.id}
            transform={`translate(${node.x} ${node.y})`}
            className={`node ${node.kind}${node.id === active ? " active" : ""}`}
            tabIndex={0}
            role="button"
            aria-label={`${node.title}: ${node.sub}`}
            onMouseEnter={() => setActive(node.id)}
            onFocus={() => setActive(node.id)}
            onClick={() => setActive(node.id)}
          >
            <rect width={W} height={node.h ?? 64} rx="12" />
            <text x="14" y={(node.h ?? 64) / 2 - 3} className="t">
              {node.title}
            </text>
            <text x="14" y={(node.h ?? 64) / 2 + 15} className="s">
              {node.sub}
            </text>
          </g>
        ))}
      </svg>
      <div className="arch-detail" aria-live="polite">
        <h3>{focus?.title}</h3>
        <p>{focus?.about}</p>
        <ul>
          {EDGES.filter(([from, to]) => touching(from, to)).map(([from, to, label]) => (
            <li key={`${from}-${to}`}>
              {byId[from]?.title} → {byId[to]?.title} · {label}
            </li>
          ))}
        </ul>
      </div>
      <ul className="legend">
        <li><i className="k-client" />Clients</li>
        <li><i className="k-core" />Control plane</li>
        <li><i className="k-data" />Data</li>
        <li><i className="k-service" />Own-database service</li>
        <li><i className="k-untrusted" />Untrusted</li>
      </ul>
    </div>
  );
}
