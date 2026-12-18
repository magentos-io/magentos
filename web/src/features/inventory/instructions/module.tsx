/**
 * The instructions of the inventory: named blocks of the system prompt that
 * agents always receive, at the head of their prompt (docs/INSTRUCTIONS.md).
 * Like a skill, an instruction is a draft until an operator reads it and
 * approves exactly that text. Its name is the heading of its block, and a
 * block of the same name assigned lower down replaces the one above, unless
 * the organization locked it. The API refuses what the lock forbids, with
 * `INSTRUCTION_LOCKED`, and the tree shows the refusal as it comes.
 */
import { useQueryClient } from "@tanstack/react-query";
import { ScrollText } from "lucide-react";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import {
  keys,
  useInstructionAssignments,
  useInstructionScan,
  useInstructions,
} from "@/api/queries";
import { Button } from "@/components/ui/button";
import { CodeEditor } from "@/components/ui/code-editor";
import { Input } from "@/components/ui/input";
import { instructionProblem, instructionReach } from "@/domain/instructions";
import type { AssignmentSource } from "@/features/inventory/kit/AssignmentTree";
import type { InventoryModule, InventoryView } from "@/features/inventory/kit/module";
import { Failure } from "@/features/inventory/kit/parts";
import {
  type ReviewedTextAdapter,
  ReviewedTextsWorkspace,
} from "@/features/inventory/kit/ReviewedTexts";
import type { InstructionResponse } from "@/gen/InstructionResponse";
import {
  INSTRUCTION_APPROVE,
  INSTRUCTION_ASSIGN,
  INSTRUCTION_DELETE,
  INSTRUCTION_LOCK,
  INSTRUCTION_UNASSIGN,
} from "@/gen/ops";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

/** What may be done with instructions at all, or why not. */
function useInstructionsAccess() {
  const { can, organization } = useWorkspace();
  if (!can(CATALOG_MANAGE)) {
    return { blocked: "Instructions are managed by an administrator." } as const;
  }
  if (!organization) {
    return { blocked: "Instructions belong to an organization. Pick one first." } as const;
  }
  return { blocked: null, organization: organization.id } as const;
}

/** An instruction's assignments, for the tree: from the organization down, with its lock. */
function useAssignments(instruction: InstructionResponse): AssignmentSource {
  const client = useQueryClient();
  const assignments = useInstructionAssignments(instruction.id);
  const [failure, setFailure] = useState<string | null>(null);
  const held = assignments.data?.assignments ?? [];
  const organization = instruction.organization_id;
  return {
    held,
    failure,
    organization: { lockable: true, subject: instruction.name },
    reach: (scope, id, project) =>
      instructionReach(held, { scope, id, organization, ...(project ? { project } : {}) }),
    change: async (scope, id, assign, locked = false) => {
      setFailure(null);
      try {
        await (assign
          ? api.post(
              `/v1/instructions/${instruction.id}/assignments`,
              { scope, scope_id: id, locked },
              newIdempotencyKey(locked ? INSTRUCTION_LOCK.id : INSTRUCTION_ASSIGN.id),
            )
          : api.delete(
              `/v1/instructions/${instruction.id}/assignments/${scope}/${id}`,
              newIdempotencyKey(INSTRUCTION_UNASSIGN.id),
            ));
      } catch (error) {
        setFailure(describeError(error));
      } finally {
        await client.invalidateQueries({ queryKey: keys.instructions(organization) });
        await client.invalidateQueries({ queryKey: keys.instructionAssignments(instruction.id) });
      }
    },
  };
}

