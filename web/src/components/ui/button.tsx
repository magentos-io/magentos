import { cva, type VariantProps } from "class-variance-authority";
import { LoaderCircle } from "lucide-react";
import { Slot } from "radix-ui";
import type * as React from "react";
import { cn } from "@/lib/utils";

/**
 * The console's one button. Every action draws with it, so a button looks,
 * hovers, presses, and waits the same on every screen:
 *
 * - `primary` is the screen's main action, in the one accent color; a card or
 *   a dialog has at most one.
 * - `outline` is any other action, `ghost` a quiet one in a toolbar or a row.
 * - `danger` deletes or revokes; `danger-solid` and `warning-solid` confirm it
 *   in a dialog.
 * - `link` is an action inside a sentence or a cell, drawn as linked text: it
 *   takes the `inline` size, the text's own, unless another is given.
 *
 * Sizes: `sm` (32 px) in rows and dense toolbars, `default` (36 px), `lg`
 * (44 px) for the page's main actions and dialog footers; `icon` and `icon-sm`
 * for a button with only an icon, which then needs an `aria-label`.
 *
 * `loading` keeps the label, adds a spinner, and blocks a second click while
 * the request runs.
 */
const buttonVariants = cva(
  [
    "relative inline-flex shrink-0 cursor-pointer select-none items-center justify-center gap-1.5 whitespace-nowrap border font-semibold no-underline",
    "transition-[background-color,border-color,color,box-shadow,transform] duration-100 ease-out",
    "active:not-disabled:translate-y-px",
    "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background",
    "disabled:cursor-not-allowed disabled:opacity-50 aria-busy:cursor-progress",
    "[&_svg]:pointer-events-none [&_svg]:shrink-0",
  ],
  {
    variants: {
      variant: {
        primary:
          "border-primary bg-primary text-primary-foreground shadow-[0_1px_2px_rgba(20,22,27,0.12)] hover:border-primary-hover hover:bg-primary-hover hover:text-primary-foreground active:not-disabled:bg-primary-active active:not-disabled:shadow-none",
        outline:
          "border-border-strong bg-surface text-foreground hover:border-pressed-border hover:bg-surface-2 hover:text-foreground active:not-disabled:bg-pressed",
        ghost:
          "border-transparent bg-transparent text-soft hover:bg-surface-2 hover:text-foreground active:not-disabled:bg-pressed",
        danger:
          "border-destructive-border bg-surface text-destructive hover:border-destructive hover:bg-destructive/10 hover:text-destructive active:not-disabled:bg-destructive/15",
        "danger-solid":
          "border-destructive bg-destructive text-primary-foreground hover:bg-destructive/90 hover:text-primary-foreground active:not-disabled:bg-destructive/80",
        "warning-solid":
          "border-status-validating bg-status-validating text-primary-foreground hover:bg-status-validating/90 hover:text-primary-foreground active:not-disabled:bg-status-validating/80",
        link: "justify-start border-transparent bg-transparent text-left [font-family:inherit] font-normal whitespace-normal text-link underline-offset-2 hover:underline active:not-disabled:translate-y-0",
      },
      size: {
        sm: "h-8 rounded-lg px-3 text-xs [&_svg]:size-3.5",
        default: "h-9 rounded-[10px] px-3.5 text-[13px] [&_svg]:size-4",
        lg: "h-11 rounded-[10px] px-4 text-[13px] [&_svg]:size-4",
        icon: "size-9 rounded-[10px] p-0 [&_svg]:size-4",
        "icon-sm": "size-8 rounded-lg p-0 [&_svg]:size-3.5",
        inline: "h-auto rounded-sm border-0 p-0 text-[length:inherit] [&_svg]:size-[1em]",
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
  loading = false,
  disabled,
  children,
  ...props
}: React.ComponentProps<"button"> &
  VariantProps<typeof buttonVariants> & {
    asChild?: boolean;
    /** A request this button started is running: spinner, and no second click. */
    loading?: boolean;
  }) {
  const classes = cn(
    buttonVariants({ variant, size: size ?? (variant === "link" ? "inline" : undefined) }),
    className,
  );
  // A link or another element drawn as a button keeps its own children.
  if (asChild) {
    return (
      <Slot.Root data-slot="button" className={classes} {...props}>
        {children}
      </Slot.Root>
    );
  }
  return (
    <button
      data-slot="button"
      type={props.type ?? "button"}
      className={classes}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      {...props}
    >
      {loading && <LoaderCircle className="animate-spin" aria-hidden />}
      {children}
    </button>
  );
}

export { buttonVariants };
