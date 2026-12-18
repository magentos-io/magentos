/**
 * The instructions of the inventory: named blocks of the system prompt that
 * agents always receive, at the head of their prompt (docs/INSTRUCTIONS.md).
 * Like a skill, an instruction is a draft until an operator reads it and
 * approves exactly that text. Its name is the heading of its block, and a
 * block of the same name assigned lower down replaces the one above, unless
 * the organization locked it.
 */
import { useQueryClient } from "@tanstack/react-query";
import { Search } from "lucide-react";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useInstructionScan, useInstructions } from "@/api/queries";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { CodeEditor } from "@/components/ui/code-editor";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
  DialogFooter,
} from "@/components/ui/dialog";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { CARD, PILL, PILL_ON } from "@/components/ui/layout";
import { Tag } from "@/components/ui/tag";
import { instructionProblem } from "@/domain/instructions";
import { blocksApproval, SKILL_FILTERS, type SkillFilter, skillMatches } from "@/domain/skills";
import type { InstructionResponse } from "@/gen/InstructionResponse";
import { INSTRUCTION_APPROVE, INSTRUCTION_DELETE } from "@/gen/ops";
import { cn } from "@/lib/utils";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { InstructionAssignmentTree } from "./InstructionAssignmentTree";

/** What may be done with instructions at all, or why not. */
export function useInstructionsAccess() {
  const { can, organization } = useWorkspace();
  if (!can(CATALOG_MANAGE)) {
    return { blocked: "Instructions are managed by an administrator." } as const;
  }
  if (!organization) {
    return { blocked: "Instructions belong to an organization. Pick one first." } as const;
  }
  return { blocked: null, organization: organization.id } as const;
}

/** A failure in words; a lock says where it comes from. */
function StatusTag({ status }: { status: InstructionResponse["status"] }) {
  return (
    <Tag
      className={cn(
        status === "approved"
          ? "border-status-done text-status-done"
          : "border-status-validating text-status-validating",
      )}
    >
      {status === "approved" ? "Approved" : "Draft"}
    </Tag>
  );
}

function Filters({
  query,
  onQuery,
  filter,
  onFilter,
  instructions,
}: {
  query: string;
  onQuery: (query: string) => void;
  filter: SkillFilter;
  onFilter: (filter: SkillFilter) => void;
  instructions: readonly InstructionResponse[];
}) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <div className="relative">
        <Search
          className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
          aria-hidden
        />
        <Input
          aria-label="Search instructions"
          placeholder="Search instructions"
          className="h-9 w-56 pl-8"
          value={query}
          onChange={(event) => onQuery(event.target.value)}
        />
      </div>
      {SKILL_FILTERS.map((option) => {
        const count = instructions.filter((item) => skillMatches(item, "", option.value)).length;
        return (
          <button
            key={option.value}
            type="button"
            aria-pressed={filter === option.value}
            className={filter === option.value ? PILL_ON : PILL}
            onClick={() => onFilter(option.value)}
          >
            {option.label} · {count}
          </button>
        );
      })}
    </div>
  );
}

/** The inventory of instructions: cards with what each is for and its status. */
export function InstructionsList({
  onOpen,
  onCreate,
}: {
  onOpen: (id: string) => void;
  onCreate: () => void;
}) {
  const access = useInstructionsAccess();
  const instructions = useInstructions(access.blocked === null ? access.organization : null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<SkillFilter>("all");
  if (access.blocked) return <Empty>{access.blocked}</Empty>;
  const list = instructions.data?.instructions ?? [];
  const shown = list.filter((item) => skillMatches(item, query, filter));
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Filters
          query={query}
          onQuery={setQuery}
          filter={filter}
          onFilter={setFilter}
          instructions={list}
        />
        <Button variant="primary" onClick={onCreate}>
          New instruction
        </Button>
      </div>
      {instructions.isError && <Empty>The instructions could not be read.</Empty>}
      {instructions.data && list.length === 0 && (
        <Empty>No instructions yet. Write the first block every agent should receive.</Empty>
      )}
      {list.length > 0 && shown.length === 0 && <Empty>No instruction matches.</Empty>}
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {shown.map((item) => (
          <button
            key={item.id}
            type="button"
            onClick={() => onOpen(item.id)}
            className={`${CARD} flex cursor-pointer flex-col gap-2 p-3.5 text-left font-[inherit] text-foreground hover:border-border-strong`}
          >
            <span className="flex items-start justify-between gap-2">
              <span className="font-mono text-[14px] font-semibold">## {item.name}</span>
              <StatusTag status={item.status} />
            </span>
            <span className="line-clamp-2 min-h-8 text-xs text-muted-foreground">
              {item.description || "No description."}
            </span>
            <span className="text-[11px] text-muted-foreground">
              v{item.version} · updated {new Date(item.updated_at).toLocaleDateString()}
            </span>
          </button>
        ))}
      </div>
    </div>
  );
}

