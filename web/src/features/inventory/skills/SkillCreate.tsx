/**
 * Creating a skill: one page rather than steps. Pick where the text comes
 * from, fill it in, and create a draft, which then opens with its scan.
 * Nothing is approved or assigned here (docs/SKILLS.md).
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { keys, useConnections } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { CodeEditor } from "@/components/ui/code-editor";
import { Input, Select } from "@/components/ui/input";
import { CARD } from "@/components/ui/layout";
import { Segmented } from "@/components/ui/segmented";
import {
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
  onCreated,
}: {
  organization: string;
  /** Called with the new draft, which then opens. */
  onCreated: (id: string) => void;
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
      onCreated(response.id);
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="grid gap-5 xl:grid-cols-[minmax(0,1fr)_16rem]">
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
        <h3 className="m-0 text-[13px] font-semibold">Summary</h3>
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