/** A new draft: a name, what it is for, and its Markdown. */
function InstructionCreate({
  organization,
  onCreated,
}: {
  organization: string;
  onCreated: (id: string) => void;
}) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [body, setBody] = useState("");
  const [failure, setFailure] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  // One key per intent: a retry after an unknown outcome replays it.
  const [key] = useState(() => newIdempotencyKey("io.magentos.instruction.create"));
  const problem = instructionProblem({ name, body });
  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-3 md:grid-cols-[minmax(0,16rem)_minmax(0,1fr)]">
        <label className="flex flex-col gap-1 text-xs font-medium">
          Name
          <Input
            aria-label="Instruction name"
            placeholder="security"
            className="font-mono"
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
          <span className="font-normal text-muted-foreground">
            The heading of the block, <span className="font-mono">## {name.trim() || "name"}</span>.
            It never changes.
          </span>
        </label>
        <label className="flex flex-col gap-1 text-xs font-medium">
          Description
          <Input
            aria-label="Instruction description"
            placeholder="What it is for, for people"
            value={description}
            onChange={(event) => setDescription(event.target.value)}
          />
        </label>
      </div>
      <CodeEditor
        label="Text of the instruction"
        language="markdown"
        className="min-h-72"
        placeholder="Plain Markdown, no front matter."
        value={body}
        onChange={setBody}
      />
      <Failure>{failure}</Failure>
      <div className="flex flex-wrap items-center gap-3">
        <Button
          variant="primary"
          disabled={problem !== null}
          loading={sending}
          onClick={async () => {
            setFailure(null);
            setSending(true);
            try {
              const created = await api.post<InstructionResponse>(
                `/v1/organizations/${organization}/instructions`,
                { name: name.trim(), description: description.trim(), body },
                key,
              );
              await client.invalidateQueries({ queryKey: keys.instructions(organization) });
              onCreated(created.id);
            } catch (error) {
              setFailure(describeError(error));
            } finally {
              setSending(false);
            }
          }}
        >
          Create draft
        </Button>
        {problem && <span className="text-[11px] text-muted-foreground">{problem}</span>}
      </div>
    </div>
  );
}

const adapter: ReviewedTextAdapter<InstructionResponse> = {
  noun: "instruction",
  plural: "instructions",
  useAccess: useInstructionsAccess,
  useItems: (organization) => {
    const instructions = useInstructions(organization);
    return { items: instructions.data?.instructions, isError: instructions.isError };
  },
  useScan: (id) => {
    const scan = useInstructionScan(id);
    return { findings: scan.data?.findings ?? [], pending: scan.isPending };
  },
  useAssignments,
  title: (instruction) => <span className="font-mono">## {instruction.name}</span>,
  editsDescription: true,
  approvedNote: "agents receive this block at the head of their prompt wherever it is assigned.",
  deleteConsequence:
    "Agents stop receiving it, and its assignments go with it. A block of the same name it replaced comes back.",
  Create: ({ organization, onCreated }) => (
    <InstructionCreate organization={organization} onCreated={onCreated} />
  ),
  save: (instruction, change) =>
    api.put(
      `/v1/instructions/${instruction.id}`,
      change,
      newIdempotencyKey("io.magentos.instruction.update"),
    ),
  approve: (instruction) =>
    api.post(
      `/v1/instructions/${instruction.id}/approve`,
      { content_hash: instruction.content_hash },
      newIdempotencyKey(INSTRUCTION_APPROVE.id),
    ),
  remove: (instruction) =>
    api.delete(`/v1/instructions/${instruction.id}`, newIdempotencyKey(INSTRUCTION_DELETE.id)),
  refresh: async (client, organization, instruction) => {
    await Promise.all([
      client.invalidateQueries({ queryKey: keys.instructions(organization) }),
      client.invalidateQueries({ queryKey: keys.instructionScan(instruction.id) }),
    ]);
  },
};

export const instructionsModule: InventoryModule = {
  kind: "instructions",
  label: "Instructions",
  icon: ScrollText,
  blurb:
    "Blocks of the system prompt agents always receive. A block of the same name assigned lower replaces the one above, unless the organization locked it.",
  Workspace: (view: InventoryView) => <ReviewedTextsWorkspace adapter={adapter} view={view} />,
};
