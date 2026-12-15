/**
 * The guardrails of the inventory: the rules enforced on what agents may do
 * (docs/GUARDRAILS.md). One document per scope, edited as a tree or as text
 * (JSON or YAML) over the same in-memory document. The API validates every
 * edit as it is typed and judges a described change against the draft, so the
 * tree shows what each node found before anything is saved.
 */
import { useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useGuardrails, useRepositories } from "@/api/queries";
import { useGuardrailUsage } from "@/api/usage";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { CARD } from "@/components/ui/layout";
import {
  newGuardrail,
  resultsFor,
  toText,
  treeStats,
  verdictSummary,
  withEffect,
} from "@/domain/guardrails";
import { guardrailFilters, type NodeUsage, USAGE_DAYS } from "@/domain/usage";
import type { Condition } from "@/gen/Condition";
import type { GuardrailDecisionResponse } from "@/gen/GuardrailDecisionResponse";
import type { GuardrailScope } from "@/gen/GuardrailScope";
import type { GuardrailSet } from "@/gen/GuardrailSet";
import type { GuardrailSetResponse } from "@/gen/GuardrailSetResponse";
import type { ValidateGuardrailsResponse } from "@/gen/ValidateGuardrailsResponse";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { ConditionTree } from "./ConditionTree";
import { GuardrailWizard } from "./GuardrailWizard";

const FIELD =
  "h-7 rounded-[7px] border border-border-strong bg-surface px-2 text-xs text-foreground";
const VALIDATE_DELAY_MS = 400;

export type GuardrailTarget = {
  scope: GuardrailScope;
  /** What the scope belongs to, or `null` while none is picked. */
  scopeId: string | null;
  picker: ReactNode;
  allowed: boolean;
};

/** Which scope's guardrails are shown, with the selects that choose it. */
export function useGuardrailTarget(): GuardrailTarget {
  const { can, organization, projects } = useWorkspace();
  const [scope, setScope] = useState<GuardrailScope>("project");
  const [projectId, setProjectId] = useState<string | null>(null);
  const [repositoryId, setRepositoryId] = useState<string | null>(null);
  const project = projectId ?? projects[0]?.id ?? null;
  const repositories = useRepositories(scope === "repository" ? project : null);
  const scopeId =
    scope === "organization"
      ? (organization?.id ?? null)
      : scope === "project"
        ? project
        : (repositoryId ?? repositories.data?.repositories[0]?.id ?? null);
  const picker = (
    <div className="flex flex-wrap items-center gap-2">
      <select
        aria-label="Scope"
        className={FIELD}
        value={scope}
        onChange={(event) => setScope(event.target.value as GuardrailScope)}
      >
        <option value="organization">Organization</option>
        <option value="project">Project</option>
        <option value="repository">Repository</option>
      </select>
      {scope !== "organization" && (
        <select
          aria-label="Project"
          className={FIELD}
          value={project ?? ""}
          onChange={(event) => {
            setProjectId(event.target.value);
            setRepositoryId(null);
          }}
        >
          {projects.map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.name}
            </option>
          ))}
        </select>
      )}
      {scope === "repository" && (
        <select
          aria-label="Repository"
          className={FIELD}
          value={scopeId ?? ""}
          onChange={(event) => setRepositoryId(event.target.value)}
        >
          {(repositories.data?.repositories ?? []).map((candidate) => (
            <option key={candidate.id} value={candidate.id}>
              {candidate.name}
            </option>
          ))}
        </select>
      )}
    </div>
  );
  return { scope, scopeId, picker, allowed: can(CATALOG_MANAGE) };
}

/** The editor of one scope's guardrails, or what stands in the way. */
export function GuardrailsManage({
  target,
  onCreate,
}: {
  target: GuardrailTarget;
  onCreate: () => void;
}) {
  if (!target.allowed) return <Empty>Guardrails are managed by an administrator.</Empty>;
  if (target.scopeId === null) return <Empty>Pick what the guardrails belong to.</Empty>;
  return (
    <Editor
      key={`${target.scope}:${target.scopeId}`}
      scope={target.scope}
      scopeId={target.scopeId}
      onCreate={onCreate}
    />
  );
}

