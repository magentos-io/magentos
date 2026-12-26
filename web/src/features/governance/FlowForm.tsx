/**
 * A form for a flow document: its steps, each with the duty that does it, the
 * kind of task it makes, whether a person approves first, and what a failure
 * does. It reads and writes the same JSON the text editor shows, so the two
 * never disagree; the rules (duty matrix fit, step limits) stay the server's.
 */
import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";

export type FailureAction =
  | { action: "stop" }
  | { action: "retry"; max: number }
  | { action: "back"; to: string };

export type FlowStep = {
  id: string;
  duty: string;
  kind: string;
  title?: string;
  gate?: "auto" | "approval";
  on_failure?: FailureAction;
};

export type FlowDocument = { description?: string; steps: FlowStep[] };

/** The duties a deployment starts with (`BUILT_IN_DUTIES` in the contracts). */
export const BUILT_IN_DUTIES = [
  "orchestrator",
  "architect",
  "planner",
  "developer",
  "tester",
  "reviewer",
  "composer",
] as const;
const DEFAULT_DUTY = "developer";
const KINDS = ["design", "plan", "orchestrate", "work"] as const;

/** The flow in `text`, or `null` when it is not JSON a form can show. */
export function parseFlow(text: string): FlowDocument | null {
  try {
    const value: unknown = JSON.parse(text);
    if (typeof value !== "object" || value === null) return null;
    const steps = (value as { steps?: unknown }).steps;
    if (!Array.isArray(steps)) return null;
    return value as FlowDocument;
  } catch {
    return null;
  }
}

/** A step id not used yet: `step-1`, `step-2`, … */
export function freshStepId(steps: readonly FlowStep[]): string {
  for (let n = steps.length + 1; ; n += 1) {
    const id = `step-${n}`;
    if (!steps.some((step) => step.id === id)) return id;
  }
}

/** `steps` with the one at `index` moved by `by`, or unchanged at the ends. */
export function moveStep(steps: readonly FlowStep[], index: number, by: -1 | 1): FlowStep[] {
  const target = index + by;
  if (target < 0 || target >= steps.length) return [...steps];
  const next = [...steps];
  const [moved] = next.splice(index, 1);
  if (moved) next.splice(target, 0, moved);
  return next;
}

/** The failure action after the person picked `action` for a step. */
export function failureFor(
  action: FailureAction["action"],
  earlier: readonly FlowStep[],
): FailureAction {
  if (action === "retry") return { action: "retry", max: 2 };
  if (action === "back") return { action: "back", to: earlier[earlier.length - 1]?.id ?? "" };
  return { action: "stop" };
}

