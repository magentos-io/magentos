/**
 * The pieces features offer to one another's pages, by slot. The only file
 * that names both sides, so a feature never imports another. A slot is named
 * by the page that hosts it (`<Slot name="atelier.aside" />`); the widget's
 * component loads with the slot, not with the console.
 */
import { type ComponentType, lazy } from "react";
import type { SlotWidget } from "@/components/slots";
import type { WidgetManifest } from "@/domain/workspace-map";

export const WIDGETS: (WidgetManifest & { component: ComponentType })[] = [
  {
    id: "insights.alerts",
    slot: "atelier.aside",
    needs: (access) => access.readsCatalog,
    component: lazy(() =>
      import("@/features/insights/AlertsSummary").then((m) => ({ default: m.AlertsSummary })),
    ),
  },
];

export type { SlotWidget };