/** The inventory of one scope's guardrails: each rule, its moments and its effect. */
export function GuardrailsList({
  target,
  onOpen,
}: {
  target: GuardrailTarget;
  onOpen: () => void;
}) {
  const stored = useGuardrails(target.scope, target.scopeId ?? "");
  const usage = useGuardrailUsage(
    guardrailFilters(target.scope, target.scopeId),
    target.allowed && target.scopeId !== null,
  );
  if (!target.allowed) return <Empty>Guardrails are managed by an administrator.</Empty>;
  if (target.scopeId === null) return <Empty>Pick what the guardrails belong to.</Empty>;
  if (stored.isError) return <Empty>The guardrails could not be read.</Empty>;
  if (!stored.data) return <Empty>Loading guardrails…</Empty>;
  const rules = stored.data.document.guardrails;
  return (
    <Section
      id="guardrails-list"
      title="Guardrails"
      description={`Version ${stored.data.version}, ${rules.length} rule(s) at this scope.`}
    >
      {rules.length === 0 && <Empty>No guardrails yet. Create one.</Empty>}
      {usage && usage.verdicts.length > 0 && (
        <p className="m-0 text-xs text-muted-foreground" data-testid="verdicts">
          Last {USAGE_DAYS} days:{" "}
          {usage.verdicts
            .map(({ verdict, count }) => `${Math.round(count)} ${verdict}`)
            .join(" · ")}
        </p>
      )}
      {rules.length > 0 && (
        <table className="w-full border-collapse text-xs">
          <thead>
            <tr className="text-left text-muted-foreground">
              <th className="py-1.5 font-medium">Name</th>
              <th className="py-1.5 font-medium">Moments</th>
              <th className="py-1.5 font-medium">Effect</th>
              {usage && <th className="py-1.5 font-medium">Judged / held</th>}
              <th className="py-1.5 font-medium">What it is for</th>
            </tr>
          </thead>
          <tbody>
            {rules.map((rule) => (
              <tr key={rule.name} className="border-t border-border">
                <td className="py-1.5">
                  <button
                    type="button"
                    onClick={onOpen}
                    className="cursor-pointer border-0 bg-transparent p-0 font-[inherit] font-semibold text-foreground underline"
                  >
                    {rule.name}
                  </button>
                </td>
                <td className="py-1.5">{rule.moments.join(", ")}</td>
                <td className="py-1.5">{rule.then.type.replace("_", " ")}</td>
                {usage && (
                  <td className="py-1.5">
                    <RuleUsage usage={usage.nodes.get(rule.name)?.get("when")} />
                  </td>
                )}
                <td className="py-1.5 text-muted-foreground">{rule.description ?? ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}

/** How often a rule was judged and how often its whole condition held: its root node. */
function RuleUsage({ usage }: { usage: NodeUsage | undefined }) {
  if (!usage || usage.evaluations === 0) {
    return <span className="text-muted-foreground">never judged</span>;
  }
  return (
    <span>
      {usage.evaluations} / {usage.matches}
    </span>
  );
}

/** Adds guardrails to what a scope holds and saves it: the Create tab. */
export function GuardrailsCreate({
  target,
  onCreated,
}: {
  target: GuardrailTarget;
  onCreated: () => void;
}) {
  const stored = useGuardrails(target.scope, target.scopeId ?? "");
  const client = useQueryClient();
  const [failure, setFailure] = useState<string | null>(null);
  if (!target.allowed) return <Empty>Guardrails are managed by an administrator.</Empty>;
  if (target.scopeId === null) return <Empty>Pick what the guardrails belong to.</Empty>;
  const { scope, scopeId } = target;
  if (stored.isError) return <Empty>The guardrails could not be read.</Empty>;
  if (!stored.data) return <Empty>Loading guardrails…</Empty>;
  const existing = stored.data.document;
  return (
    <>
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
      <GuardrailWizard
        key={`${scope}:${scopeId}:${stored.data.version}`}
        scope={scope}
        scopeId={scopeId}
        existing={existing}
        onAdd={async (added) => {
          setFailure(null);
          try {
            await api.put<GuardrailSetResponse>(
              `/v1/guardrails/${scope}/${scopeId}`,
              { guardrails: [...existing.guardrails, ...added] },
              newIdempotencyKey("io.magentos.guardrail.set"),
            );
            await client.invalidateQueries({ queryKey: keys.guardrails(scope, scopeId) });
            onCreated();
          } catch (error) {
            setFailure(error instanceof Error ? error.message : "The guardrails were not saved.");
          }
        }}
      />
    </>
  );
}

function Editor({
  scope,
  scopeId,
  onCreate,
}: {
  scope: GuardrailScope;
  scopeId: string;
  onCreate: () => void;
}) {
  const stored = useGuardrails(scope, scopeId);
  const usage = useGuardrailUsage(guardrailFilters(scope, scopeId));
  const client = useQueryClient();
  const [draft, setDraft] = useState<GuardrailSet | null>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [warnings, setWarnings] = useState<ValidateGuardrailsResponse["warnings"]>([]);
  const [decision, setDecision] = useState<GuardrailDecisionResponse | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

  // The stored document is the starting point, once.
  useEffect(() => {
    if (stored.data && draft === null) {
      setDraft(stored.data.document);
      setText(toText(stored.data.document));
    }
  }, [stored.data, draft]);

  if (stored.isError) {
    return <Empty>The guardrails could not be read.</Empty>;
  }
  if (!stored.data || draft === null) return <Empty>Loading guardrails…</Empty>;
  const current: GuardrailSetResponse = stored.data;

  /** A change made in the tree: the text follows, and the API checks it. */
  function edit(next: GuardrailSet) {
    setDraft(next);
    const written = toText(next);
    setText(written);
    check(written, false);
  }

  /** Asks the API whether `document` is valid; a valid one becomes the draft. */
  function check(document: string, adopt: boolean) {
    clearTimeout(timer.current);
    timer.current = setTimeout(async () => {
      const result = await api.post<ValidateGuardrailsResponse>(
        "/v1/guardrails/validate",
        { document },
        newIdempotencyKey("io.magentos.guardrail.validate"),
      );
      setProblem(result.valid ? null : result.error);
      setWarnings(result.warnings);
      if (adopt && result.valid && result.document) setDraft(result.document);
      setDecision(null);
    }, VALIDATE_DELAY_MS);
  }

  async function save() {
    if (draft === null) return;
    setSaveError(null);
    try {
      const response = await api.put<GuardrailSetResponse>(
        `/v1/guardrails/${scope}/${scopeId}`,
        draft,
        newIdempotencyKey("io.magentos.guardrail.set"),
      );
      setSaved(`Saved as version ${response.version}.`);
      await client.invalidateQueries({ queryKey: keys.guardrails(scope, scopeId) });
    } catch (error) {
      setSaveError(error instanceof Error ? error.message : "The guardrails were not saved.");
    }
  }

  const dirty = JSON.stringify(draft) !== JSON.stringify(current.document);

  return (
    <>
      <Section
        id="rules"
        title="Rules"
        description={`Version ${current.version}. Edit the tree or the text; both are one document.`}
        action={
          <div className="flex gap-2">
            <Button onClick={onCreate}>Add a guardrail</Button>
            <Button
              onClick={() => edit({ guardrails: [...draft.guardrails, newGuardrail(draft)] })}
            >
              Blank rule
            </Button>
            <Button variant="primary" disabled={!dirty || problem !== null} onClick={save}>
              Save
            </Button>
          </div>
        }
      >
        {saved && !dirty && <p className="m-0 text-xs text-muted-foreground">{saved}</p>}
        {saveError && (
          <p role="alert" className="m-0 text-xs text-destructive">
            {saveError}
          </p>
        )}
        <div className="grid gap-4 lg:grid-cols-2">
          <div className="flex flex-col gap-3">
            {draft.guardrails.length === 0 && <Empty>No guardrails yet.</Empty>}
            {draft.guardrails.map((guardrail, index) => (
              <GuardrailCard
                key={guardrail.name}
                guardrail={guardrail}
                results={resultsFor(decision, guardrail.name)}
                // Paths of an edited tree no longer mean what analytics counted.
                usage={dirty || !usage ? undefined : (usage.nodes.get(guardrail.name) ?? new Map())}
                onChange={(next) =>
                  edit({
                    guardrails: draft.guardrails.flatMap((existing, at) =>
                      at !== index ? [existing] : next === null ? [] : [next],
                    ),
                  })
                }
              />
            ))}
          </div>
          <div className="flex flex-col gap-2">
            <textarea
              aria-label="Document"
              spellCheck={false}
              className="min-h-80 w-full rounded-lg border border-border-strong bg-surface p-2 font-mono text-xs"
              value={text}
              onChange={(event) => {
                setText(event.target.value);
                check(event.target.value, true);
              }}
            />
            <p className="m-0 text-[11px] text-muted-foreground">
              JSON or YAML. Edits in the tree rewrite this as JSON.
            </p>
            {problem && (
              <p role="alert" className="m-0 text-xs text-destructive">
                {problem}
              </p>
            )}
            {warnings.map((warning) => (
              <p
                key={`${warning.guardrail}:${warning.path}:${warning.message}`}
                className="m-0 text-xs text-status-validating"
              >
                {warning.guardrail} at {warning.path}: {warning.message}
              </p>
            ))}
          </div>
        </div>
      </Section>
      <TryChange
        scope={scope}
        scopeId={scopeId}
        draft={draft}
        decision={decision}
        onDecision={setDecision}
        disabled={problem !== null}
      />
    </>
  );
}

export function GuardrailCard({
  guardrail,
  results,
  usage,
  onChange,
}: {
  guardrail: GuardrailSet["guardrails"][number];
  results: ReadonlyMap<string, import("@/gen/NodeVerdict").NodeVerdict>;
  usage?: ReadonlyMap<string, NodeUsage>;
  onChange: (next: GuardrailSet["guardrails"][number] | null) => void;
}) {
  const stats = useMemo(() => treeStats(guardrail.when), [guardrail.when]);
  return (
    <div className={`${CARD} flex flex-col gap-2 p-3`} data-guardrail={guardrail.name}>
      <div className="flex flex-wrap items-center gap-2">
        <input
          aria-label={`Name of ${guardrail.name}`}
          className={`${FIELD} w-48 font-semibold`}
          value={guardrail.name}
          onChange={(event) => onChange({ ...guardrail, name: event.target.value })}
        />
        <select
          aria-label={`Effect of ${guardrail.name}`}
          className={FIELD}
          value={guardrail.then.type}
          onChange={(event) => onChange(withEffect(guardrail, effectOf(event.target.value)))}
        >
          <option value="deny">deny</option>
          <option value="require_approval">require approval</option>
          <option value="require_check">require check</option>
          <option value="warn">warn</option>
        </select>
        {guardrail.then.type === "require_approval" && (
          <input
            aria-label={`Approvals of ${guardrail.name}`}
            className={`${FIELD} w-14`}
            inputMode="numeric"
            value={guardrail.then.approvals}
            onChange={(event) =>
              onChange(
                withEffect(guardrail, {
                  type: "require_approval",
                  approvals: Number(event.target.value) || 1,
                }),
              )
            }
          />
        )}
        {guardrail.then.type === "require_check" && (
          <input
            aria-label={`Check of ${guardrail.name}`}
            className={`${FIELD} w-32 font-mono`}
            value={guardrail.then.name}
            onChange={(event) =>
              onChange(withEffect(guardrail, { type: "require_check", name: event.target.value }))
            }
          />
        )}
        <Button size="sm" variant="danger" onClick={() => onChange(null)}>
          Delete
        </Button>
      </div>
      <fieldset className="m-0 flex flex-wrap gap-3 border-0 p-0 text-xs">
        <legend className="sr-only">Moments of {guardrail.name}</legend>
        {(["claim", "propose", "integrate"] as const).map((moment) => (
          <label key={moment} className="flex items-center gap-1">
            <input
              type="checkbox"
              checked={guardrail.moments.includes(moment)}
              onChange={(event) =>
                onChange({
                  ...guardrail,
                  moments: event.target.checked
                    ? [...guardrail.moments, moment]
                    : guardrail.moments.filter((existing) => existing !== moment),
                })
              }
            />
            {moment}
          </label>
        ))}
      </fieldset>
      <ConditionTree
        root
        node={guardrail.when}
        path="when"
        results={results}
        usage={usage}
        onChange={(next: Condition | null) => next && onChange({ ...guardrail, when: next })}
      />
      <p className="m-0 text-[11px] text-muted-foreground">
        {stats.nodes} node(s), {stats.depth} deep (at most 32 and 5).
      </p>
    </div>
  );
}

function effectOf(type: string): GuardrailSet["guardrails"][number]["then"] {
  switch (type) {
    case "deny":
      return { type: "deny" };
    case "require_approval":
      return { type: "require_approval", approvals: 1 };
    case "require_check":
      return { type: "require_check", name: "ci" };
    default:
      return { type: "warn" };
  }
}

export function TryChange({
  scope,
  scopeId,
  draft,
  decision,
  onDecision,
  disabled,
}: {
  scope: GuardrailScope;
  scopeId: string;
  draft: GuardrailSet;
  decision: GuardrailDecisionResponse | null;
  onDecision: (decision: GuardrailDecisionResponse | null) => void;
  disabled: boolean;
}) {
  const [moment, setMoment] = useState<"claim" | "propose" | "integrate">("propose");
  const [targetRef, setTargetRef] = useState("refs/heads/main");
  const [paths, setPaths] = useState("");
  const [lines, setLines] = useState("0");
  const [actor, setActor] = useState<"agent" | "user" | "operator">("agent");
  const [failure, setFailure] = useState<string | null>(null);

  async function run() {
    setFailure(null);
    try {
      onDecision(
        await api.post<GuardrailDecisionResponse>(
          "/v1/guardrails/simulate",
          {
            scope,
            scope_id: scopeId,
            draft,
            moment,
            target_ref: targetRef,
            paths: paths
              .split("\n")
              .map((line) => line.trim())
              .filter(Boolean),
            lines_changed: Number(lines) || 0,
            actor,
            checks: {},
          },
          newIdempotencyKey("io.magentos.guardrail.simulate"),
        ),
      );
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The change could not be judged.");
    }
  }

  return (
    <Section
      id="try"
      title="Try a change"
      description="Describe a change; the draft above judges it, and every node shows what it found."
    >
      <div className={`${CARD} flex flex-col gap-3 p-3`}>
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <select
            aria-label="Moment"
            className={FIELD}
            value={moment}
            onChange={(event) => setMoment(event.target.value as typeof moment)}
          >
            <option value="claim">claim</option>
            <option value="propose">propose</option>
            <option value="integrate">integrate</option>
          </select>
          <input
            aria-label="Target ref"
            className={`${FIELD} w-48 font-mono`}
            value={targetRef}
            onChange={(event) => setTargetRef(event.target.value)}
          />
          <select
            aria-label="Actor"
            className={FIELD}
            value={actor}
            onChange={(event) => setActor(event.target.value as typeof actor)}
          >
            <option value="agent">an agent</option>
            <option value="user">a person</option>
            <option value="operator">an operator</option>
          </select>
          <input
            aria-label="Lines changed"
            className={`${FIELD} w-24`}
            inputMode="numeric"
            value={lines}
            onChange={(event) => setLines(event.target.value)}
          />
        </div>
        <textarea
          aria-label="Changed paths"
          placeholder="One changed path per line"
          className="min-h-20 rounded-lg border border-border-strong bg-surface p-2 font-mono text-xs"
          value={paths}
          onChange={(event) => setPaths(event.target.value)}
        />
        <div className="flex items-center gap-3">
          <Button variant="primary" disabled={disabled} onClick={run}>
            Judge the change
          </Button>
          {decision && (
            <output className="text-xs font-semibold" data-verdict={decision.verdict.type}>
              {verdictSummary(decision)}
            </output>
          )}
          {failure && (
            <span role="alert" className="text-xs text-destructive">
              {failure}
            </span>
          )}
        </div>
      </div>
    </Section>
  );
}
