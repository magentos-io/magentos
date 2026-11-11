import type * as React from "react";
import { cn } from "@/lib/utils";

/** What a screen shows where the API does not serve the data yet. */
export function Planned({
  title,
  children,
  className,
}: {
  title: string;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "flex flex-col gap-1 rounded-lg border border-dashed border-border-strong bg-surface/50 px-3.5 py-3 text-xs leading-[18px] text-muted-foreground",
        className,
      )}
    >
      <span className="text-[11px] font-semibold tracking-[0.06em] text-status-proposed uppercase">
        Planned · {title}
      </span>
      <span>{children}</span>
    </div>
  );
}
