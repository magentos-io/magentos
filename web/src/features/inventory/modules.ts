/**
 * Every kind of the inventory, in the order the page offers them. A kind added
 * to `INVENTORY_KINDS` fails to type-check until its module is listed here.
 */
import type { InventoryKind } from "@/domain/inventory";
import { guardrailsModule } from "./guardrails/module";
import { instructionsModule } from "./instructions/module";
import type { InventoryModule } from "./kit/module";
import { skillsModule } from "./skills/module";

export const INVENTORY_MODULES: Record<InventoryKind, InventoryModule> = {
  skills: skillsModule,
  instructions: instructionsModule,
  guardrails: guardrailsModule,
};
