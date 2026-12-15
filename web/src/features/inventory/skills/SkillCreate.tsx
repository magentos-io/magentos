/**
 * Creating a skill: one page rather than steps. Pick where the text comes
 * from, fill it in, and create a draft; the scan of that draft is shown right
 * after. Nothing is approved or assigned here (docs/SKILLS.md).
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { keys, useConnections, useSkillScan } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { CodeEditor } from "@/components/ui/code-editor";
import { Input, Select } from "@/components/ui/input";
import { CARD } from "@/components/ui/layout";
import { Segmented } from "@/components/ui/segmented";
import {
  blocksApproval,
  frontMatterField,
  nameFromFile,
  SKILL_SOURCES,
  SKILL_TEMPLATE,
  type SkillSource,
  skillProblem,
} from "@/domain/skills";
import type { SkillResponse } from "@/gen/SkillResponse";
import { useIntentKeys } from "@/hooks/use-intent-keys";

export function SkillCreate({
  organization,
  onOpen,
}: {
  organization: string;
  /** Called with the new draft when the operator opens it. */
  onOpen: (id: string) => void;
}) {
  const client = useQueryClient();
  const connections = useConnections(true);
  const keyFor = useIntentKeys();
  const [source, setSource] = useState<SkillSource>("write");
  const [name, setName] = useState("");
  const [body, setBody] = useState(SKILL_TEMPLATE);
  const [connection, setConnection] = useState("");
  const [repository, setRepository] = useState("");
  const [path, setPath] = useState("");
  const [branch, setBranch] = useState("main");
  const [made, setMade] = useState<SkillResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  const fromText = source !== "import";
  const frontName = frontMatterField(body, "name");
  const frontDescription = frontMatterField(body, "description");
  const effectiveName = name.trim() || frontName || "";
  const problem = skillProblem(source, { name: effectiveName, body, repository });
  const chosenConnection = connection || connections.data?.connections[0]?.id || "";

  function choose(next: SkillSource) {
    setSource(next);
    setBody(next === "write" ? SKILL_TEMPLATE : "");
    setName("");
    setFailure(null);
  }

  async function upload(file: File | undefined) {
    if (!file) return;
    setBody(await file.text());
    setName((current) => current || nameFromFile(file.name));
  }

  async function create() {
    setFailure(null);
    setBusy(true);
    try {
      // One key per content: pressing again after a lost answer creates nothing twice.
      const response = fromText
        ? await api.post<SkillResponse>(
            `/v1/organizations/${organization}/skills`,
            { name: effectiveName, body },
            keyFor("io.magentos.skill.create", `${effectiveName}\u0000${body}`),
          )
        : await api.post<SkillResponse>(
            `/v1/organizations/${organization}/skills/import`,
            {
              connection_id: chosenConnection,
              repository: repository.trim(),
              path,
              ref: branch || null,
              name: name.trim() || null,
            },
            keyFor(
              "io.magentos.skill.import",
              `${chosenConnection}:${repository}:${path}:${branch}`,
            ),
          );
      await client.invalidateQueries({ queryKey: keys.skills(organization) });
      setMade(response);
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      setBusy(false);
    }
  }

  if (made) {
    return (
      <Created
        skill={made}
        onOpen={() => onOpen(made.id)}
        onAnother={() => {
          setMade(null);
          choose("write");
        }}
      />
    );
  }

  return (
    <div className="grid gap-5 lg:grid-cols-[1fr_17rem]">
      <div className="flex min-w-0 flex-col gap-3">
        <Segmented<SkillSource>
          label="Source"
          value={source}
          onValueChange={choose}
          options={SKILL_SOURCES.map((option) => ({ value: option.id, label: option.label }))}
        />
        <p className="m-0 text-xs text-muted-foreground">
          {SKILL_SOURCES.find((option) => option.id === source)?.hint}.
        </p>
        {fromText && (
          <>
            <Input
              aria-label="Skill name"
              placeholder={frontName ?? "name"}
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
            {source === "upload" && (
              <input
                aria-label="Skill file"
                type="file"
                accept=".md,.markdown,.txt,text/markdown,text/plain"
                className="text-xs"
                onChange={(event) => upload(event.target.files?.[0])}
              />
            )}
            <CodeEditor
              label="SKILL.md"
              language="markdown"
              value={body}
              onChange={setBody}
              className="min-h-72"
              placeholder={source === "paste" ? "Paste the SKILL.md here" : undefined}
            />
          </>
        )}
        {!fromText && (
          <div className="grid gap-2 sm:grid-cols-2">
            <Select
              aria-label="Connection"
              value={chosenConnection}
              onChange={(event) => setConnection(event.target.value)}
            >
              {(connections.data?.connections ?? []).map((candidate) => (
                <option key={candidate.id} value={candidate.id}>
                  {candidate.name}
                </option>
              ))}
            </Select>
            <Input
              aria-label="Repository"
              placeholder="owner/name"
              value={repository}
              onChange={(event) => setRepository(event.target.value)}
            />
            <Input
              aria-label="Path"
              placeholder="directory (root when empty)"
              value={path}
              onChange={(event) => setPath(event.target.value)}
            />
            <Input
              aria-label="Branch"
              placeholder="branch"
              value={branch}
              onChange={(event) => setBranch(event.target.value)}
            />
            <Input
              aria-label="Skill name"
              className="sm:col-span-2"
              placeholder="name (the folder's, when left out)"
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          </div>
        )}
      </div>
      <aside className={`${CARD} flex h-fit flex-col gap-3 p-3.5`} aria-label="Summary">
        <h3 className="m-0 text-[13px] font-semibold">Draft</h3>
        <dl className="m-0 grid grid-cols-[4.5rem_1fr] gap-x-2 gap-y-1 text-xs">
          <dt className="text-muted-foreground">Name</dt>
          <dd className="m-0 break-words">{effectiveName || "the folder's"}</dd>
          {fromText ? (
            <>
              <dt className="text-muted-foreground">About</dt>
              <dd className="m-0 break-words">{frontDescription ?? "none in the front matter"}</dd>
              <dt className="text-muted-foreground">Text</dt>
              <dd className="m-0">{body.trim() ? `${body.split("\n").length} lines` : "empty"}</dd>
            </>
          ) : (
            <>
              <dt className="text-muted-foreground">From</dt>
              <dd className="m-0 break-words">
                {repository || "…"}
                {path ? `/${path}` : ""} @ {branch || "default"}
              </dd>
            </>
          )}
        </dl>
        <p className="m-0 text-[11px] text-muted-foreground">
          It starts as a draft: no agent receives it until you approve it.
        </p>
        {problem && <p className="m-0 text-[11px] text-muted-foreground">{problem}</p>}
        <Button variant="primary" disabled={problem !== null || busy} onClick={create}>
          {source === "import" ? "Import draft" : "Create draft"}
        </Button>
        {failure && (
          <p role="alert" className="m-0 text-xs text-destructive">
            {failure}
          </p>
        )}
      </aside>
    </div>
  );
}

