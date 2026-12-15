/**
 * The skills centre: the instructions agents receive when they work
 * (docs/SKILLS.md). A skill is a draft, written here or imported from a
 * repository, until an operator reads it and approves exactly that text; the
 * scan beside it says what to look at, and blocks what holds a secret. Agents
 * receive approved skills only, from what each is assigned to.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import {
  keys,
  useAgents,
  useConnections,
  useRepositories,
  useSkillAssignments,
  useSkillScan,
  useSkills,
} from "@/api/queries";
import { Section } from "@/components/Section";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { CARD, PAGE } from "@/components/ui/layout";
import { blocksApproval, SCOPE_LABELS } from "@/domain/skills";
import type { SkillAssignment } from "@/gen/SkillAssignment";
import type { SkillResponse } from "@/gen/SkillResponse";
import type { SkillScope } from "@/gen/SkillScope";
import { CATALOG_MANAGE } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const FIELD =
  "h-7 rounded-[7px] border border-border-strong bg-surface px-2 text-xs text-foreground";
const TEXT =
  "min-h-48 w-full rounded-lg border border-border-strong bg-surface p-2 font-mono text-xs";

const TEMPLATE = "---\nname: my-skill\ndescription: What this is for.\n---\n# My skill\n";

export function SkillsPage() {
  const { can, organization } = useWorkspace();
  const skills = useSkills(organization?.id ?? null);
  const [selected, setSelected] = useState<string | null>(null);

  if (!can(CATALOG_MANAGE)) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Skills are managed by an administrator.</Empty>
      </div>
    );
  }
  if (!organization) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Skills belong to an organization. Pick one first.</Empty>
      </div>
    );
  }
  const list = skills.data?.skills ?? [];
  const current = list.find((skill) => skill.id === selected) ?? null;
  return (
    <div className={PAGE}>
      <header>
        <h1 className="m-0 font-display text-2xl font-semibold">Skills</h1>
        <p className="m-0 text-xs text-muted-foreground">
          Instructions agents receive when they work. A skill is a draft until you approve the text
          you read; agents receive approved skills only.
        </p>
      </header>
      <div className="grid gap-4 lg:grid-cols-[18rem_1fr]">
        <Section id="catalogue" title="Catalogue">
          <div className="flex flex-col gap-2">
            {skills.isError && <Empty>The skills could not be read.</Empty>}
            {skills.data && list.length === 0 && <Empty>No skills yet.</Empty>}
            {list.map((skill) => (
              <button
                key={skill.id}
                type="button"
                aria-pressed={skill.id === selected}
                onClick={() => setSelected(skill.id)}
                className={`${CARD} flex cursor-pointer flex-col gap-0.5 p-2.5 text-left ${skill.id === selected ? "border-ink" : ""}`}
              >
                <span className="text-[13px] font-semibold">{skill.name}</span>
                <span className="text-[11px] text-muted-foreground">
                  v{skill.version} · {skill.status}
                  {skill.source ? ` · from ${skill.source.repository}` : ""}
                </span>
              </button>
            ))}
          </div>
          <Adder organization={organization.id} onAdded={setSelected} />
        </Section>
        <div className="flex flex-col gap-4">
          {current ? (
            <Detail
              key={current.id}
              skill={current}
              organization={organization.id}
              onGone={() => setSelected(null)}
            />
          ) : (
            <Empty>Pick a skill, or add one.</Empty>
          )}
        </div>
      </div>
    </div>
  );
}

/** Creates a draft from text, or imports one from a repository. */
function Adder({ organization, onAdded }: { organization: string; onAdded: (id: string) => void }) {
  const client = useQueryClient();
  const connections = useConnections(true);
  const [mode, setMode] = useState<"write" | "import">("write");
  const [name, setName] = useState("");
  const [body, setBody] = useState(TEMPLATE);
  const [connection, setConnection] = useState("");
  const [repository, setRepository] = useState("");
  const [path, setPath] = useState("");
  const [branch, setBranch] = useState("main");
  const [failure, setFailure] = useState<string | null>(null);

  async function add() {
    setFailure(null);
    try {
      const made =
        mode === "write"
          ? await api.post<SkillResponse>(
              `/v1/organizations/${organization}/skills`,
              { name, body },
              newIdempotencyKey("io.magentos.skill.create"),
            )
          : await api.post<SkillResponse>(
              `/v1/organizations/${organization}/skills/import`,
              {
                connection_id: connection || connections.data?.connections[0]?.id,
                repository,
                path,
                ref: branch || null,
                name: name || null,
              },
              newIdempotencyKey("io.magentos.skill.import"),
            );
      await client.invalidateQueries({ queryKey: keys.skills(organization) });
      onAdded(made.id);
      setName("");
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The skill was not added.");
    }
  }

  return (
    <div className={`${CARD} mt-2 flex flex-col gap-2 p-2.5`}>
      <div className="flex gap-2 text-xs">
        <Button
          size="sm"
          variant={mode === "write" ? "primary" : "outline"}
          onClick={() => setMode("write")}
        >
          Write
        </Button>
        <Button
          size="sm"
          variant={mode === "import" ? "primary" : "outline"}
          onClick={() => setMode("import")}
        >
          Import
        </Button>
      </div>
      <input
        aria-label="Skill name"
        placeholder={mode === "import" ? "name (the folder's, when left out)" : "name"}
        className={FIELD}
        value={name}
        onChange={(event) => setName(event.target.value)}
      />
      {mode === "write" ? (
        <textarea
          aria-label="SKILL.md"
          className={TEXT}
          value={body}
          onChange={(event) => setBody(event.target.value)}
        />
      ) : (
        <>
          <select
            aria-label="Connection"
            className={FIELD}
            value={connection}
            onChange={(event) => setConnection(event.target.value)}
          >
            {(connections.data?.connections ?? []).map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.name}
              </option>
            ))}
          </select>
          <input
            aria-label="Repository"
            placeholder="owner/name"
            className={FIELD}
            value={repository}
            onChange={(event) => setRepository(event.target.value)}
          />
          <input
            aria-label="Path"
            placeholder="directory (root when empty)"
            className={FIELD}
            value={path}
            onChange={(event) => setPath(event.target.value)}
          />
          <input
            aria-label="Branch"
            placeholder="branch"
            className={FIELD}
            value={branch}
            onChange={(event) => setBranch(event.target.value)}
          />
          <p className="m-0 text-[11px] text-muted-foreground">
            Read at the commit the branch points to now, as a draft. Nothing is approved or
            assigned.
          </p>
        </>
      )}
      <Button variant="primary" onClick={add}>
        {mode === "write" ? "Create draft" : "Import draft"}
      </Button>
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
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
  const findings = scan.data?.findings ?? [];
  const blocked = blocksApproval(findings);
  const changed = text !== skill.body;

  async function run(call: () => Promise<unknown>) {
    setFailure(null);
    try {
      await call();
      await client.invalidateQueries({ queryKey: keys.skills(organization) });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "That did not work.");
    }
  }

  return (
    <Section
      id="skill"
      title={skill.name}
      description={`Version ${skill.version}, ${skill.status}.${skill.source ? ` Imported from ${skill.source.repository} at ${skill.source.commit_sha.slice(0, 7)}.` : ""}`}
      action={
        <div className="flex gap-2">
          <Button
            variant="primary"
            disabled={skill.status === "approved" || blocked || changed}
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
        </div>
      }
    >
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
      <textarea
        aria-label="Text of the skill"
        className={TEXT}
        value={text}
        onChange={(event) => setText(event.target.value)}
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
          <span className="text-[11px] text-muted-foreground">A new text is a draft again.</span>
        )}
      </div>
      <section className="flex flex-col gap-1" aria-label="Scan">
        <h3 className="m-0 text-[13px] font-semibold">Scan</h3>
        {findings.length === 0 && (
          <p className="m-0 text-xs text-muted-foreground">Nothing found.</p>
        )}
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
      <Assignments skill={skill} />
    </Section>
  );
}

