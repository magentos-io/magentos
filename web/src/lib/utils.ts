import { type ClassValue, clsx } from "clsx";
import { twMerge } from "tailwind-merge";

/** Merges Tailwind classes, later ones winning, as shadcn/ui components expect. */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
