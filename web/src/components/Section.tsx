import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

/** One titled part of the settings page, which the side navigation links to. */
export function Section({
  id,
  title,
  description,
  action,
  danger = false,
  children,
}: {
  id: string;
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  danger?: boolean;
  children: ReactNode;
}) {
  return (
    <section id={id} aria-labelledby={`${id}-title`} className="flex scroll-mt-4 flex-col gap-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <h2
            id={`${id}-title`}
            className={cn("m-0 text-[15px] font-semibold", danger && "text-destructive")}
          >
            {title}
          </h2>
          {description && (
            <p className="m-0 max-w-[720px] text-xs leading-[18px] text-muted-foreground">
              {description}
            </p>
          )}
        </div>
        {action}
      </div>
      {children}
    </section>
  );
}
