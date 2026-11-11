import type * as React from "react";
import { cn } from "@/lib/utils";

/** A pill such as `area=api`. */
export function Tag({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      className={cn(
        "rounded-full border border-border-strong px-[7px] text-[11px] leading-[18px] whitespace-nowrap text-soft",
        className,
      )}
      {...props}
    />
  );
}
