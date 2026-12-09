/**
 * The setup wizard: from nothing to an organization with a Git connection, a
 * project and its repositories, and an enrolled agent. Each step makes the
 * same requests as one `magentos` command, which the wizard shows.
 *
 * Connecting GitHub leaves the console for GitHub and comes back through
 * `/oauth/callback`, so what the wizard has created so far is kept in the
 * tab's sessionStorage, and the callback returns to the wizard while it is.
 */

/** The steps, in order; `done` follows the last one. */
export const SETUP_STEPS = [
  { label: "Organization", hint: "Who owns the work" },
  { label: "Git connection", hint: "Where the code lives" },
  { label: "Project & repositories", hint: "Where tasks run" },
  { label: "First agent", hint: "A token for a runner" },
] as const;

/** A step's index in `SETUP_STEPS`, or `SETUP_STEPS.length` once done. */
export type SetupStep = number;
export const SETUP_DONE: SetupStep = SETUP_STEPS.length;

/** What the wizard has created so far, and the step it shows. */
export type SetupProgress = {
  step: SetupStep;
  organizationId: string | null;
  projectId: string | null;
  /** Whether the operator went on without a connection. */
  skippedConnection: boolean;
  /** Whether the wizard sent the browser to GitHub, so the OAuth callback
   * returns to it rather than to Connections. */
  awaitingGithub: boolean;
};

export const NO_PROGRESS: SetupProgress = {
  step: 0,
  organizationId: null,
  projectId: null,
  skippedConnection: false,
  awaitingGithub: false,
};

/** Reads stored progress, `NO_PROGRESS` for anything it does not recognize. */
export function parseProgress(text: string | null): SetupProgress {
  if (!text) return NO_PROGRESS;
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return NO_PROGRESS;
  }
  if (typeof value !== "object" || value === null) return NO_PROGRESS;
  const record = value as Record<string, unknown>;
  const id = (field: unknown) => (typeof field === "string" && field ? field : null);
  const organizationId = id(record.organizationId);
  // A project without its organization, or a step past what exists, cannot be resumed.
  const projectId = organizationId ? id(record.projectId) : null;
  const step = typeof record.step === "number" && Number.isInteger(record.step) ? record.step : 0;
  const reachable = organizationId === null ? 0 : projectId === null ? 2 : SETUP_DONE;
  return {
    step: Math.max(0, Math.min(step, reachable)),
    organizationId,
    projectId,
    skippedConnection: record.skippedConnection === true,
    awaitingGithub: organizationId !== null && record.awaitingGithub === true,
  };
}

/** Whether the OAuth callback should return to the wizard. */
export const returnsToSetup = (stored: string | null) => parseProgress(stored).awaitingGithub;

/** The screens that start a GitHub connection and get the browser back. */
export const OAUTH_RETURNS = ["/connections", "/organization", "/project"] as const;
export type OAuthReturn = (typeof OAUTH_RETURNS)[number];

/** Where the OAuth callback goes once the connection exists: the wizard while
 * it waits, else the screen that started it, else Connections. Only a screen
 * of `OAUTH_RETURNS`, whatever the tab's storage holds. */
export function oauthReturn(setup: string | null, started: string | null): "/setup" | OAuthReturn {
  if (returnsToSetup(setup)) return "/setup";
  return OAUTH_RETURNS.find((path) => path === started) ?? "/connections";
}

/** Longest organization or project name the console sends; the API stores
 * names as text, and a longer one is a mistake rather than a name. */
export const LONGEST_NAME = 200;

/** Why `name` cannot name an organization or a project, or null when it can. */
export function nameProblem(name: string, what: "organization" | "project"): string | null {
  const trimmed = name.trim();
  if (!trimmed) return `Name the ${what}.`;
  if ([...trimmed].length > LONGEST_NAME) return `At most ${LONGEST_NAME} characters.`;
  // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are what it rejects
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) return "Only printable characters.";
  return null;
}

/** Quotes `text` for a POSIX shell when it needs it. */
const quoted = (text: string) =>
  /^[A-Za-z0-9_./:@=-]+$/.test(text) ? text : `'${text.replaceAll("'", String.raw`'\''`)}'`;

/** The command each step runs, with what is known so far. */
export function setupCommand(
  step: SetupStep,
  facts: {
    organizationName: string;
    organizationId: string | null;
    connectionName: string;
    projectName: string;
    projectId: string | null;
    agentName: string;
    ttl: string;
  },
): string | null {
  const organization = facts.organizationId ?? "<organization-id>";
  switch (step) {
    case 0:
      return `magentos organizations create --name ${quoted(facts.organizationName.trim() || "<name>")}`;
    case 1:
      return `magentos connections oauth --provider github --owner-type organization --owner-id ${organization} --name ${quoted(facts.connectionName.trim() || "<name>")}`;
    case 2:
      return `magentos projects create --owner-type organization --owner-id ${organization} --name ${quoted(facts.projectName.trim() || "<name>")}`;
    case 3:
      return `magentos agents enroll ${quoted(facts.agentName.trim() || "<name>")} --project-id ${facts.projectId ?? "<project-id>"} --ttl ${facts.ttl}`;
    default:
      return null;
  }
}

/** One line of the "Will be created" summary. */
export type SetupNode = {
  name: string;
  kind: string;
  depth: number;
  /** Whether it exists already, rather than being still to create. */
  created: boolean;
};

/** What the wizard creates, nested as it will be owned, marked by what
 * exists. Names fall back to what the form holds while nothing exists. */
export function setupTree(state: {
  organization: { name: string; created: boolean };
  connection: { name: string; created: boolean } | null;
  project: { name: string; created: boolean };
  repositories: readonly { name: string; created: boolean }[];
  agent: { name: string; created: boolean };
}): SetupNode[] {
  const fallback = (name: string, placeholder: string) => name.trim() || placeholder;
  return [
    {
      name: fallback(state.organization.name, "Your organization"),
      kind: "organization",
      depth: 0,
      created: state.organization.created,
    },
    ...(state.connection
      ? [
          {
            name: fallback(state.connection.name, "github"),
            kind: "connection · GitHub",
            depth: 1,
            created: state.connection.created,
          },
        ]
      : []),
    {
      name: fallback(state.project.name, "Your project"),
      kind: "project",
      depth: 1,
      created: state.project.created,
    },
    ...state.repositories.map((repository) => ({
      name: repository.name,
      kind: "repository",
      depth: 2,
      created: repository.created,
    })),
    {
      name: fallback(state.agent.name, "Your agent"),
      kind: "agent",
      depth: 2,
      created: state.agent.created,
    },
  ];
}

/** What the approvals choice means for the worker. */
export function approvalHint(approvals: number): string {
  return approvals === 0
    ? "Changes merge as soon as their checks pass: no person reads them."
    : `${approvals} approval${approvals === 1 ? "" : "s"} before the worker merges.`;
}
