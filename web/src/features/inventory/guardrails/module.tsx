/**
 * The guardrails of the inventory: the rules enforced on what agents may do
 * (docs/GUARDRAILS.md). Unlike skills and instructions, the guardrails of a
 * scope are one document: the workspace keeps one draft of it, every rule is
 * edited in that draft, and one bar saves it all. The API validates every edit
 * as it is made and judges a described change against the draft, so a rule's
 * tree shows what each node found before anything is saved.
 *
 * Its views: the overview (every rule of the scope, with what analytics saw),
 * one rule beside the list, a new rule (the wizard), and the whole document as
 * JSON or YAML.
 */
import { useQueryClient } from "@tanstack/react-query";
import { FileCode, Plus, ShieldCheck } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useGuardrails } from "@/api/queries";
import { useGuardrailUsage } from "@/api/usage";
import { useScopeTarget } from "@/components/ScopeTarget";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { Tag } from "@/components/ui/tag";
import { newGuardrail, resultsFor, toText } from "@/domain/guardrails";
import { NEW_ITEM } from "@/domain/inventory";
import { guardrailFilters, type NodeUsage, USAGE_DAYS } from "@/domain/usage";
import {
  CollectionEmpty,
  CollectionToolbar,
  ItemList,
  ItemRow,
  SplitView,
  useCollection,
} from "@/features/inventory/kit/Collection";
import type { InventoryModule, InventoryView } from "@/features/inventory/kit/module";
import { Failure, ItemHeader, PendingBar } from "@/features/inventory/kit/parts";
import type { Guardrail } from "@/gen/Guardrail";
import type { GuardrailDecisionResponse } from "@/gen/GuardrailDecisionResponse";
import type { GuardrailScope } from "@/gen/GuardrailScope";
import type { GuardrailSet } from "@/gen/GuardrailSet";
import type { GuardrailSetResponse } from "@/gen/GuardrailSetResponse";
import type { ValidateGuardrailsResponse } from "@/gen/ValidateGuardrailsResponse";
import { GuardrailWizard } from "./GuardrailWizard";
import { GuardrailCard, TryChange } from "./parts";

/** The address of the whole document, beside the rules' names. */
const DOCUMENT = "@document";
const VALIDATE_DELAY_MS = 400;

const EFFECTS: Record<Guardrail["then"]["type"], string> = {
  deny: "deny",
  require_approval: "require approval",
  require_check: "require check",
  warn: "warn",
};

function GuardrailsWorkspace(view: InventoryView) {
  const target = useScopeTarget();
  if (!target.allowed) return <Empty>Guardrails are managed by an administrator.</Empty>;
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="font-medium text-muted-foreground">Guardrails of</span>
        {target.picker}
      </div>
      {target.scopeId === null ? (
        <Empty>Pick what the guardrails belong to.</Empty>
      ) : (
        <ScopeGuardrails
          key={`${target.scope}:${target.scopeId}`}
          scope={target.scope}
          scopeId={target.scopeId}
          view={view}
        />
      )}
    </div>
  );
}

