/** The pieces every agent card shares: its phase chip, its four steps, its level. */
import { chipColors, type Phase, type Progress, STEPS } from "@/domain/atelier";
import { cn } from "@/lib/utils";

export function PhaseChip({
  phase,
  label,
  tint,
  soft,
  onScene = false,
  className,
}: {
  phase: Phase;
  label: string;
  tint: string;
  soft: string;
  /** On the agent's coloured scene, where it sits on white. */
  onScene?: boolean;
  className?: string;
}) {
  const [background, color, dot] = chipColors(phase, tint, soft);
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full px-[9px] py-[5px] text-[11px] leading-none font-semibold",
        className,
      )}
      style={{ background: onScene ? "#ffffff" : background, color }}
    >
      <span aria-hidden className="size-[7px] flex-none rounded-full" style={{ background: dot }} />
      {label}
    </span>
  );
}

/** Prepare, Code, Check, Publish: done in the agent's tint, the current one glowing. */
export function StepBar({
  step,
  phase,
  tint,
  named = false,
}: {
  step: number;
  phase: Phase;
  tint: string;
  /** Prints each step's name under its bar. */
  named?: boolean;
}) {
  return (
    <ol
      aria-label={step < 0 ? "No attempt running" : `Step ${Math.min(step + 1, 4)} of 4`}
      className="m-0 grid list-none grid-cols-4 gap-1 p-0 text-[10px] text-muted-foreground"
    >
      {STEPS.map((name, index) => {
        const color =
          index < step || (index === step && step < 4)
            ? index === step && phase === "stuck"
              ? "#d93036"
              : tint
            : "#e3e5ea";
        return (
          <li key={name} className="flex flex-col gap-1">
            <span
              className={cn("h-1.5 rounded-[3px]", index === step && step < 4 && "agent-glow")}
              style={{ background: color }}
            />
            {named && <span>{name}</span>}
          </li>
        );
      })}
    </ol>
  );
}

export function XpBar({ progress, tint }: { progress: Progress; tint: string }) {
  return (
    <div
      className="flex items-center gap-2"
      title={`${progress.integrated} change${progress.integrated === 1 ? "" : "s"} integrated · a level every 3`}
    >
      <span className="text-[11px] whitespace-nowrap text-muted-foreground">XP</span>
      <div className="h-[5px] flex-1 rounded-[3px] bg-row">
        <div
          className="h-[5px] rounded-[3px]"
          style={{ width: `${progress.percent}%`, background: tint }}
        />
      </div>
    </div>
  );
}
