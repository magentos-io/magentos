/**
 * Where a reviewed text stands on its way to agents, as three steps: written,
 * approved, assigned. The strip says in words what is missing and offers the
 * one action that moves it on, so the next step is never a guess.
 */
import { Check } from "lucide-react";
import type { ReactNode } from "react";
import type { Stage } from "@/domain/inventory";
import { cn } from "@/lib/utils";

type StepState = "done" | "current" | "todo";

/** How many steps a stage has behind it: a draft is written, a delivered text is everywhere. */
const DONE: Record<Stage, number> = { draft: 1, approved: 2, delivered: 3 };

function stateOf(step: number, stage: Stage): StepState {
  if (step < DONE[stage]) return "done";
  return step === DONE[stage] ? "current" : "todo";
}

export function Lifecycle({
  stage,
  steps,
  caption,
  action,
}: {
  stage: Stage;
  /** The three steps' words: what each says once reached, such as `Version 3` or `2 places`. */
  steps: readonly [ReactNode, ReactNode, ReactNode];
  /** What the stage means for agents, and what is missing. */
  caption: ReactNode;
  /** The action that moves the text on, when there is one. */
  action?: ReactNode;
}) {
  const labels = ["Written", "Approved", "Assigned"];
  return (
    <section
      aria-label="Lifecycle"
      className="flex flex-col gap-3 rounded-xl border border-border bg-surface px-4 py-3"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <ol className="m-0 flex list-none flex-wrap items-center gap-1 p-0">
          {labels.map((label, index) => {
            const state = stateOf(index, stage);
            return (
              <li key={label} className="flex items-center gap-1">
                {index > 0 && (
                  <span
                    aria-hidden
                    className={cn(
                      "mx-1 h-px w-6",
                      state === "todo" ? "bg-border-strong" : "bg-status-done",
                    )}
                  />
                )}
                <span
                  aria-current={state === "current" ? "step" : undefined}
                  className="flex items-center gap-2 text-xs"
                >
                  <span
                    aria-hidden
                    className={cn(
                      "flex size-5 flex-none items-center justify-center rounded-full border text-[10px] font-semibold",
                      state === "done" && "border-status-done bg-status-done text-white",
                      state === "current" && "border-foreground text-foreground",
                      state === "todo" && "border-border-strong text-muted-foreground",
                    )}
                  >
                    {state === "done" ? <Check className="size-3" strokeWidth={3} /> : index + 1}
                  </span>
                  <span className="flex flex-col leading-tight">
                    <span
                      className={cn(
                        "font-semibold",
                        state === "todo" ? "text-muted-foreground" : "text-foreground",
                      )}
                    >
                      {label}
                    </span>
                    <span className="text-[11px] text-muted-foreground">{steps[index]}</span>
                  </span>
                </span>
              </li>
            );
          })}
        </ol>
        {action}
      </div>
      <p className="m-0 text-xs text-muted-foreground">{caption}</p>
    </section>
  );
}