/** The draft of one scope's document: what is stored, what is edited, and what the API said of it. */
function useDraft(scope: GuardrailScope, scopeId: string) {
  const stored = useGuardrails(scope, scopeId);
  const client = useQueryClient();
  const [draft, setDraft] = useState<GuardrailSet | null>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [warnings, setWarnings] = useState<ValidateGuardrailsResponse["warnings"]>([]);
  const [decision, setDecision] = useState<GuardrailDecisionResponse | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  // The stored document is the starting point, once.
  useEffect(() => {
    if (stored.data && draft === null) {
      setDraft(stored.data.document);
      setText(toText(stored.data.document));
    }
  }, [stored.data, draft]);

  /** Asks the API whether `document` is valid; a valid one becomes the draft when `adopt`. */
  function check(document: string, adopt: boolean) {
    clearTimeout(timer.current);
    timer.current = setTimeout(async () => {
      try {
        const result = await api.post<ValidateGuardrailsResponse>(
          "/v1/guardrails/validate",
          { document },
          newIdempotencyKey("io.magentos.guardrail.validate"),
        );
        setProblem(result.valid ? null : result.error);
        setWarnings(result.warnings);
        if (adopt && result.valid && result.document) setDraft(result.document);
        setDecision(null);
      } catch (error) {
        setProblem(describeError(error));
      }
    }, VALIDATE_DELAY_MS);
  }

  /** A change made to the rules: the text follows, and the API checks it. */
  function edit(next: GuardrailSet) {
    setDraft(next);
    setSaved(null);
    const written = toText(next);
    setText(written);
    check(written, false);
  }

  /** A change made to the text: the rules follow once the API finds it valid. */
  function write(next: string) {
    setText(next);
    setSaved(null);
    check(next, true);
  }

  /** Saves `document` (the draft unless given) as the scope's guardrails. */
  async function save(document: GuardrailSet | null = draft): Promise<boolean> {
    if (document === null) return false;
    setFailure(null);
    setSaving(true);
    try {
      const response = await api.put<GuardrailSetResponse>(
        `/v1/guardrails/${scope}/${scopeId}`,
        document,
        newIdempotencyKey("io.magentos.guardrail.set"),
      );
      setDraft(response.document);
      setText(toText(response.document));
      setSaved(`Saved as version ${response.version}.`);
      await client.invalidateQueries({ queryKey: keys.guardrails(scope, scopeId) });
      return true;
    } catch (error) {
      setFailure(describeError(error));
      return false;
    } finally {
      setSaving(false);
    }
  }

  function discard() {
    if (!stored.data) return;
    clearTimeout(timer.current);
    setDraft(stored.data.document);
    setText(toText(stored.data.document));
    setProblem(null);
    setWarnings([]);
    setDecision(null);
  }

  const dirty =
    draft !== null &&
    stored.data !== undefined &&
    JSON.stringify(draft) !== JSON.stringify(stored.data.document);

  return {
    stored,
    draft,
    text,
    problem,
    warnings,
    decision,
    setDecision,
    saved,
    failure,
    saving,
    dirty,
    edit,
    write,
    save,
    discard,
  };
}

