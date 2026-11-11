import { ToggleGroup } from "radix-ui";
import type * as React from "react";
import { cn } from "@/lib/utils";

/** A segmented control: one value of a few, such as a period or a status. */
export function Segmented<T extends string>({
  value,
  onValueChange,
  options,
  label,
  className,
}: {
  value: T;
  onValueChange: (value: T) => void;
  options: readonly { value: T; label: React.ReactNode }[];
  label: string;
  className?: string;
}) {
  return (
    <ToggleGroup.Root
      type="single"
      value={value}
      onValueChange={(next) => {
        if (next) onValueChange(next as T);
      }}
      aria-label={label}
      className={cn(
        "flex flex-wrap overflow-hidden rounded-[7px] border border-border-strong",
        className,
      )}
    >
      {options.map((option) => (
        <ToggleGroup.Item
          key={option.value}
          value={option.value}
          className="inline-flex h-7 cursor-pointer items-center gap-1.5 border-0 bg-transparent px-2.5 font-[inherit] text-xs text-muted-foreground data-[state=on]:bg-surface-2 data-[state=on]:font-semibold data-[state=on]:text-foreground"
        >
          {option.label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  );
}
