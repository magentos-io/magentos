/**
 * The guardrail wizard: build a rule from a starting point or import a
 * document (JSON or YAML), judge a described change against it, then add it to
 * the draft of the page, which is saved from there (docs/GUARDRAILS.md). The
 * API validates every document; this only walks the steps.
 */
import { useEffect, useRef, useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { CodeEditor } from "@/components/ui/code-editor";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Wizard } from "@/components/Wizard";
import {
  GUARDRAIL_PRESETS,
  nameClash,
  newGuardrail,
  resultsFor,
  toText,
} from "@/domain/guardrails";
import type { Guardrail } from "@/gen/Guardrail";
import type { GuardrailDecisionResponse } from "@/gen/GuardrailDecisionResponse";
import type { GuardrailScope } from "@/gen/GuardrailScope";
import type { GuardrailSet } from "@/gen/GuardrailSet";
import type { ValidateGuardrailsResponse } from "@/gen/ValidateGuardrailsResponse";
import { type Language, sniff } from "@/lib/highlight";
import { cn } from "@/lib/utils";
import { GuardrailCard, TryChange } from "./GuardrailsPage";

const VALIDATE_DELAY_MS = 400;
const STEPS = [{ label: "Start" }, { label: "Rule" }, { label: "Try" }, { label: "Add" }];

type Start = "preset" | "import";

export function GuardrailWizard({
  open,
  onOpenChange,
  scope,
  scopeId,
  existing,
  onAdd,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  scope: GuardrailScope;
  scopeId: string;
  existing: GuardrailSet;
  onAdd: (added: Guardrail[]) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[90vh] max-w-3xl overflow-y-auto">
        <DialogTitle>Add a guardrail</DialogTitle>
        <DialogDescription>
          Build a rule or import a document. It joins the draft; nothing is enforced until you save.
        </DialogDescription>
        <Steps
          scope={scope}
          scopeId={scopeId}
          existing={existing}
          onAdd={(added) => {
            onAdd(added);
            onOpenChange(false);
          }}
        />
      </DialogContent>
    </Dialog>
  );
}

