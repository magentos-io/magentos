/**
 * The inventory: what agents are given and held to, by kind. Each kind is a
 * module (`modules.ts`) with one workspace: the overview of what exists, the
 * item open beside the list, and a new item written in the same place. The
 * kind, the item, and its panel are in the address, so a link opens the same
 * view.
 */
import { useNavigate, useSearch } from "@tanstack/react-router";
import { PAGE } from "@/components/ui/layout";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { INVENTORY_KINDS, type InventoryKind, type InventorySearch } from "@/domain/inventory";
import type { InventoryView } from "./kit/module";
import { INVENTORY_MODULES } from "./modules";

export function InventoryPage() {
  const search: InventorySearch = useSearch({ from: "/inventory" });
  const navigate = useNavigate({ from: "/inventory" });
  const shown = INVENTORY_MODULES[search.kind];

  const view: InventoryView = {
    selected: search.id ?? null,
    panel: search.panel,
    open: (id, panel, options) =>
      void navigate({
        search: { kind: search.kind, ...(id ? { id } : {}), ...(panel ? { panel } : {}) },
        replace: options?.replace,
      }),
    showPanel: (panel) =>
      void navigate({ search: (previous) => ({ ...previous, panel }), replace: true }),
  };

  return (
    <div className={PAGE}>
      <header className="flex flex-col gap-3">
        <div className="flex flex-col gap-1">
          <h1 className="m-0 font-display text-2xl font-semibold">Inventory</h1>
          <p className="m-0 max-w-[720px] text-xs text-muted-foreground">{shown.blurb}</p>
        </div>
        <Tabs
          value={search.kind}
          onValueChange={(kind) => void navigate({ search: { kind: kind as InventoryKind } })}
        >
          <TabsList aria-label="Kind" className="border-b border-border">
            {INVENTORY_KINDS.map(({ value }) => {
              const { icon: Icon, label } = INVENTORY_MODULES[value];
              return (
                <TabsTrigger key={value} value={value}>
                  <Icon className="size-4" aria-hidden />
                  {label}
                </TabsTrigger>
              );
            })}
          </TabsList>
        </Tabs>
      </header>
      <shown.Workspace key={search.kind} {...view} />
    </div>
  );
}
