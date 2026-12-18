/**
 * The inventory: what agents are given and held to, by kind. The address says
 * which kind is shown, which item is open (or `new` while one is written), and
 * which panel of it, so a link opens the same view.
 */

export const INVENTORY_KINDS = [
  { value: "skills", label: "Skills" },
  { value: "instructions", label: "Instructions" },
  { value: "guardrails", label: "Guardrails" },
] as const;
export type InventoryKind = (typeof INVENTORY_KINDS)[number]["value"];

/** The `id` of the address while a new item is being written. */
export const NEW_ITEM = "new";

export type InventorySearch = { kind: InventoryKind; id?: string; panel?: string };

/**
 * The search of the inventory's address, with a value for what is missing or
 * unknown. Links from before the inventory had one view per kind still work:
 * `tab=create` opens a new item, the other tabs the kind.
 */
export function inventorySearch(search: Record<string, unknown>): InventorySearch {
  const kind = INVENTORY_KINDS.find((candidate) => candidate.value === search.kind)?.value;
  const text = (value: unknown) => (typeof value === "string" && value !== "" ? value : undefined);
  const id = text(search.id) ?? (search.tab === "create" ? NEW_ITEM : undefined);
  const panel = text(search.panel);
  return { kind: kind ?? "skills", ...(id ? { id } : {}), ...(panel ? { panel } : {}) };
}

/** A filter of the collection by status, with how many each keeps. */
export const STATUS_FILTERS = [
  { value: "all", label: "All" },
  { value: "draft", label: "Drafts" },
  { value: "approved", label: "Approved" },
] as const;
export type StatusFilter = (typeof STATUS_FILTERS)[number]["value"];

/** Whether an item shows for a search text (its name or description) and a status filter. */
export function matches(
  item: { name: string; description?: string | null; status?: string },
  query: string,
  filter: StatusFilter,
): boolean {
  if (filter !== "all" && item.status !== filter) return false;
  const needle = query.trim().toLowerCase();
  return (
    needle === "" ||
    item.name.toLowerCase().includes(needle) ||
    (item.description ?? "").toLowerCase().includes(needle)
  );
}

/** Where an item stands on its way to agents, as the lifecycle strip shows it. */
export type Stage = "draft" | "approved" | "delivered";

/**
 * The stage of a reviewed text: a draft reaches no one, an approved text
 * reaches no one until it is assigned somewhere.
 */
export function stageOf(item: { status: "draft" | "approved" }, assignments: number): Stage {
  if (item.status === "draft") return "draft";
  return assignments > 0 ? "delivered" : "approved";
}

/** Lines of a text to shade from a scan: a block wins over a warning on the same line. */
export function scanMarks(
  findings: readonly { line: number | null; severity: string }[],
): Record<number, "warn" | "block"> {
  const marks: Record<number, "warn" | "block"> = {};
  for (const finding of findings) {
    if (finding.line) {
      marks[finding.line] =
        finding.severity === "block" ? "block" : (marks[finding.line] ?? "warn");
    }
  }
  return marks;
}