/** What was created, and what its scan found. */
function Created({
  skill,
  onOpen,
  onAnother,
}: {
  skill: SkillResponse;
  onOpen: () => void;
  onAnother: () => void;
}) {
  const scan = useSkillScan(skill.id);
  const findings = scan.data?.findings ?? [];
  return (
    <section aria-label="Scan" className={`${CARD} flex max-w-xl flex-col gap-2 p-4`}>
      <h3 className="m-0 text-[15px] font-semibold">{skill.name} is a draft</h3>
      <p className="m-0 text-xs text-muted-foreground">
        Version {skill.version}. Read the scan, then approve the text.
      </p>
      {scan.isPending && <p className="m-0 text-xs text-muted-foreground">Scanning…</p>}
      {scan.data && findings.length === 0 && (
        <p className="m-0 text-xs text-muted-foreground">The scan found nothing.</p>
      )}
      {findings.map((finding) => (
        <p
          key={`${finding.line}:${finding.message}`}
          className={`m-0 text-xs ${finding.severity === "block" ? "text-destructive" : "text-status-validating"}`}
        >
          {finding.severity === "block" ? "Blocks approval" : "Look at"}: line {finding.line ?? "?"}{" "}
          {finding.message}
        </p>
      ))}
      {blocksApproval(findings) && (
        <p className="m-0 text-[11px] text-muted-foreground">
          Edit the text in Manage; a new version is scanned again.
        </p>
      )}
      <div className="flex gap-2 pt-1">
        <Button variant="primary" onClick={onOpen}>
          Open skill
        </Button>
        <Button onClick={onAnother}>Add another</Button>
      </div>
    </section>
  );
}
