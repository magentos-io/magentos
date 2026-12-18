/** The inventory: what the console keeps of skills, instructions and guardrails, by kind and by tab. */

export const INVENTORY_KINDS = [
  { value: "skills", label: "Skills" },
  { value: "instructions", label: "Instructions" },
  { value: "guardrails", label: "Guardrails" },
] as const;
export type InventoryKind = (typeof INVENTORY_KINDS)[number]["value"];

export const INVENTORY_TABS = [
  { value: "list", label: "List" },
  { value: "create", label: "Create" },
  { value: "manage", label: "Manage" },
] as const;
export type InventoryTab = (typeof INVENTORY_TABS)[number]["value"];

export type InventorySearch = { kind: InventoryKind; tab: InventoryTab; id?: string };

/** The search of the inventory's address, with a value for what is missing or unknown. */
export function inventorySearch(search: Record<string, unknown>): InventorySearch {
  const kind = INVENTORY_KINDS.find((candidate) => candidate.value === search.kind)?.value;
  const tab = INVENTORY_TABS.find((candidate) => candidate.value === search.tab)?.value;
  const id = typeof search.id === "string" && search.id !== "" ? search.id : undefined;
  return { kind: kind ?? "skills", tab: tab ?? "list", ...(id ? { id } : {}) };
}
