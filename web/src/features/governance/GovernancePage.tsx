/**
 * Duties, flows, limits, and blueprints: the versioned documents that say who
 * may do what and how work goes (docs/DOCUMENTS.md).
 *
 * Every rule is the server's. This page edits a scope's document as JSON, shows
 * its history, a diff between revisions, and rolls back; a scope can only narrow
 * what the scopes above it allow, and a locked document cannot be changed below.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { useScopeTarget } from "@/components/ScopeTarget";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { CARD, H2, PAGE, PILL, PILL_ON } from "@/components/ui/layout";
import type { BlueprintResponse } from "@/gen/BlueprintResponse";
import type { DocumentKind } from "@/gen/DocumentKind";
import type { DocumentResponse } from "@/gen/DocumentResponse";
import type { ListBlueprintsResponse } from "@/gen/ListBlueprintsResponse";
import type { ListRevisionsResponse } from "@/gen/ListRevisionsResponse";
import type { RevisionDiffResponse } from "@/gen/RevisionDiffResponse";
import type { ScopeRef } from "@/gen/ScopeRef";
import { DOCUMENT_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { BUILT_IN_DUTIES, FlowForm, parseFlow } from "./FlowForm";
import { LoopForm, parseLoop } from "./LoopForm";
import { LoopPreview } from "./LoopPreview";

const FIELD =
  "h-9 rounded-[7px] border border-border-strong bg-surface px-2 text-sm text-foreground";
const AREA =
  "min-h-64 w-full rounded-[7px] border border-border-strong bg-surface p-2 font-mono text-xs text-foreground";
const ERROR = "m-0 text-xs text-[#b4232a]";

const TABS: { id: DocumentKind | "blueprints"; label: string; about: string }[] = [
  {
    id: "duty_matrix",
    label: "Duties",
    about:
      "What each duty may claim and hold. A scope can only take away from what the scopes above allow.",
  },
  {
    id: "flow",
    label: "Flows",
    about:
      "The steps a goal goes through: the duty, the kind of task, gates, and what a failure does.",
  },
  {
    id: "loop",
    label: "Loops",
    about:
      "What one attempt does: the harness, the checks, gates, and how often it goes back. A loop named selection says which loop a task gets.",
  },
  {
    id: "limits",
    label: "Limits",
    about:
      "Caps on splitting, when a runner decides a change is too big, and what agents decide alone.",
  },
  {
    id: "blueprints",
    label: "Blueprints",
    about:
      "Documents a deployment starts from. Installing one saves it here as a draft to approve.",
  },
];

const scopeQuery = (scope: ScopeRef) => ({ scope: scope.scope, id: scope.id ?? undefined });
const DEPLOYMENT: ScopeRef = { scope: "tenant", id: null };

export function GovernancePage() {
  const [tab, setTab] = useState<(typeof TABS)[number]["id"]>("duty_matrix");
  const target = useScopeTarget();
  const scope: ScopeRef =
    target.scopeId === null ? DEPLOYMENT : { scope: target.scope, id: target.scopeId };
  const current = TABS.find((entry) => entry.id === tab) ?? TABS[0];
  return (
    <div className={PAGE}>
      <p className="m-0 text-sm text-muted-foreground">{current?.about}</p>
      <div className="flex flex-wrap items-center gap-2" role="tablist">
        {TABS.map((entry) => (
          <button
            key={entry.id}
            type="button"
            role="tab"
            aria-selected={tab === entry.id}
            className={tab === entry.id ? PILL_ON : PILL}
            onClick={() => setTab(entry.id)}
          >
            {entry.label}
          </button>
        ))}
      </div>
      {target.picker}
      {tab === "blueprints" ? (
        <Blueprints scope={scope} />
      ) : (
        <DocumentEditor key={`${tab}-${scope.scope}-${scope.id}`} kind={tab} scope={scope} />
      )}
    </div>
  );
}

/** The name of the one document a scope has, for kinds that have one. */
const DEFAULT_NAME = "default";

function DocumentEditor({ kind, scope }: { kind: DocumentKind; scope: ScopeRef }) {
  const named = kind === "flow" || kind === "loop";
  const [name, setName] = useState(named ? "" : DEFAULT_NAME);
  const { can } = useWorkspace();
  const mayEdit = can(DOCUMENT_MANAGE);
  return (
    <div className="flex flex-col gap-3">
      {named && (
        <input
          className={FIELD}
          aria-label={kind === "loop" ? "Loop name" : "Flow name"}
          placeholder={
            kind === "loop"
              ? "Loop name, such as standard, or selection"
              : "Flow name, such as design-plan-build"
          }
          value={name}
          onChange={(event) => setName(event.target.value.trim())}
        />
      )}
      {name === "" ? (
        <Empty>Name the {kind === "loop" ? "loop" : "flow"} to open or create it.</Empty>
      ) : (
        <Editor kind={kind} name={name} scope={scope} mayEdit={mayEdit} />
      )}
      {kind === "loop" && <LoopPreview scope={scope} />}
    </div>
  );
}