function Steps({
  scope,
  scopeId,
  existing,
  onAdd,
}: {
  scope: GuardrailScope;
  scopeId: string;
  existing: GuardrailSet;
  onAdd: (added: Guardrail[]) => void;
}) {
  const [step, setStep] = useState(0);
  const [start, setStart] = useState<Start>("preset");
  const [preset, setPreset] = useState<string>("blank");
  const [rule, setRule] = useState<Guardrail>(() => newGuardrail(existing));
  const [text, setText] = useState("");
  const [imported, setImported] = useState<Guardrail[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [warnings, setWarnings] = useState<ValidateGuardrailsResponse["warnings"]>([]);
  const [decision, setDecision] = useState<GuardrailDecisionResponse | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const added = start === "import" ? (imported ?? []) : [rule];
  const clash = nameClash(existing, added);
  const language: Language = sniff(text);
  const combined: GuardrailSet = { guardrails: [...existing.guardrails, ...added] };

  function pick(id: string) {
    setPreset(id);
    const made = GUARDRAIL_PRESETS.find((candidate) => candidate.id === id)?.build();
    const base = newGuardrail(existing);
    // A preset's name is taken when the draft already has it: number it.
    const taken = new Set(existing.guardrails.map((guardrail) => guardrail.name));
    let name = made?.name ?? base.name;
    for (let n = 2; taken.has(name); n += 1) name = `${made?.name ?? base.name}-${n}`;
    setRule(made ? { ...made, name } : base);
  }

  /** Asks the API whether the pasted document is valid; a valid one is imported. */
  function check(document: string) {
    setText(document);
    setImported(null);
    clearTimeout(timer.current);
    if (document.trim() === "") {
      setProblem(null);
      setWarnings([]);
      return;
    }
    timer.current = setTimeout(async () => {
      try {
        const result = await api.post<ValidateGuardrailsResponse>(
          "/v1/guardrails/validate",
          { document },
          newIdempotencyKey("io.magentos.guardrail.validate"),
        );
        setProblem(result.valid ? null : result.error);
        setWarnings(result.warnings);
        setImported(result.valid && result.document ? result.document.guardrails : null);
      } catch (error) {
        setProblem(describeError(error));
      }
    }, VALIDATE_DELAY_MS);
  }

  const ready =
    start === "import" ? imported !== null && imported.length > 0 : rule.name.trim() !== "";
  const blocked = step === 1 && (!ready || clash !== null);

  return (
    <Wizard
      steps={STEPS}
      step={step}
      onStep={setStep}
      canNext={!blocked}
      nextLabel="Add to the draft"
      onNext={step === 3 ? () => onAdd(added) : undefined}
    >
      {step === 0 && (
        <>
          <fieldset className="m-0 grid gap-2 border-0 p-0 sm:grid-cols-2">
            <legend className="sr-only">Start</legend>
            {[
              ...GUARDRAIL_PRESETS.map((option) => ({ ...option, mode: "preset" as const })),
              {
                id: "blank",
                label: "Start blank",
                hint: "An empty rule to build yourself",
                mode: "preset" as const,
              },
              {
                id: "import",
                label: "Import a document",
                hint: "Paste or upload JSON or YAML",
                mode: "import" as const,
              },
            ].map((option) => {
              const chosen =
                option.mode === "import"
                  ? start === "import"
                  : start === "preset" && preset === option.id;
              return (
                <button
                  key={option.id}
                  type="button"
                  aria-pressed={chosen}
                  onClick={() => {
                    setStart(option.mode);
                    if (option.mode === "preset") pick(option.id);
                  }}
                  className={cn(
                    "flex cursor-pointer flex-col gap-0.5 rounded-lg border border-border bg-surface p-3 text-left font-[inherit] text-foreground",
                    chosen && "border-ink",
                  )}
                >
                  <span className="text-[13px] font-semibold">{option.label}</span>
                  <span className="text-[11px] text-muted-foreground">{option.hint}</span>
                </button>
              );
            })}
          </fieldset>
          <p className="m-0 text-[11px] text-muted-foreground">
            A lower scope adds rules; it never relaxes one it inherits.
          </p>
        </>
      )}
      {step === 1 && start === "preset" && (
        <>
          <Input
            aria-label="Description"
            placeholder="What this rule is for"
            value={rule.description ?? ""}
            onChange={(event) => setRule({ ...rule, description: event.target.value })}
          />
          <GuardrailCard
            guardrail={rule}
            results={new Map()}
            onChange={(next) => next && setRule(next)}
          />
        </>
      )}
      {step === 1 && start === "import" && (
        <>
          <input
            aria-label="Guardrail file"
            type="file"
            accept=".json,.yaml,.yml,application/json,text/yaml"
            className="text-xs"
            onChange={async (event) => {
              const file = event.target.files?.[0];
              if (file) check(await file.text());
            }}
          />
          <CodeEditor
            label="Imported document"
            language={language}
            value={text}
            onChange={check}
            className="min-h-64"
            placeholder={'{ "guardrails": [ … ] }  or  guardrails:\n  - name: …'}
          />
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
          {imported && (
            <p className="m-0 text-xs text-muted-foreground">
              Valid: {imported.length} guardrail(s) ({imported.map((item) => item.name).join(", ")}
              ).
            </p>
          )}
        </>
      )}
      {step === 1 && clash && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {clash}
        </p>
      )}
      {step === 2 && (
        <>
          <p className="m-0 text-xs text-muted-foreground">
            Optional: describe a change and see what the draft, with this rule, decides.
          </p>
          <TryChange
            scope={scope}
            scopeId={scopeId}
            draft={combined}
            decision={decision}
            onDecision={setDecision}
            disabled={false}
          />
          {decision && (
            <div className="flex flex-col gap-1">
              {added.map((guardrail) => (
                <p key={guardrail.name} className="m-0 text-xs">
                  {guardrail.name}:{" "}
                  {[...resultsFor(decision, guardrail.name)]
                    .map(([, v]) => v.replace("_", " "))
                    .join(", ") || "no verdict"}
                </p>
              ))}
            </div>
          )}
        </>
      )}
      {step === 3 && (
        <>
          <p className="m-0 text-xs">
            {added.length} guardrail(s) join the draft of this {scope}. Save it on the page to
            enforce it.
          </p>
          <CodeEditor
            label="Added document"
            language="json"
            readOnly
            value={toText({ guardrails: added })}
            onChange={() => {}}
            className="min-h-48"
          />
        </>
      )}
    </Wizard>
  );
}
