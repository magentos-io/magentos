import type * as React from "react";
import { cn } from "@/lib/utils";

/** A keyboard key, as the screens show their shortcuts. */
export function Kbd({ className, ...props }: React.ComponentProps<"kbd">) {
  return (
    <kbd
      className={cn(
        "rounded-[4px] border border-b-2 border-border-strong bg-surface px-[5px] font-mono text-[11px] leading-4 font-normal text-muted-foreground",
        className,
      )}
      {...props}
    />
  );
}
