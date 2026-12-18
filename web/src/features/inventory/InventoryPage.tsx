/**
 * The inventory: what agents are given and held to, by kind. Skills,
 * instructions and guardrails each have a list of what exists, a place to
 * create more, and a place to manage what is there. The kind and the tab are in the address, so a
 * link opens the same view.
 */
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Empty } from "@/components/ui/empty";
import { PAGE } from "@/components/ui/layout";
import { Segmented } from "@/components/ui/segmented";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  INVENTORY_KINDS,
  INVENTORY_TABS,
  type InventoryKind,
  type InventorySearch,
  type InventoryTab,
} from "@/domain/inventory";
import {
  GuardrailsCreate,
  GuardrailsList,
  GuardrailsManage,
  useGuardrailTarget,
} from "@/features/inventory/guardrails/GuardrailsPage";
import {
  InstructionCreate,
  InstructionsList,
  InstructionsManage,
  useInstructionsAccess,
} from "@/features/inventory/instructions/InstructionsPage";
import { SkillCreate } from "@/features/inventory/skills/SkillCreate";
import { SkillsList, SkillsManage, useSkillsAccess } from "@/features/inventory/skills/SkillsPage";

const BLURB: Record<InventoryKind, string> = {
  skills:
    "Instructions agents receive when they work. A skill is a draft until you approve the text you read.",
  instructions:
    "Blocks of the system prompt agents always receive. A block of the same name assigned lower replaces the one above, unless the organization locked it.",
  guardrails:
    "Rules the control plane enforces on what agents may do. A lower scope adds rules; it never relaxes one it inherits.",
};

export function InventoryPage() {
  const search: InventorySearch = useSearch({ from: "/inventory" });
  const navigate = useNavigate({ from: "/inventory" });
  const go = (next: Partial<InventorySearch>) =>
    void navigate({ search: (previous) => ({ ...previous, ...next }) });
  const target = useGuardrailTarget();
  const skills = useSkillsAccess();
  const instructions = useInstructionsAccess();
  const open = (id: string) => go({ tab: "manage", id });
  const create = () => go({ tab: "create" });

  return (
    <div className={PAGE}>
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="m-0 font-display text-2xl font-semibold">Inventory</h1>
          <p className="m-0 max-w-[720px] text-xs text-muted-foreground">{BLURB[search.kind]}</p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          {search.kind === "guardrails" && target.picker}
          <Segmented<InventoryKind>
            label="Kind"
            value={search.kind}
            onValueChange={(kind) => go({ kind, tab: "list", id: undefined })}
            options={INVENTORY_KINDS}
          />
        </div>
      </header>
      <Tabs value={search.tab} onValueChange={(tab) => go({ tab: tab as InventoryTab })}>
        <TabsList aria-label="View" className="border-b border-border">
          {INVENTORY_TABS.map((tab) => (
            <TabsTrigger key={tab.value} value={tab.value}>
              {tab.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <div className="pt-4">
          <TabsContent value="list">
            {search.kind === "instructions" ? (
              <InstructionsList onOpen={open} onCreate={create} />
            ) : search.kind === "skills" ? (
              <SkillsList
                onOpen={(id) => go({ tab: "manage", id })}
                onCreate={() => go({ tab: "create" })}
              />
            ) : (
              <GuardrailsList target={target} onOpen={() => go({ tab: "manage" })} />
            )}
          </TabsContent>
          <TabsContent value="create">
            {search.kind === "instructions" ? (
              instructions.blocked ? (
                <Empty>{instructions.blocked}</Empty>
              ) : (
                <InstructionCreate organization={instructions.organization} onOpen={open} />
              )
            ) : search.kind === "skills" ? (
              skills.blocked ? (
                <Empty>{skills.blocked}</Empty>
              ) : (
                <SkillCreate
                  organization={skills.organization}
                  onOpen={(id) => go({ tab: "manage", id })}
                />
              )
            ) : (
              <GuardrailsCreate target={target} onCreated={() => go({ tab: "list" })} />
            )}
          </TabsContent>
          <TabsContent value="manage">
            {search.kind === "instructions" ? (
              <InstructionsManage
                selected={search.id ?? null}
                onSelect={(id) => go({ id: id ?? undefined })}
                onCreate={create}
              />
            ) : search.kind === "skills" ? (
              <SkillsManage
                selected={search.id ?? null}
                onSelect={(id) => go({ id: id ?? undefined })}
                onCreate={() => go({ tab: "create" })}
              />
            ) : (
              <GuardrailsManage target={target} onCreate={() => go({ tab: "create" })} />
            )}
          </TabsContent>
        </div>
      </Tabs>
    </div>
  );
}
