import type { Tone } from "@/domain/status";
import { cn } from "@/lib/utils";

/** The dot every list puts before a task or a change. Each state differs in
 * shape as well as color, so it reads without color too. */
const tones: Record<Tone, string> = {
  ready: "border-2 border-status-ready",
  claimed:
    "border-2 border-status-claimed bg-[linear-gradient(90deg,var(--status-claimed)_50%,transparent_50%)]",
  proposed:
    "border-2 border-status-proposed bg-[radial-gradient(circle,var(--status-proposed)_35%,transparent_40%)]",
  validating: "border-2 border-dashed border-status-validating",
  validated:
    "border-2 border-status-done bg-[radial-gradient(circle,var(--status-done)_35%,transparent_40%)]",
  done: "bg-status-done",
  stale: "border-2 border-status-stale bg-status-stale/20",
  failed: "bg-status-failed",
};

export function StatusDot({
  tone,
  label,
  className,
}: {
  tone: Tone;
  label?: string;
  className?: string;
}) {
  const classes = cn("inline-block size-3 flex-none rounded-full", tones[tone], className);
  return label ? (
    <span role="img" aria-label={label} className={classes} />
  ) : (
    <span aria-hidden className={classes} />
  );
}
