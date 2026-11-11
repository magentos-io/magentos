import { cva, type VariantProps } from "class-variance-authority";
import { Slot } from "radix-ui";
import type * as React from "react";
import { cn } from "@/lib/utils";

const buttonVariants = cva(
  "inline-flex shrink-0 cursor-pointer items-center justify-center gap-1.5 whitespace-nowrap rounded-[7px] border font-[inherit] text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        outline: "border-border-strong bg-surface text-foreground hover:bg-surface-2",
        primary:
          "border-primary bg-primary font-semibold text-primary-foreground hover:bg-primary/90",
        ghost: "border-transparent bg-transparent text-muted-foreground hover:bg-surface-2",
        danger: "border-destructive-border bg-surface text-destructive hover:bg-destructive/10",
        "danger-solid":
          "border-destructive bg-destructive font-semibold text-primary-foreground hover:bg-destructive/90",
        "warning-solid":
          "border-status-validating bg-status-validating font-semibold text-primary-foreground hover:bg-status-validating/90",
      },
      size: {
        sm: "h-6 px-2 text-[11px]",
        default: "h-7 px-2.5",
        lg: "h-8 px-3",
        icon: "size-7 p-0",
      },
    },
    defaultVariants: { variant: "outline", size: "default" },
  },
);

export function Button({
  className,
  variant,
  size,
  asChild = false,
  ...props
}: React.ComponentProps<"button"> & VariantProps<typeof buttonVariants> & { asChild?: boolean }) {
  const Component = asChild ? Slot.Root : "button";
  return (
    <Component
      data-slot="button"
      type={asChild ? undefined : (props.type ?? "button")}
      className={cn(buttonVariants({ variant, size }), className)}
      {...props}
    />
  );
}

export { buttonVariants };
