import type * as React from "react";
import { cn } from "@/lib/utils";

export function Input({ className, ...props }: React.ComponentProps<"input">) {
  return (
    <input
      data-slot="input"
      className={cn(
        "h-8 min-w-0 rounded-[7px] border border-input bg-surface px-2.5 text-xs text-foreground placeholder:text-faint aria-invalid:border-destructive-border",
        className,
      )}
      {...props}
    />
  );
}

export function Select({ className, ...props }: React.ComponentProps<"select">) {
  return (
    <select
      data-slot="select"
      className={cn(
        "h-8 rounded-[7px] border border-input bg-surface px-2 text-xs text-foreground",
        className,
      )}
      {...props}
    />
  );
}
