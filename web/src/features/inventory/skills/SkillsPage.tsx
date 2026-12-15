/**
 * The skills of the inventory: the instructions agents receive when they work
 * (docs/SKILLS.md). A skill is a draft, written here or imported from a
 * repository, until an operator reads it and approves exactly that text; the
 * scan beside it says what to look at, and blocks what holds a secret. Agents
 * receive approved skills only, from what each is assigned to.
 */
import { useQueryClient } from "@tanstack/react-query";
import { Search } from "lucide-react";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useSkillScan, useSkills } from "@/api/queries";
import { useSkillUsage, useSkillVersions } from "@/api/usage";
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
import { duration } from "@/domain/format";
import { blocksApproval, SKILL_FILTERS, type SkillFilter, skillMatches } from "@/domain/skills";
import { type SkillUsage, USAGE_DAYS } from "@/domain/usage";
import type { SkillResponse } from "@/gen/SkillResponse";
import { cn } from "@/lib/utils";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";
import { AssignmentTree } from "./AssignmentTree";

/** What may be done with skills at all, or why not. */
export function useSkillsAccess() {
  const { can, organization } = useWorkspace();
  if (!can(CATALOG_MANAGE)) return { blocked: "Skills are managed by an administrator." } as const;
  if (!organization) {
    return { blocked: "Skills belong to an organization. Pick one first." } as const;
  }
  return { blocked: null, organization: organization.id } as const;
}