function ScopeGuardrails({
  scope,
  scopeId,
  view,
}: {
  scope: GuardrailScope;
  scopeId: string;
  view: InventoryView;
}) {
  const state = useDraft(scope, scopeId);
  const renaming = useRef<number | null>(null);
  const usage = useGuardrailUsage(guardrailFilters(scope, scopeId));
  const rules = state.draft?.guardrails ?? [];
  const collection = useCollection(
    rules.map((rule) => ({ ...rule, description: rule.description ?? "" })),
  );
  if (state.stored.isError) return <Empty>The guardrails could not be read.</Empty>;
  if (!state.stored.data || state.draft === null) return <Empty>Loading guardrails…</Empty>;
  const draft = state.draft;
  const version = state.stored.data.version;

  const addBlank = () => {
    const rule = newGuardrail(draft);
    state.edit({ guardrails: [...draft.guardrails, rule] });
    view.open(rule.name);
  };
  // Paths of an edited tree no longer mean what analytics counted.
  const usageOf = (name: string) =>
    state.dirty || !usage ? undefined : (usage.nodes.get(name) ?? new Map<string, NodeUsage>());

  const pending = state.dirty ? (
    <PendingBar
      message={
        state.problem
          ? "The document has a problem: fix it to save."
          : `Unsaved changes to the guardrails of this ${scope}. Saving makes version ${version + 1}.`
      }
      disabled={state.problem !== null}
      busy={state.saving}
      onSave={() => void state.save()}
      onDiscard={state.discard}
    />
  ) : state.saved ? (
    <p className="m-0 text-xs text-muted-foreground">{state.saved}</p>
  ) : null;

  if (view.selected === null) {
    return (
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <CollectionToolbar state={collection} noun="guardrails" statuses={false} />
          <div className="flex flex-wrap gap-2">
            <Button onClick={() => view.open(DOCUMENT)}>
              <FileCode aria-hidden />
              Edit as text
            </Button>
            <Button onClick={addBlank}>Blank rule</Button>
            <Button variant="primary" onClick={() => view.open(NEW_ITEM)}>
              <Plus aria-hidden />
              New guardrail
            </Button>
          </div>
        </div>
        <Failure>{state.failure}</Failure>
        {pending}
        <CollectionEmpty
          isError={false}
          loaded
          total={rules.length}
          shown={collection.shown.length}
          noun="guardrails"
          firstTime="No guardrails yet."
        />
        {usage && usage.verdicts.length > 0 && (
          <p className="m-0 text-xs text-muted-foreground" data-testid="verdicts">
            Last {USAGE_DAYS} days:{" "}
            {usage.verdicts
              .map(({ verdict, count }) => `${Math.round(count)} ${verdict}`)
              .join(" · ")}
          </p>
        )}
        {collection.shown.length > 0 && (
          <div className="overflow-x-auto rounded-xl border border-border bg-surface">
            <table className="w-full border-collapse text-xs">
              <thead>
                <tr className="text-left text-muted-foreground">
                  <th className="px-3 py-2 font-medium">Name</th>
                  <th className="px-3 py-2 font-medium">Effect</th>
                  <th className="px-3 py-2 font-medium">Moments</th>
                  {usage && <th className="px-3 py-2 font-medium">Judged / held</th>}
                  <th className="px-3 py-2 font-medium">What it is for</th>
                </tr>
              </thead>
              <tbody>
                {collection.shown.map((rule) => (
                  <tr
                    key={rule.name}
                    className="cursor-pointer border-t border-border hover:bg-surface-2"
                    onClick={() => view.open(rule.name)}
                  >
                    <td className="px-3 py-2">
                      <Button
                        variant="link"
                        onClick={(event) => {
                          event.stopPropagation();
                          view.open(rule.name);
                        }}
                        className="font-semibold text-foreground"
                      >
                        {rule.name}
                      </Button>
                    </td>
                    <td className="px-3 py-2">
                      <EffectTag effect={rule.then.type} />
                    </td>
                    <td className="px-3 py-2">{rule.moments.join(", ")}</td>
                    {usage && (
                      <td className="px-3 py-2 tabular-nums">
                        <RuleUsage usage={usage.nodes.get(rule.name)?.get("when")} />
                      </td>
                    )}
                    <td className="px-3 py-2 text-muted-foreground">{rule.description}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    );
  }

  const found = draft.guardrails.findIndex((rule) => rule.name === view.selected);
  // While a rename is empty or clashes, the address keeps the old name: the rule stays open by place.
  const index = found >= 0 ? found : (renaming.current ?? -1);
  const current = index >= 0 ? draft.guardrails[index] : undefined;
  const replace = (next: Guardrail | null) => {
    const guardrails = draft.guardrails.flatMap((existing, at) =>
      at !== index ? [existing] : next === null ? [] : [next],
    );
    state.edit({ guardrails });
    renaming.current = null;
    if (next === null) {
      view.open(null);
    } else if (next.name !== view.selected) {
      const unique = guardrails.filter((rule) => rule.name === next.name).length === 1;
      if (next.name.trim() !== "" && unique) view.open(next.name, undefined, { replace: true });
      else renaming.current = index;
    }
  };

  return (
    <SplitView
      aside={
        <>
          <Button
            variant={view.selected === NEW_ITEM ? "primary" : "outline"}
            onClick={() => view.open(NEW_ITEM)}
          >
            <Plus aria-hidden />
            New guardrail
          </Button>
          <CollectionToolbar state={collection} noun="guardrails" statuses={false} compact />
          <ItemList label="Guardrails">
            {collection.shown.map((rule) => (
              <ItemRow
                key={rule.name}
                title={rule.name}
                subtitle={rule.moments.join(", ")}
                badge={<EffectTag effect={rule.then.type} />}
                selected={rule.name === view.selected}
                onOpen={() => view.open(rule.name)}
              />
            ))}
          </ItemList>
          {rules.length === 0 && <Empty>No guardrails yet.</Empty>}
          <ItemList label="As text">
            <ItemRow
              title="Whole document"
              subtitle="JSON or YAML"
              badge={<FileCode className="size-3.5 text-muted-foreground" aria-hidden />}
              selected={view.selected === DOCUMENT}
              onOpen={() => view.open(DOCUMENT)}
            />
          </ItemList>
        </>
      }
    >
      <Failure>{state.failure}</Failure>
      {view.selected === NEW_ITEM ? (
        <>
          <ItemHeader
            title="New guardrail"
            meta={
              state.dirty
                ? "Adding it saves the guardrails of this scope, your unsaved changes with it."
                : "Start from a common rule or import a document, try it on a change, then add it."
            }
          />
          <GuardrailWizard
            scope={scope}
            scopeId={scopeId}
            existing={draft}
            onAdd={async (added) => {
              const saved = await state.save({ guardrails: [...draft.guardrails, ...added] });
              if (saved) view.open(added[0]?.name ?? null);
            }}
          />
        </>
      ) : view.selected === DOCUMENT ? (
        <>
          <ItemHeader
            title="Whole document"
            meta={`Version ${version}. JSON or YAML; edits here and in the rules are one document.`}
          />
          <textarea
            aria-label="Document"
            spellCheck={false}
            className="min-h-96 w-full rounded-lg border border-border-strong bg-surface p-3 font-mono text-xs leading-[18px]"
            value={state.text}
            onChange={(event) => state.write(event.target.value)}
          />
          {state.problem && (
            <p role="alert" className="m-0 text-xs text-destructive">
              {state.problem}
            </p>
          )}
          {state.warnings.map((warning) => (
            <p
              key={`${warning.guardrail}:${warning.path}:${warning.message}`}
              className="m-0 text-xs text-status-validating"
            >
              {warning.guardrail} at {warning.path}: {warning.message}
            </p>
          ))}
          {pending}
        </>
      ) : current ? (
        <>
          <ItemHeader
            title={current.name}
            badges={<EffectTag effect={current.then.type} />}
            meta={current.description || `At ${current.moments.join(", ") || "no moment yet"}.`}
          />
          <GuardrailCard
            guardrail={current}
            results={resultsFor(state.decision, current.name)}
            usage={usageOf(current.name)}
            onChange={replace}
          />
          {state.problem && (
            <p role="alert" className="m-0 text-xs text-destructive">
              {state.problem}
            </p>
          )}
          {pending}
          <TryChange
            scope={scope}
            scopeId={scopeId}
            draft={draft}
            decision={state.decision}
            onDecision={state.setDecision}
            disabled={state.problem !== null}
          />
        </>
      ) : (
        <Empty>
          No guardrail is named {view.selected} here.{" "}
          <Button variant="link" onClick={() => view.open(null)}>
            Back to all guardrails
          </Button>
        </Empty>
      )}
    </SplitView>
  );
}

function EffectTag({ effect }: { effect: Guardrail["then"]["type"] }) {
  return (
    <Tag
      className={
        effect === "deny"
          ? "border-destructive text-destructive"
          : effect === "warn"
            ? "border-status-validating text-status-validating"
            : undefined
      }
    >
      {EFFECTS[effect]}
    </Tag>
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

export const guardrailsModule: InventoryModule = {
  kind: "guardrails",
  label: "Guardrails",
  icon: ShieldCheck,
  blurb:
    "Rules the control plane enforces on what agents may do. A lower scope adds rules; it never relaxes one it inherits.",
  Workspace: GuardrailsWorkspace,
};
