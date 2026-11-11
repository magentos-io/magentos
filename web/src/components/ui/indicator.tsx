import type * as React from "react";
import { cn } from "@/lib/utils";

/** A colored dot with a word, for legends and connection states. */
export function Indicator({
  color,
  children,
  className,
}: {
  color: string;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <span className={cn("flex items-center gap-1.5 text-xs text-muted-foreground", className)}>
      <span className="size-[7px] rounded-full" style={{ background: color }} />
      {children}
    </span>
  );
}
