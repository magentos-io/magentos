/**
 * What a kind of the inventory hands the page: its name, its icon, a line on
 * what it is, and the workspace that shows it. The page knows nothing else of
 * a kind, so a new kind is a new module and one entry in `modules.ts`.
 */
import type { LucideIcon } from "lucide-react";
import type { ComponentType } from "react";
import type { InventoryKind } from "@/domain/inventory";

/** The part of the address a workspace reads and moves, so a link opens the same view. */
export type InventoryView = {
  /** The item open, `NEW_ITEM` while one is written, or `null` for the overview. */
  selected: string | null;
  /** The panel of the open item, when the address names one. */
  panel: string | undefined;
  /**
   * Opens an item (or the overview with `null`), on its first panel unless one
   * is given; `replace` keeps the history as it is, for a rename as it is typed.
   */
  open: (id: string | null, panel?: string, options?: { replace?: boolean }) => void;
  /** Shows another panel of the open item. */
  showPanel: (panel: string) => void;
};

export type InventoryModule = {
  kind: InventoryKind;
  label: string;
  icon: LucideIcon;
  /** What the kind is, in one or two sentences, under the page's title. */
  blurb: string;
  Workspace: ComponentType<InventoryView>;
};