export function FlowForm({
  flow,
  duties,
  onChange,
}: {
  flow: FlowDocument;
  duties: readonly string[];
  onChange: (flow: FlowDocument) => void;
}) {
  const setSteps = (steps: FlowStep[]) => onChange({ ...flow, steps });
  const setStep = (index: number, patch: Partial<FlowStep>) =>
    setSteps(flow.steps.map((step, at) => (at === index ? { ...step, ...patch } : step)));

  return (
    <div className="flex flex-col gap-3">
      <label className="flex flex-col gap-1 text-xs">
        <span className="text-faint">What the flow is for</span>
        <Input
          aria-label="Description"
          value={flow.description ?? ""}
          onChange={(event) => onChange({ ...flow, description: event.target.value })}
        />
      </label>
      {flow.steps.map((step, index) => {
        const earlier = flow.steps.slice(0, index);
        const failure = step.on_failure ?? { action: "stop" };
        return (
          <fieldset
            // biome-ignore lint/suspicious/noArrayIndexKey: the id is editable, so keying by it would remount the field on every keystroke and lose focus
            key={index}
            className="grid grid-cols-2 gap-2 rounded-md border border-border p-3 text-xs"
          >
            <legend className="px-1 text-faint">Step {index + 1}</legend>
            <label className="flex flex-col gap-1">
              Id
              <Input
                aria-label={`Step ${index + 1} id`}
                value={step.id}
                onChange={(event) => setStep(index, { id: event.target.value.trim() })}
              />
            </label>
            <label className="flex flex-col gap-1">
              Duty
              <Select
                aria-label={`Step ${index + 1} duty`}
                value={step.duty}
                onChange={(event) => setStep(index, { duty: event.target.value })}
              >
                {!duties.includes(step.duty) && <option value={step.duty}>{step.duty}</option>}
                {duties.map((duty) => (
                  <option key={duty} value={duty}>
                    {duty}
                  </option>
                ))}
              </Select>
            </label>
            <label className="flex flex-col gap-1">
              Task kind
              <Select
                aria-label={`Step ${index + 1} kind`}
                value={step.kind}
                onChange={(event) => setStep(index, { kind: event.target.value })}
              >
                {KINDS.map((kind) => (
                  <option key={kind} value={kind}>
                    {kind}
                  </option>
                ))}
              </Select>
            </label>
            <label className="flex flex-col gap-1">
              Before it starts
              <Select
                aria-label={`Step ${index + 1} gate`}
                value={step.gate ?? "auto"}
                onChange={(event) =>
                  setStep(index, { gate: event.target.value as "auto" | "approval" })
                }
              >
                <option value="auto">starts at once</option>
                <option value="approval">a person approves</option>
              </Select>
            </label>
            <label className="col-span-2 flex flex-col gap-1">
              Task title ({"{title}"} is the root task's)
              <Input
                aria-label={`Step ${index + 1} title`}
                value={step.title ?? ""}
                onChange={(event) =>
                  setStep(index, {
                    title: event.target.value === "" ? undefined : event.target.value,
                  })
                }
              />
            </label>
            <label className="flex flex-col gap-1">
              When it fails
              <Select
                aria-label={`Step ${index + 1} on failure`}
                value={failure.action}
                onChange={(event) =>
                  setStep(index, {
                    on_failure: failureFor(event.target.value as FailureAction["action"], earlier),
                  })
                }
              >
                <option value="stop">stop, for a person to decide</option>
                <option value="retry">try again</option>
                <option value="back" disabled={earlier.length === 0}>
                  go back to an earlier step
                </option>
              </Select>
            </label>
            {failure.action === "retry" && (
              <label className="flex flex-col gap-1">
                Tries in all (2 to 5)
                <Input
                  type="number"
                  min={2}
                  max={5}
                  aria-label={`Step ${index + 1} tries`}
                  value={failure.max}
                  onChange={(event) =>
                    setStep(index, {
                      on_failure: { action: "retry", max: Number(event.target.value) },
                    })
                  }
                />
              </label>
            )}
            {failure.action === "back" && (
              <label className="flex flex-col gap-1">
                Back to
                <Select
                  aria-label={`Step ${index + 1} back to`}
                  value={failure.to}
                  onChange={(event) =>
                    setStep(index, { on_failure: { action: "back", to: event.target.value } })
                  }
                >
                  {earlier.map((other) => (
                    <option key={other.id} value={other.id}>
                      {other.id}
                    </option>
                  ))}
                </Select>
              </label>
            )}
            <div className="col-span-2 flex gap-1.5">
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Move step ${index + 1} up`}
                disabled={index === 0}
                onClick={() => setSteps(moveStep(flow.steps, index, -1))}
              >
                <ArrowUp className="size-4" aria-hidden />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Move step ${index + 1} down`}
                disabled={index === flow.steps.length - 1}
                onClick={() => setSteps(moveStep(flow.steps, index, 1))}
              >
                <ArrowDown className="size-4" aria-hidden />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Remove step ${index + 1}`}
                onClick={() => setSteps(flow.steps.filter((_, at) => at !== index))}
              >
                <Trash2 className="size-4" aria-hidden />
              </Button>
            </div>
          </fieldset>
        );
      })}
      <div>
        <Button
          variant="outline"
          onClick={() =>
            setSteps([
              ...flow.steps,
              { id: freshStepId(flow.steps), duty: DEFAULT_DUTY, kind: "work" },
            ])
          }
        >
          <Plus className="size-4" aria-hidden /> Add a step
        </Button>
      </div>
    </div>
  );
}
