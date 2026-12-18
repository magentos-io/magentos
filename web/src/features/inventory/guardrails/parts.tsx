/**
 * The pieces of a guardrail an operator edits and tries: the card of one rule
 * (its name, effect, moments, and condition tree) and the form that describes
 * a change for the draft to judge (docs/GUARDRAILS.md). The workspace and the
 * wizard both draw with them.
 */
import { type ReactNode, useMemo, useState } from "react";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { CARD } from "@/components/ui/layout";
import { treeStats, verdictSummary, withEffect } from "@/domain/guardrails";
import type { NodeUsage } from "@/domain/usage";
import type { Condition } from "@/gen/Condition";
import type { GuardrailDecisionResponse } from "@/gen/GuardrailDecisionResponse";
import type { GuardrailScope } from "@/gen/GuardrailScope";
import type { GuardrailSet } from "@/gen/GuardrailSet";
import type { NodeVerdict } from "@/gen/NodeVerdict";
import { ConditionTree } from "./ConditionTree";

export const FIELD =
  "h-7 rounded-[7px] border border-border-strong bg-surface px-2 text-xs text-foreground";

export function GuardrailCard({
  guardrail,
  results,
  usage,
  onChange,
}: {
  guardrail: GuardrailSet["guardrails"][number];
  results: ReadonlyMap<string, NodeVerdict>;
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
          <ApprovalFields
            name={guardrail.name}
            effect={guardrail.then}
            onChange={(effect) => onChange(withEffect(guardrail, effect))}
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

type ApprovalEffect = Extract<
  GuardrailSet["guardrails"][number]["then"],
  { type: "require_approval" }
>;

/** The three minimums of a `require_approval` effect: any kind, humans, agents. */
function ApprovalFields({
  name,
  effect,
  onChange,
}: {
  name: string;
  effect: ApprovalEffect;
  onChange: (effect: ApprovalEffect) => void;
}) {
  const fields = [
    ["approvals", "Approvals", "any"],
    ["humans", "Human approvals", "humans"],
    ["agents", "Agent approvals", "agents"],
  ] as const;
  return (
    <>
      {fields.map(([key, label, hint]) => (
        <label key={key} className="flex items-center gap-1 text-xs text-muted-foreground">
          {hint}
          <input
            aria-label={`${label} of ${name}`}
            className={`${FIELD} w-14`}
            inputMode="numeric"
            value={effect[key] ?? 0}
            onChange={(event) => {
              const next = Math.min(10, Math.max(0, Number(event.target.value) || 0));
              onChange({ ...effect, [key]: next });
            }}
          />
        </label>
      ))}
    </>
  );
}

function effectOf(type: string): GuardrailSet["guardrails"][number]["then"] {
  switch (type) {
    case "deny":
      return { type: "deny" };
    case "require_approval":
      return { type: "require_approval", humans: 1 };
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
      description="Describe a change: the draft judges it, and every node of the rules shows what it found."
    >
      <div className={`${CARD} flex flex-col gap-3 p-3`}>
        <div className="flex flex-wrap items-end gap-3 text-xs">
          <Field label="When">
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
          </Field>
          <Field label="By">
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
          </Field>
          <Field label="Into">
            <input
              aria-label="Target ref"
              className={`${FIELD} w-48 font-mono`}
              value={targetRef}
              onChange={(event) => setTargetRef(event.target.value)}
            />
          </Field>
          <Field label="Lines changed">
            <input
              aria-label="Lines changed"
              className={`${FIELD} w-24`}
              inputMode="numeric"
              value={lines}
              onChange={(event) => setLines(event.target.value)}
            />
          </Field>
        </div>
        <Field label="Changed paths">
          <textarea
            aria-label="Changed paths"
            placeholder="One changed path per line"
            className="min-h-20 rounded-lg border border-border-strong bg-surface p-2 font-mono text-xs"
            value={paths}
            onChange={(event) => setPaths(event.target.value)}
          />
        </Field>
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

/** A caption over a field of the form. */
function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1">
      <span className="text-[11px] font-medium text-muted-foreground">{label}</span>
      {children}
    </div>
  );
}