function Editor({
  kind,
  name,
  scope,
  mayEdit,
}: {
  kind: DocumentKind;
  name: string;
  scope: ScopeRef;
  mayEdit: boolean;
}) {
  const client = useQueryClient();
  const path = `/v1/documents/${kind}/${name}`;
  const key = ["document", kind, name, scope.scope, scope.id];
  const head = useQuery({
    queryKey: key,
    queryFn: async ({ signal }) => {
      try {
        return await api.get<DocumentResponse>(path, scopeQuery(scope), signal);
      } catch (error) {
        if (error instanceof ApiError && error.code === "NOT_FOUND") return null;
        throw error;
      }
    },
    retry: false,
  });
  const history = useQuery({
    queryKey: [...key, "revisions"],
    queryFn: ({ signal }) =>
      api.get<ListRevisionsResponse>(`${path}/revisions`, scopeQuery(scope), signal),
    enabled: head.data != null,
    retry: false,
  });
  const [text, setText] = useState<string | null>(null);
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [diff, setDiff] = useState<RevisionDiffResponse | null>(null);
  const shown = text ?? JSON.stringify(head.data?.document ?? {}, null, 2);
  // A flow is edited as a form unless the person asks for the JSON, or what
  // is typed is not a flow a form can show.
  const [asJson, setAsJson] = useState(false);
  const flow =
    kind === "flow" && !asJson
      ? parseFlow(head.data || text !== null ? shown : '{"steps":[]}')
      : null;

  // A loop is edited as a form too, unless it is the selection (rules, not
  // modules) or what is typed is not a loop a form can show.
  const loop =
    kind === "loop" && !asJson
      ? parseLoop(head.data || text !== null ? shown : '{"modules":[]}')
      : null;

  const refresh = () => client.invalidateQueries({ queryKey: key });
  const act = async (run: () => Promise<unknown>) => {
    setError(null);
    try {
      await run();
      setText(null);
      setReason("");
      await refresh();
    } catch (failure) {
      setError(describeError(failure));
    }
  };
  const save = () =>
    act(async () => {
      let document: unknown;
      try {
        document = JSON.parse(shown);
      } catch {
        throw new Error("The document is not valid JSON.");
      }
      await api.put<DocumentResponse>(
        path,
        {
          scope,
          document,
          expected_revision: head.data?.revision ?? 0,
          reason: reason.trim() === "" ? undefined : reason.trim(),
        },
        newIdempotencyKey("io.magentos.document.save"),
      );
    });
  const setStatus = (status: "approved" | "draft") =>
    act(() =>
      api.post(
        `${path}/status`,
        { scope, status, revision: head.data?.revision ?? 0 },
        newIdempotencyKey("io.magentos.document.status"),
      ),
    );
  const rollback = (revision: number) =>
    act(() =>
      api.post(
        `${path}/rollback`,
        { scope, revision },
        newIdempotencyKey("io.magentos.document.rollback"),
      ),
    );
  const diffWith = async (from: number, to: number) => {
    setError(null);
    try {
      setDiff(
        await api.get<RevisionDiffResponse>(`${path}/diff`, { ...scopeQuery(scope), from, to }),
      );
    } catch (failure) {
      setError(describeError(failure));
    }
  };

  if (head.isPending) return <p className="m-0 text-sm">Loading…</p>;
  if (head.isError) return <p className={ERROR}>{describeError(head.error)}</p>;
  const doc = head.data;
  return (
    <div className="flex flex-col gap-3">
      <section className={CARD}>
        <h2 className={H2}>
          {doc ? `Revision ${doc.revision}` : "No document at this scope yet"}
          {doc && (
            <span className="ml-2 text-xs font-normal text-muted-foreground">
              {doc.status}
              {doc.enforced ? " · locked against the scopes below" : ""}
            </span>
          )}
        </h2>
        {(kind === "flow" || kind === "loop") && (
          <div>
            <Button variant="ghost" onClick={() => setAsJson(!asJson)}>
              {asJson ? "Edit as a form" : "Edit as JSON"}
            </Button>
          </div>
        )}
        {flow && mayEdit ? (
          <FlowForm
            flow={flow}
            duties={BUILT_IN_DUTIES}
            onChange={(next) => setText(JSON.stringify(next, null, 2))}
          />
        ) : loop && mayEdit ? (
          <LoopForm loop={loop} onChange={(next) => setText(JSON.stringify(next, null, 2))} />
        ) : (
          <textarea
            className={AREA}
            aria-label="Document"
            spellCheck={false}
            value={shown}
            readOnly={!mayEdit}
            onChange={(event) => setText(event.target.value)}
          />
        )}
        {mayEdit && (
          <div className="flex flex-wrap items-center gap-2">
            <input
              className={FIELD}
              aria-label="Reason"
              placeholder="Why (optional)"
              value={reason}
              onChange={(event) => setReason(event.target.value)}
            />
            <Button onClick={save}>Save as a new revision</Button>
            {doc?.status === "draft" && (
              <Button variant="outline" onClick={() => setStatus("approved")}>
                Approve revision {doc.revision}
              </Button>
            )}
            {doc?.status === "approved" && (
              <Button variant="outline" onClick={() => setStatus("draft")}>
                Send back to draft
              </Button>
            )}
          </div>
        )}
        {!mayEdit && (
          <p className="m-0 text-xs text-muted-foreground">
            Changing this needs io.magentos.document.manage here.
          </p>
        )}
        {error && <p className={ERROR}>{error}</p>}
      </section>
      {doc && (
        <section className={CARD}>
          <h2 className={H2}>History</h2>
          {history.data?.revisions.length === 0 && <Empty>No revisions.</Empty>}
          <ul className="m-0 flex list-none flex-col gap-1 p-0 text-sm">
            {history.data?.revisions.map((revision, index, all) => {
              const older = all[index + 1];
              return (
                <li key={revision.revision} className="flex flex-wrap items-center gap-2">
                  <span>
                    #{revision.revision} · {revision.status}
                    {revision.restored_from != null && ` · restores #${revision.restored_from}`}
                    {revision.reason ? ` · ${revision.reason}` : ""}
                  </span>
                  {older && (
                    <Button
                      variant="ghost"
                      onClick={() => diffWith(older.revision, revision.revision)}
                    >
                      Diff with #{older.revision}
                    </Button>
                  )}
                  {mayEdit && revision.revision !== doc.revision && (
                    <Button variant="ghost" onClick={() => rollback(revision.revision)}>
                      Roll back to #{revision.revision}
                    </Button>
                  )}
                </li>
              );
            })}
          </ul>
          {diff && (
            <section aria-label="Diff">
              <pre className="m-0 overflow-auto text-xs">
                {diff.changes.length === 0
                  ? "No difference."
                  : diff.changes
                      .map(
                        (change) =>
                          `${change.path}: ${JSON.stringify(change.before ?? null)} → ${JSON.stringify(change.after ?? null)}`,
                      )
                      .join("\n")}
              </pre>
            </section>
          )}
        </section>
      )}
    </div>
  );
}