/** A skill's status as a pill: approved ones are delivered, drafts are not. */
function StatusTag({ status }: { status: SkillResponse["status"] }) {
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

/** What analytics says of a skill in one line, or nothing without analytics. */
export function usageLine(usage: SkillUsage | undefined): string {
  if (!usage || usage.deliveries === 0) return `Not delivered in ${USAGE_DAYS} days`;
  const share =
    usage.integratedShare === null
      ? ""
      : ` · ${Math.round(usage.integratedShare * 100)}% of attempts integrated`;
  return `Delivered ${Math.round(usage.deliveries)}× in ${USAGE_DAYS} days${share}`;
}

/** A search box and the status filter, with how many each shows. */
function Filters({
  query,
  onQuery,
  filter,
  onFilter,
  skills,
}: {
  query: string;
  onQuery: (query: string) => void;
  filter: SkillFilter;
  onFilter: (filter: SkillFilter) => void;
  skills: readonly SkillResponse[];
}) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <div className="relative">
        <Search
          className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
          aria-hidden
        />
        <Input
          aria-label="Search skills"
          placeholder="Search skills"
          className="h-9 w-56 pl-8"
          value={query}
          onChange={(event) => onQuery(event.target.value)}
        />
      </div>
      {SKILL_FILTERS.map((option) => {
        const count = skills.filter((skill) => skillMatches(skill, "", option.value)).length;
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

/** The inventory of skills: cards with what each is for, its status, and where it came from. */
export function SkillsList({
  onOpen,
  onCreate,
}: {
  onOpen: (id: string) => void;
  onCreate: () => void;
}) {
  const access = useSkillsAccess();
  const skills = useSkills(access.blocked === null ? access.organization : null);
  const usage = useSkillUsage(access.blocked === null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<SkillFilter>("all");
  if (access.blocked) return <Empty>{access.blocked}</Empty>;
  const list = skills.data?.skills ?? [];
  const shown = list.filter((skill) => skillMatches(skill, query, filter));
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Filters
          query={query}
          onQuery={setQuery}
          filter={filter}
          onFilter={setFilter}
          skills={list}
        />
        <Button variant="primary" onClick={onCreate}>
          New skill
        </Button>
      </div>
      {skills.isError && <Empty>The skills could not be read.</Empty>}
      {skills.data && list.length === 0 && (
        <Empty>No skills yet. Write one, paste one, or import a folder from a repository.</Empty>
      )}
      {list.length > 0 && shown.length === 0 && <Empty>No skill matches.</Empty>}
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {shown.map((skill) => (
          <button
            key={skill.id}
            type="button"
            onClick={() => onOpen(skill.id)}
            className={`${CARD} flex cursor-pointer flex-col gap-2 p-3.5 text-left font-[inherit] text-foreground hover:border-border-strong`}
          >
            <span className="flex items-start justify-between gap-2">
              <span className="text-[14px] font-semibold">{skill.name}</span>
              <StatusTag status={skill.status} />
            </span>
            <span className="line-clamp-2 min-h-8 text-xs text-muted-foreground">
              {skill.description || "No description."}
            </span>
            <span className="text-[11px] text-muted-foreground">
              v{skill.version} · {skill.source ? `from ${skill.source.repository}` : "written here"}{" "}
              · updated {new Date(skill.updated_at).toLocaleDateString()}
            </span>
            {usage && skill.status === "approved" && (
              <span className="text-[11px] text-muted-foreground">
                {usageLine(usage.get(skill.name))}
              </span>
            )}
          </button>
        ))}
      </div>
    </div>
  );
}

/** Reads, approves, edits, assigns and deletes skills: a list beside the one open. */
export function SkillsManage({
  selected,
  onSelect,
  onCreate,
}: {
  selected: string | null;
  onSelect: (id: string | null) => void;
  onCreate: () => void;
}) {
  const access = useSkillsAccess();
  const skills = useSkills(access.blocked === null ? access.organization : null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<SkillFilter>("all");
  if (access.blocked) return <Empty>{access.blocked}</Empty>;
  const list = skills.data?.skills ?? [];
  const shown = list.filter((skill) => skillMatches(skill, query, filter));
  const current = list.find((skill) => skill.id === selected) ?? null;
  return (
    <div className="grid gap-5 lg:grid-cols-[17rem_1fr]">
      <aside aria-label="Skills" className="flex flex-col gap-2">
        <Filters
          query={query}
          onQuery={setQuery}
          filter={filter}
          onFilter={setFilter}
          skills={list}
        />
        {skills.isError && <Empty>The skills could not be read.</Empty>}
        {skills.data && list.length === 0 && <Empty>No skills yet.</Empty>}
        <ul className="m-0 flex list-none flex-col gap-1 p-0">
          {shown.map((skill) => (
            <li key={skill.id}>
              <button
                type="button"
                aria-pressed={skill.id === selected}
                onClick={() => onSelect(skill.id)}
                className={cn(
                  "flex w-full cursor-pointer items-center justify-between gap-2 rounded-lg border border-transparent bg-transparent px-2.5 py-2 text-left font-[inherit] text-foreground hover:bg-surface-2",
                  skill.id === selected && "border-border-strong bg-surface-2",
                )}
              >
                <span className="min-w-0 truncate text-[13px] font-semibold">{skill.name}</span>
                <StatusTag status={skill.status} />
              </button>
            </li>
          ))}
        </ul>
        <Button onClick={onCreate}>Add a skill</Button>
      </aside>
      <div className="flex min-w-0 flex-col gap-4">
        {current ? (
          <Detail
            key={current.id}
            skill={current}
            organization={access.organization}
            onGone={() => onSelect(null)}
          />
        ) : (
          <Empty>Pick a skill on the left, or add one.</Empty>
        )}
      </div>
    </div>
  );
}

function Detail({
  skill,
  organization,
  onGone,
}: {
  skill: SkillResponse;
  organization: string;
  onGone: () => void;
}) {
  const client = useQueryClient();
  const scan = useSkillScan(skill.id);
  const [text, setText] = useState(skill.body);
  const [failure, setFailure] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const findings = scan.data?.findings ?? [];
  const blocked = blocksApproval(findings);
  const changed = text !== skill.body;
  const approved = skill.status === "approved";
  const marks: Record<number, "warn" | "block"> = {};
  for (const finding of findings) {
    if (finding.line) {
      marks[finding.line] =
        finding.severity === "block" ? "block" : (marks[finding.line] ?? "warn");
    }
  }
  // Why Approve is off, in words, so the button never just sits there.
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
      await client.invalidateQueries({ queryKey: keys.skills(organization) });
    } catch (error) {
      setFailure(describeError(error));
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <div className="flex items-center gap-2">
            <h2 className="m-0 text-lg font-semibold">{skill.name}</h2>
            <StatusTag status={skill.status} />
          </div>
          <p className="m-0 text-xs text-muted-foreground">
            Version {skill.version}
            {skill.source
              ? ` · imported from ${skill.source.repository} at ${skill.source.commit_sha.slice(0, 7)}`
              : " · written here"}
            {skill.description ? ` · ${skill.description}` : ""}
          </p>
        </div>
        <div className="flex gap-2">
          <Button
            variant="primary"
            disabled={approved || blocked || changed}
            onClick={() =>
              run(() =>
                api.post(
                  `/v1/skills/${skill.id}/approve`,
                  { content_hash: skill.content_hash },
                  newIdempotencyKey("io.magentos.skill.approve"),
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
          Approved: agents receive this text wherever it is assigned. Editing it makes a new draft.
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
      <Section id="skill-text" title="Text">
        <CodeEditor
          label="Text of the skill"
          language="markdown"
          className="min-h-72"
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
                  `/v1/skills/${skill.id}`,
                  { body: text },
                  newIdempotencyKey("io.magentos.skill.update"),
                ),
              )
            }
          >
            Save as a new version
          </Button>
          {changed && (
            <>
              <Button variant="ghost" onClick={() => setText(skill.body)}>
                Discard
              </Button>
              <span className="text-[11px] text-muted-foreground">
                A new text is a draft again.
              </span>
            </>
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
      {approved && <UsageSection skill={skill} />}
      <AssignmentTree skill={skill} />
      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent>
          <AlertDialogTitle>Delete {skill.name}?</AlertDialogTitle>
          <AlertDialogDescription>
            Agents stop receiving it, and its assignments go with it.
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
                      `/v1/skills/${skill.id}`,
                      newIdempotencyKey("io.magentos.skill.delete"),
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

/** How often analytics saw the skill delivered, by version, and how those attempts ended. */
function UsageSection({ skill }: { skill: SkillResponse }) {
  const versions = useSkillVersions(skill.name);
  // Without analytics there is nothing to say, and nothing is invented.
  if (versions === null) return null;
  return (
    <Section
      id="skill-usage"
      title="Usage"
      description={`Over the last ${USAGE_DAYS} days. Delivered to an agent, not read: the harness does not say. Skills go to the tasks they are assigned to, so this is a correlation, not a cause.`}
    >
      {versions.length === 0 ? (
        <p className="m-0 text-xs text-muted-foreground">Not delivered in this period.</p>
      ) : (
        <table className="w-full border-collapse text-xs">
          <thead>
            <tr className="text-left text-muted-foreground">
              <th className="py-1.5 font-medium">Version</th>
              <th className="py-1.5 font-medium">Deliveries</th>
              <th className="py-1.5 font-medium">Integrated</th>
              <th className="py-1.5 font-medium">Typical attempt</th>
            </tr>
          </thead>
          <tbody>
            {versions.map(({ version, usage }) => (
              <tr key={version} className="border-t border-border">
                <td className="py-1.5">v{version}</td>
                <td className="py-1.5">{Math.round(usage.deliveries)}</td>
                <td className="py-1.5">
                  {usage.integratedShare === null
                    ? "—"
                    : `${Math.round(usage.integratedShare * 100)}%`}
                </td>
                <td className="py-1.5">
                  {usage.medianSeconds === null ? "—" : duration(usage.medianSeconds)}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Section>
  );
}