function Assignments({ skill }: { skill: SkillResponse }) {
  const client = useQueryClient();
  const { projects } = useWorkspace();
  const assignments = useSkillAssignments(skill.id);
  const [scope, setScope] = useState<SkillScope>("project");
  const [project, setProject] = useState<string | null>(null);
  const [target, setTarget] = useState<string | null>(null);
  const chosenProject = project ?? projects[0]?.id ?? null;
  const repositories = useRepositories(scope === "repository" ? chosenProject : null);
  const agents = useAgents(chosenProject, scope === "agent");
  const options: { id: string; name: string }[] =
    scope === "project"
      ? projects.map((candidate) => ({ id: candidate.id, name: candidate.name }))
      : scope === "repository"
        ? (repositories.data?.repositories ?? []).map((candidate) => ({
            id: candidate.id,
            name: candidate.name,
          }))
        : (agents.data?.agents ?? []).map((candidate) => ({
            id: candidate.id,
            name: candidate.name,
          }));
  const chosen =
    target && options.some((option) => option.id === target) ? target : (options[0]?.id ?? null);
  const [failure, setFailure] = useState<string | null>(null);

  async function change(call: () => Promise<unknown>) {
    setFailure(null);
    try {
      await call();
      await client.invalidateQueries({ queryKey: keys.skillAssignments(skill.id) });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "That did not work.");
    }
  }

  const held: SkillAssignment[] = assignments.data?.assignments ?? [];
  return (
    <div className="flex flex-col gap-2">
      <h3 className="m-0 text-[13px] font-semibold">Assigned to</h3>
      {held.length === 0 && (
        <p className="m-0 text-xs text-muted-foreground">Nothing yet: no agent receives it.</p>
      )}
      {held.map((assignment) => (
        <div
          key={`${assignment.scope}:${assignment.scope_id}`}
          className="flex items-center gap-2 text-xs"
        >
          <span>
            {SCOPE_LABELS[assignment.scope]} <code>{assignment.scope_id}</code>
          </span>
          <Button
            size="sm"
            variant="ghost"
            aria-label={`Remove ${assignment.scope} ${assignment.scope_id}`}
            onClick={() =>
              change(() =>
                api.delete(
                  `/v1/skills/${skill.id}/assignments/${assignment.scope}/${assignment.scope_id}`,
                  newIdempotencyKey("io.magentos.skill.unassign"),
                ),
              )
            }
          >
            Remove
          </Button>
        </div>
      ))}
      <div className="flex flex-wrap items-center gap-2">
        <select
          aria-label="Assign to"
          className={FIELD}
          value={scope}
          onChange={(event) => setScope(event.target.value as SkillScope)}
        >
          <option value="project">a project</option>
          <option value="repository">a repository</option>
          <option value="agent">an agent</option>
        </select>
        {scope !== "project" && (
          <select
            aria-label="Project"
            className={FIELD}
            value={chosenProject ?? ""}
            onChange={(event) => setProject(event.target.value)}
          >
            {projects.map((candidate) => (
              <option key={candidate.id} value={candidate.id}>
                {candidate.name}
              </option>
            ))}
          </select>
        )}
        <select
          aria-label="Target"
          className={FIELD}
          value={chosen ?? ""}
          onChange={(event) => setTarget(event.target.value)}
        >
          {options.map((option) => (
            <option key={option.id} value={option.id}>
              {option.name}
            </option>
          ))}
        </select>
        <Button
          disabled={chosen === null}
          onClick={() =>
            chosen &&
            change(() =>
              api.post(
                `/v1/skills/${skill.id}/assignments`,
                { scope, scope_id: chosen },
                newIdempotencyKey("io.magentos.skill.assign"),
              ),
            )
          }
        >
          Assign
        </Button>
      </div>
      {skill.status === "draft" && (
        <p className="m-0 text-[11px] text-muted-foreground">
          A draft is not delivered, even when assigned.
        </p>
      )}
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
    </div>
  );
}