function Blueprints({ scope }: { scope: ScopeRef }) {
  const { can } = useWorkspace();
  const catalog = useQuery({
    queryKey: ["blueprints"],
    queryFn: ({ signal }) => api.get<ListBlueprintsResponse>("/v1/blueprints", undefined, signal),
    retry: false,
  });
  const [message, setMessage] = useState<string | null>(null);
  const install = async (blueprint: BlueprintResponse) => {
    setMessage(null);
    try {
      await api.put(
        `/v1/documents/${blueprint.kind}/${blueprint.install_as}`,
        {
          scope,
          document: blueprint.document,
          reason: `installed from the ${blueprint.name} blueprint`,
        },
        newIdempotencyKey("io.magentos.blueprint.install"),
      );
      setMessage(`Installed ${blueprint.name} as a draft: approve it under its tab.`);
    } catch (failure) {
      setMessage(describeError(failure));
    }
  };
  if (catalog.isPending) return <p className="m-0 text-sm">Loading…</p>;
  if (catalog.isError) return <p className={ERROR}>{describeError(catalog.error)}</p>;
  return (
    <section className={CARD}>
      <h2 className={H2}>Blueprints</h2>
      <ul className="m-0 flex list-none flex-col gap-2 p-0 text-sm">
        {catalog.data.blueprints.map((blueprint) => (
          <li key={`${blueprint.kind}-${blueprint.name}`} className="flex flex-col gap-1">
            <span>
              <strong>{blueprint.name}</strong>{" "}
              <span className="text-muted-foreground">({blueprint.kind})</span>
            </span>
            <span className="text-muted-foreground">{blueprint.description}</span>
            {can(DOCUMENT_MANAGE) && (
              <Button variant="outline" onClick={() => install(blueprint)}>
                Install here
              </Button>
            )}
          </li>
        ))}
      </ul>
      {message && <p className="m-0 text-xs">{message}</p>}
    </section>
  );
}
