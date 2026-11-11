/**
 * Chart parts in the shadcn/ui manner: Recharts underneath, styled with the
 * console's tokens. Series colors are the --chart-* tokens.
 */
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export const axis = {
  stroke: "#3f3f46",
  tick: { fill: "#8b8b94", fontSize: 11, fontFamily: "JetBrains Mono Variable, monospace" },
  tickLine: false,
} as const;

export const grid = { stroke: "#232327", vertical: false } as const;

type Payload = {
  name?: string;
  value?: number | string;
  color?: string;
  dataKey?: string | number;
};

/** Tooltip body: the bucket, then one line per series. */
export function ChartTooltipContent({
  active,
  payload,
  label,
  labelFormatter,
}: {
  active?: boolean;
  payload?: readonly Payload[];
  label?: ReactNode;
  labelFormatter?: (label: ReactNode) => ReactNode;
}) {
  if (!active || !payload?.length) return null;
  return (
    <div className="flex min-w-[150px] flex-col gap-1 rounded-lg border border-border-strong bg-surface-2 px-2.5 py-2 text-xs">
      <span className="text-muted-foreground">
        {labelFormatter ? labelFormatter(label) : label}
      </span>
      {payload.map((item) => (
        <span key={String(item.dataKey)} className="flex items-center gap-1.5">
          <span className="size-2 rounded-full" style={{ background: item.color }} />
          {item.name}
          <b className="ml-auto">{item.value}</b>
        </span>
      ))}
    </div>
  );
}

export function Legend({
  items,
  shape = "line",
}: {
  items: { label: string; color: string }[];
  shape?: "line" | "square";
}) {
  return (
    <>
      {items.map((item) => (
        <span key={item.label} className="flex items-center gap-1.5 text-xs text-soft">
          <span
            className={cn(shape === "line" ? "h-0.5 w-3" : "size-2.5 rounded-[2px]")}
            style={{ background: item.color }}
          />
          {item.label}
        </span>
      ))}
    </>
  );
}

/** A small trend line for a stat tile. */
export function Sparkline({
  values,
  color = "var(--chart-1)",
}: {
  values: number[];
  color?: string;
}) {
  if (values.length < 2) return <span className="h-7 min-w-0 flex-1" />;
  const max = Math.max(1, ...values);
  const points = values
    .map((value, index) => `${(index * 100) / (values.length - 1)},${24 - (value / max) * 20}`)
    .join(" ");
  return (
    <svg viewBox="0 0 100 28" preserveAspectRatio="none" className="h-7 min-w-0 flex-1" aria-hidden>
      <polyline
        points={points}
        fill="none"
        stroke={color}
        strokeWidth="2"
        vectorEffect="non-scaling-stroke"
        strokeLinejoin="round"
        strokeLinecap="round"
      />
    </svg>
  );
}
