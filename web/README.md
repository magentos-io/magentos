# Magentos web console

The operator console in a browser. How to run it, its screens, and how it acts
safely are in [docs/WEB.md](../docs/WEB.md); this page is the map of the code.

```bash
npm ci
npm run dev        # http://localhost:5173, forwards /v1 to the API on :8080
npm run lint && npm run typecheck && npm test && npm run build
```

## Where things are

```text
src/
├── main.tsx            Entry point: mounts the providers and the router
├── architecture.test.ts  Checks the rules below on every `npm test`
├── app/                The shell: wiring only, no screen of its own
│   ├── router.tsx      Every route and the URL state it keeps; translates scoped addresses
│   ├── manifests.ts    Every page's place: entry, tabs, hotkeys, capability, route (the one list the shell draws from)
│   ├── widgets.ts      What features offer to one another's slots
│   ├── prefs-store.ts  The navigation preferences, behind a seam (browser first)
│   ├── attention/      The bell and its inbox, the tab count and notifications
│   ├── globals.css     Tailwind and the console's design tokens
│   └── layout/         AppShell, Sidebar (with the switcher), BottomBar, NavEditor, CreateDialog, CommandPalette
├── features/           One folder per screen; a screen's own parts stay with it
│   ├── auth/           LoginPage
│   ├── atelier/        AtelierPage: the home, one card per agent
│   ├── chat/           ChatPage: Discussions, one conversation per agent
│   ├── reviews/        ReviewsPage: the changes waiting on a decision
│   ├── capacity/       CapacityPage: model accounts, placement, machines
│   ├── insights/       InsightsPage: analytics' figures and alerts
│   ├── agents/         AgentsPage
│   ├── tasks/          TasksPage (the board), TaskPage, LeaseTimeline, NewTaskPanel
│   ├── changes/        ChangesPage
│   ├── log/            LogPage
│   ├── code/           CodePage: a repository's tree and files at one commit
│   ├── connections/    ConnectionsPage, OAuthCallbackPage (where GitHub returns)
│   ├── organization/   OrganizationPage: the organization's home, across its projects
│   ├── projects/       ProjectSettingsPage and its sections: general, repositories, secrets, danger zone
│   ├── shell/          ShellPage: the terminal of the web shell, a service of its own
│   ├── graph/          GraphPage
│   └── account/        AccountPage: the session and the operations catalog
├── components/         Parts shared by several screens
│   ├── operations/     The catalog's actions: ReleaseLeaseDialog, ReviewChangeDialog, RequeueTaskDialog, DisableAgentDialog, DeleteTaskDialog, TagEditor; OperationDialog holds what they share (frame, error line, footer with the retry rule, notices)
│   ├── ui/             Generic primitives (shadcn/ui style), one per file, no Magentos knowledge
│   ├── agent/          AgentCharacter and the parts of an agent card: PhaseChip, StepBar, XpBar
│   ├── atelier/        AtelierProvider (every agent's phase, read once) and AgentPanel
│   ├── DiffView.tsx    A change's commits and per-file patches, for Changes and Task
│   ├── ChangeStanding.tsx  A change's pull request, checks, approvals, and policy
│   ├── LogEntry.tsx    Actor badge and history line of a change log entry
│   └── Logo.tsx
├── workspace/          Who is signed in, their capabilities, the current project, the scope the address names
├── api/                Everything that talks to magentos-api
│   ├── client.ts       Typed calls and the error envelope (ApiError)
│   ├── queries.ts      Every read, under one set of query keys
│   ├── live.ts         The change log stream, which invalidates those keys
│   ├── query-client.ts Cache and retry policy
│   ├── persist.ts      The query cache kept across reloads: which lists, per user, and its clearing
│   ├── session.ts      Token, user label, and project kept in the browser
│   ├── shell.ts        The web shell's WebSocket (docs/SHELL.md)
│   ├── analytics.ts    The optional analytics service: alerts and metric queries, null when away
│   ├── waiting.ts      The silent leases the operator chose to wait for, kept in the browser
│   └── idempotency.ts  Keys for mutations
├── domain/             Pure functions reading API data: status, format, describe, leases, diff, integration, attention, agents, atelier, workspace-map, layout-prefs, placement, commands, shell
├── hooks/              Generic React hooks: use-now, use-hotkeys
├── lib/                Framework-free helpers: utils (cn), clipboard
├── testing/            Fixtures shared by tests
└── gen/                Generated from the Rust contracts by `cargo test`. Never edit.
```

## Rules

**Dependencies point down this list**, never up:

```text
app → features → components → workspace, hooks → api → domain → lib, gen
```

So a screen never imports another screen, and `domain/` never imports React or
the API client. When a second screen needs a part of a screen, move that part
to `components/`. [`architecture.test.ts`](src/architecture.test.ts) fails on
any import that breaks these rules, and says which file and why.

**Where a new file goes:**

| You are adding                                     | Put it in                                                                                       |
| -------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| A screen                                           | `features/<screen>/<Screen>Page.tsx`, plus a route in `app/router.tsx`                          |
| A part only one screen uses                        | That screen's folder                                                                            |
| A part two screens use                             | `components/`                                                                                   |
| A button, input, or other primitive                | `components/ui/`, kebab-case, as the shadcn CLI writes it                                       |
| A new API read                                     | `api/queries.ts`, with its key in `keys`                                                        |
| A value a screen keeps in the URL (`?tab=`)        | `features/<screen>/search-params.ts`, which the router validates with                           |
| An action from the operations catalog              | `components/operations/`, built from `OperationDialog`'s parts, asking as its danger level says |
| A rule for showing API data (label, tone, summary) | `domain/`, with a test beside it                                                                |

**Conventions:**

- Import across folders with `@/` (`@/api/client`), and within a folder with `./`.
- React components are PascalCase files; everything else, including
  `components/ui/`, is kebab-case.
- Tests sit beside the file they test, as `<name>.test.ts`.
- Query keys come from `keys` and `scopes` in `api/queries.ts`, never written
  inline, so an invalidation always matches the query it means.
- A list of allowed values is written once, `as const`, and its type derived
  from it: `export const TASK_TABS = [...] as const`, then
  `type TaskTab = (typeof TASK_TABS)[number]`. `search-params.ts` files hold
  only such lists, so the router can import them without loading the screen.
- One concern per file. No `misc`, `utils` grab bags beyond `lib/utils.ts`, and
  no `index.ts` barrels.
- The console decides nothing: rules belong to the API. `domain/` only reads
  what the API returned.
