import type * as React from "react";
import { cn } from "@/lib/utils";

/** A key and its value in a property list. */
export function Prop({
  label,
  children,
  mono,
  className,
  title,
}: {
  label: string;
  children: React.ReactNode;
  mono?: boolean;
  className?: string;
  title?: string;
}) {
  return (
    <div className="grid min-h-7 grid-cols-[104px_1fr] items-center gap-2 text-xs">
      <span className="text-muted-foreground">{label}</span>
      <span
        title={title}
        className={cn("truncate text-foreground", mono && "font-mono", className)}
      >
        {children}
      </span>
    </div>
  );
}
