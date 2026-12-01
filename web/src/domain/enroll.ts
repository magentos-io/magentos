/**
 * What enrolling an agent hands the operator to paste into a working copy:
 * the same files `magentos agents enroll` writes. The token goes only in
 * `.env`, which stays git-ignored; `.mcp.json` references it by name.
 */

/** Token lifetimes the form offers, in seconds; the CLI defaults to 8 hours. */
export const TOKEN_LIFETIMES = [
  { label: "1 hour", ttl: "1h", seconds: 3_600 },
  { label: "8 hours", ttl: "8h", seconds: 28_800 },
  { label: "1 day", ttl: "1d", seconds: 86_400 },
  { label: "7 days", ttl: "7d", seconds: 604_800 },
] as const;

/** The `.env` lines that carry the token and the API address. */
export const envFile = (token: string, apiUrl: string) =>
  `MAGENTOS_TOKEN=${token}\nMAGENTOS_API_URL=${apiUrl.replace(/\/+$/, "")}\n`;

/** The `.mcp.json` that starts the stdio adapter; it holds no secret. */
export const mcpConfig = (apiUrl: string) =>
  `${JSON.stringify(
    {
      mcpServers: {
        magentos: {
          type: "stdio",
          command: "magentos-mcp",
          args: [],
          env: {
            MAGENTOS_API_URL: apiUrl.replace(/\/+$/, ""),
            // biome-ignore lint/suspicious/noTemplateCurlyInString: the harness expands it, not JavaScript
            MAGENTOS_TOKEN: "${MAGENTOS_TOKEN}",
          },
        },
      },
    },
    null,
    2,
  )}\n`;

/** How an enrolled agent reaches its tasks: the runner, or a harness of its own over MCP. */
export type Connection = "runner" | "mcp";

export const CONNECTIONS = [
  { value: "runner", label: "magentos run" },
  { value: "mcp", label: "MCP (Claude Code, Codex…)" },
] as const satisfies readonly { value: Connection; label: string }[];

/** Harnesses the runner starts without configuration (magentos-runner's presets). */
export const HARNESS_PRESETS = ["claude-code", "codex", "opencode"] as const;

/** A file to paste into the working copy. */
export type EnrolledFile = { path: string; note: string; text: string };

/** What the runner needs to know of one agent. */
export type EnrolledAgent = {
  id: string;
  name: string;
  harness: string | null;
  model: string | null;
};

/**
 * The runner's credentials file of one agent, `.magentos/agents/<name>.env`:
 * the variables `magentos agents enroll --count` writes, in the same order.
 */
export function runnerAgentFile(
  agent: EnrolledAgent,
  token: { token: string; expires_at: string | null },
  apiUrl: string,
) {
  return [
    ["MAGENTOS_API_URL", apiUrl.replace(/\/+$/, "")],
    ["MAGENTOS_AGENT_ID", agent.id],
    ["MAGENTOS_AGENT_NAME", agent.name],
    ["MAGENTOS_AGENT_HARNESS", agent.harness],
    ["MAGENTOS_AGENT_MODEL", agent.model],
    ["MAGENTOS_TOKEN", token.token],
    ["MAGENTOS_TOKEN_EXPIRES_AT", token.expires_at],
  ]
    .filter((entry): entry is [string, string] => Boolean(entry[1]))
    .map(([name, value]) => `${name}=${value}\n`)
    .join("");
}

/** A starting `.magentos.toml`: every section is optional, and checks gate a proposal. */
export const runnerConfig = (harness: string | null) =>
  [
    "version = 1",
    "",
    harness
      ? `# The agent's harness profile, ${harness}, picks the runner's preset.`
      : "# Without a harness profile, add a [harness.<name>] section.",
    "",
    "# Commands that must pass in the worktree before a change is proposed.",
    "# [[checks]]",
    '# name = "test"',
    '# run = "cargo test"',
    '# timeout = "20m"',
    "",
  ].join("\n");

/** The files to paste, the token's file first: the runner's, or the MCP harness's. */
export function enrolledFiles(
  connection: Connection,
  agent: EnrolledAgent,
  token: { token: string; expires_at: string | null },
  apiUrl: string,
): EnrolledFile[] {
  if (connection === "runner") {
    return [
      {
        path: `.magentos/agents/${agent.name}.env`,
        note: "git-ignored; it holds the token",
        text: runnerAgentFile(agent, token, apiUrl),
      },
      {
        path: ".magentos.toml",
        note: "optional; holds no secret",
        text: runnerConfig(agent.harness),
      },
    ];
  }
  return [
    {
      path: ".env",
      note: "keep it git-ignored; it holds the token",
      text: envFile(token.token, apiUrl),
    },
    { path: ".mcp.json", note: "holds no secret; it can be committed", text: mcpConfig(apiUrl) },
  ];
}

/** What to do once the files are in place. */
export const runHint = (connection: Connection) =>
  connection === "runner"
    ? "In a working copy bound by magentos init, run magentos run: it claims a task, runs the harness in a worktree, runs the checks, and proposes."
    : "Start the harness in the repository: it sees the task_next, task_renew, and change_propose tools.";

/** Whether `name` can name the runner's file on every platform, as the CLI requires. */
export const isFileName = (name: string) => /^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(name);
