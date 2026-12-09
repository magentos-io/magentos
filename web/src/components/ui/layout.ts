/** The Atelier's page frame, card, and section heading, shared by every screen. */
export const PAGE = "box-border flex flex-col gap-6 px-[clamp(16px,3vw,40px)] pt-3 pb-12";
export const CARD = "rounded-2xl border border-border bg-card";
export const H2 = "m-0 font-display text-lg leading-[1.2] font-semibold";
/** A white button of the design: 44 px, rounded, bordered. */
export const BUTTON =
  "inline-flex min-h-11 cursor-pointer items-center justify-center gap-2 rounded-[10px] border border-border bg-surface px-3.5 font-[inherit] text-[13px] font-semibold text-foreground no-underline hover:bg-surface-2 hover:text-foreground disabled:cursor-not-allowed disabled:opacity-60";
/** A pill of a filter row; `PILL_ON` marks the one chosen. */
export const PILL =
  "inline-flex min-h-9 cursor-pointer items-center rounded-full border border-border bg-surface px-3.5 font-[inherit] text-[13px] text-foreground no-underline hover:bg-surface-2 hover:text-foreground";
export const PILL_ON =
  "inline-flex min-h-9 cursor-pointer items-center rounded-full border border-ink bg-ink px-3.5 font-[inherit] text-[13px] font-semibold text-white no-underline hover:text-white";