/** A new draft: a name, what it is for, and its Markdown. */
export function InstructionCreate({
  organization,
  onOpen,
}: {
  organization: string;
  onOpen: (id: string) => void;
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
    <div className="flex max-w-[860px] flex-col gap-4">
      <p className="m-0 text-xs text-muted-foreground">
        The name is the heading of the block (<span className="font-mono">## name</span>) and never
        changes. Plain Markdown, no front matter. Agents receive it once you approve it and assign
        it.
      </p>
      <label className="flex flex-col gap-1 text-xs">
        Name
        <Input
          aria-label="Instruction name"
          placeholder="security"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </label>
      <label className="flex flex-col gap-1 text-xs">
        Description
        <Input
          aria-label="Instruction description"
          placeholder="What it is for, for people"
          value={description}
          onChange={(event) => setDescription(event.target.value)}
        />
      </label>
      <CodeEditor
        label="Text of the instruction"
        language="markdown"
        className="min-h-60"
        value={body}
        onChange={setBody}
      />
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
      <div className="flex items-center gap-3">
        <Button
          variant="primary"
          disabled={problem !== null || sending}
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
              onOpen(created.id);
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

/** Reads, approves, edits, assigns and deletes instructions: a list beside the one open. */
export function InstructionsManage({
  selected,
  onSelect,
  onCreate,
}: {
  selected: string | null;
  onSelect: (id: string | null) => void;
  onCreate: () => void;
}) {
  const access = useInstructionsAccess();
  const instructions = useInstructions(access.blocked === null ? access.organization : null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<SkillFilter>("all");
  if (access.blocked) return <Empty>{access.blocked}</Empty>;
  const list = instructions.data?.instructions ?? [];
  const shown = list.filter((item) => skillMatches(item, query, filter));
  const current = list.find((item) => item.id === selected) ?? null;
  return (
    <div className="grid gap-5 lg:grid-cols-[17rem_1fr]">
      <aside aria-label="Instructions" className="flex flex-col gap-2">
        <Filters
          query={query}
          onQuery={setQuery}
          filter={filter}
          onFilter={setFilter}
          instructions={list}
        />
        {instructions.isError && <Empty>The instructions could not be read.</Empty>}
        {instructions.data && list.length === 0 && <Empty>No instructions yet.</Empty>}
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {shown.map((item) => (
            <li key={item.id}>
              <button
                type="button"
                aria-pressed={item.id === selected}
                onClick={() => onSelect(item.id)}
                className={cn(
                  "flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg border border-transparent bg-transparent px-2.5 py-2 text-left font-[inherit] text-foreground hover:bg-surface-2",
                  item.id === selected && "border-border-strong bg-surface-2",
                )}
              >
                <span className="flex min-w-0 flex-col">
                  <span className="truncate text-[13px] font-semibold">{item.name}</span>
                  {item.description && (
                    <span className="truncate text-[11px] text-muted-foreground">
                      {item.description}
                    </span>
                  )}
                </span>
                <StatusTag status={item.status} />
              </button>
            </li>
          ))}
        </ul>
        <Button onClick={onCreate}>Add an instruction</Button>
      </aside>
      <div className="flex min-w-0 flex-col gap-4">
        {current ? (
          <Detail
            key={`${current.id}:${current.version}`}
            instruction={current}
            organization={access.organization}
            onGone={() => onSelect(null)}
          />
        ) : (
          <Empty>Pick an instruction on the left, or add one.</Empty>
        )}
      </div>
    </div>
  );
}

function Detail({
  instruction,
  organization,
  onGone,
}: {
  instruction: InstructionResponse;
  organization: string;
  onGone: () => void;
}) {
  const client = useQueryClient();
  const scan = useInstructionScan(instruction.id);
  const [text, setText] = useState(instruction.body);
  const [description, setDescription] = useState(instruction.description);
  const [failure, setFailure] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const findings = scan.data?.findings ?? [];
  const blocked = blocksApproval(findings);
  const changed = text !== instruction.body || description !== instruction.description;
  const approved = instruction.status === "approved";
  const marks: Record<number, "warn" | "block"> = {};
  for (const finding of findings) {
    if (finding.line) {
      marks[finding.line] =
        finding.severity === "block" ? "block" : (marks[finding.line] ?? "warn");
    }
  }
  const whyNot = approved
    ? null
    : changed
      ? "Save your edit first: you approve the text that is saved."
      : blocked
        ? "The scan found something that blocks approval."
        : null;

  async function run(call: () => Promise<unknown>) {
    setFailure(null);
    try {
      await call();
      await client.invalidateQueries({ queryKey: keys.instructions(organization) });
    } catch (error) {
      setFailure(describeError(error));
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <div className="flex items-center gap-2">
            <h2 className="m-0 font-mono text-lg font-semibold">## {instruction.name}</h2>
            <StatusTag status={instruction.status} />
          </div>
          <p className="m-0 text-xs text-muted-foreground">
            Version {instruction.version} · always at the head of the prompt where it is assigned
          </p>
        </div>
        <div className="flex gap-2">
          <Button
            variant="primary"
            disabled={approved || blocked || changed}
            onClick={() =>
              run(() =>
                api.post(
                  `/v1/instructions/${instruction.id}/approve`,
                  { content_hash: instruction.content_hash },
                  newIdempotencyKey(INSTRUCTION_APPROVE.id),
                ),
              )
            }
          >
            Approve this text
          </Button>
          <Button variant="danger" onClick={() => setConfirming(true)}>
            Delete
          </Button>
        </div>
      </header>
      {approved ? (
        <p className="m-0 rounded-lg bg-surface-2 px-3 py-2 text-xs">
          Approved: agents receive this block wherever it is assigned. Editing the text makes a new
          draft, which no agent receives until it is approved again.
        </p>
      ) : (
        <p className="m-0 rounded-lg bg-surface-2 px-3 py-2 text-xs">
          Draft: no agent receives it yet, even when assigned.
          {whyNot ? ` ${whyNot}` : " Read the text and the scan, then approve."}
        </p>
      )}
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
      <Section id="instruction-text" title="Text">
        <label className="flex flex-col gap-1 text-xs">
          Description
          <Input
            aria-label="Description of the instruction"
            value={description}
            onChange={(event) => setDescription(event.target.value)}
          />
        </label>
        <CodeEditor
          label="Text of the instruction"
          language="markdown"
          className="min-h-60"
          value={text}
          onChange={setText}
          marks={marks}
        />
        <div className="flex items-center gap-2">
          <Button
            disabled={!changed}
            onClick={() =>
              run(() =>
                api.put(
                  `/v1/instructions/${instruction.id}`,
                  { description, body: text },
                  newIdempotencyKey("io.magentos.instruction.update"),
                ),
              )
            }
          >
            {text !== instruction.body ? "Save as a new version" : "Save"}
          </Button>
          {changed && (
            <Button
              variant="ghost"
              onClick={() => {
                setText(instruction.body);
                setDescription(instruction.description);
              }}
            >
              Discard
            </Button>
          )}
        </div>
      </Section>
      <section className="flex flex-col gap-1.5" aria-label="Scan">
        <h3 className="m-0 text-[13px] font-semibold">
          Scan{" "}
          <span className="font-normal text-muted-foreground">
            {findings.length === 0
              ? "· nothing found"
              : `· ${findings.length} finding(s), shaded in the text`}
          </span>
        </h3>
        {findings.map((finding) => (
          <p
            key={`${finding.line}:${finding.message}`}
            className={`m-0 text-xs ${finding.severity === "block" ? "text-destructive" : "text-status-validating"}`}
          >
            {finding.severity === "block" ? "Blocks approval" : "Look at"}: line{" "}
            {finding.line ?? "?"} {finding.message}
          </p>
        ))}
      </section>
      <InstructionAssignmentTree instruction={instruction} />
      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent>
          <AlertDialogTitle>Delete {instruction.name}?</AlertDialogTitle>
          <AlertDialogDescription>
            Agents stop receiving it, and its assignments go with it. A block of the same name it
            replaced comes back.
          </AlertDialogDescription>
          <DialogFooter>
            <AlertDialogCancel asChild>
              <Button>Keep it</Button>
            </AlertDialogCancel>
            <AlertDialogAction asChild>
              <Button
                variant="danger"
                onClick={() =>
                  run(async () => {
                    await api.delete(
                      `/v1/instructions/${instruction.id}`,
                      newIdempotencyKey(INSTRUCTION_DELETE.id),
                    );
                    onGone();
                  })
                }
              >
                Delete
              </Button>
            </AlertDialogAction>
          </DialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
