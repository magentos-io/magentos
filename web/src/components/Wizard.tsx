import { Check } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

export type WizardStep = { label: string; hint?: string };

/**
 * The frame of a wizard: its steps across the top, the current step's body,
 * and Back / Next. What a step holds and whether it may go on are the caller's.
 */
export function Wizard({
  steps,
  step,
  onStep,
  canNext,
  nextLabel = "Next",
  onNext,
  last,
  busy = false,
  children,
}: {
  steps: readonly WizardStep[];
  step: number;
  /** Goes back to an earlier step. */
  onStep: (step: number) => void;
  canNext: boolean;
  nextLabel?: string;
  /** What the primary button does; by default, the next step. */
  onNext?: () => void;
  /** Whether this step finishes the wizard, so the button is not "Next". */
  last?: boolean;
  busy?: boolean;
  children: ReactNode;
}) {
  const final = last ?? step === steps.length - 1;
  return (
    <div className="flex flex-col gap-4">
      <ol aria-label="Steps" className="m-0 flex list-none flex-wrap gap-2 p-0 text-xs">
        {steps.map((meta, index) => (
          <li
            key={meta.label}
            aria-current={index === step ? "step" : undefined}
            className={cn(
              "flex items-center gap-1.5 rounded-full border border-border px-2.5 py-1",
              index === step && "border-ink font-semibold",
              index > step && "text-muted-foreground",
            )}
          >
            {index < step ? (
              <Check className="size-3" aria-hidden />
            ) : (
              <span aria-hidden>{index + 1}</span>
            )}
            {meta.label}
          </li>
        ))}
      </ol>
      <div className="flex min-h-40 flex-col gap-3">{children}</div>
      <div className="flex justify-between gap-2">
        <Button disabled={step === 0 || busy} onClick={() => onStep(step - 1)}>
          Back
        </Button>
        <Button
          variant="primary"
          disabled={!canNext || busy}
          onClick={onNext ?? (() => onStep(step + 1))}
        >
          {final ? nextLabel : "Next"}
        </Button>
      </div>
    </div>
  );
}
