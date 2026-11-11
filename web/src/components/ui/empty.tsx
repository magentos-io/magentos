import type * as React from "react";
import { cn } from "@/lib/utils";

/** An empty list, or a load that failed. */
export function Empty({ children, className }: { children: React.ReactNode; className?: string }) {
  return (
    <div className={cn("px-3.5 py-6 text-center text-xs text-muted-foreground", className)}>
      {children}
    </div>
  );
}
