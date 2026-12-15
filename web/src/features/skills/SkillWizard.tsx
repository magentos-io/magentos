/**
 * The skill wizard: write, paste, upload, or import a skill as a draft, then
 * read what the scan found. Nothing is approved or assigned here; the draft
 * opens in the skills centre for that (docs/SKILLS.md).
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { keys, useConnections, useSkillScan } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { CodeEditor } from "@/components/ui/code-editor";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { Input, Select } from "@/components/ui/input";
import { Wizard } from "@/components/Wizard";
import {
  blocksApproval,
  frontMatterName,
  nameFromFile,
  SKILL_SOURCES,
  SKILL_TEMPLATE,
  type SkillSource,
  skillProblem,
} from "@/domain/skills";
import type { SkillResponse } from "@/gen/SkillResponse";
import { useIntentKeys } from "@/hooks/use-intent-keys";
import { cn } from "@/lib/utils";

const STEPS = [{ label: "Source" }, { label: "Content" }, { label: "Create" }, { label: "Scan" }];

export function SkillWizard({
  organization,
  open,
  onOpenChange,
  onDone,
}: {
  organization: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDone: (id: string) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[90vh] max-w-3xl overflow-y-auto">
        <DialogTitle>Add a skill</DialogTitle>
        <DialogDescription>
          A new skill is a draft. You read the scan, then approve exactly that text.
        </DialogDescription>
        {/* Mounted only while open, so each run starts from the first step. */}
        <Steps organization={organization} onDone={onDone} close={() => onOpenChange(false)} />
      </DialogContent>
    </Dialog>
  );
}

function Steps({
  organization,
  onDone,
  close,
}: {
  organization: string;
  onDone: (id: string) => void;
  close: () => void;
}) {
  const client = useQueryClient();
  const connections = useConnections(true);
  const keyFor = useIntentKeys();
  const [step, setStep] = useState(0);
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

  const effectiveName = name.trim() || frontMatterName(body) || "";
  const problem = skillProblem(source, { name: effectiveName, body, repository });
  const chosenConnection = connection || connections.data?.connections[0]?.id || "";

  function choose(next: SkillSource) {
    setSource(next);
    setBody(next === "write" ? SKILL_TEMPLATE : "");
    setName("");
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
      const response =
        source === "import"
          ? await api.post<SkillResponse>(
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
            )
          : await api.post<SkillResponse>(
              `/v1/organizations/${organization}/skills`,
              { name: effectiveName, body },
              keyFor("io.magentos.skill.create", `${effectiveName}\u0000${body}`),
            );
      await client.invalidateQueries({ queryKey: keys.skills(organization) });
      setMade(response);
      setStep(3);
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      setBusy(false);
    }
  }

  const finish = () => {
    if (made) onDone(made.id);
    close();
  };

  return (
    <Wizard
      steps={STEPS}
      step={step}
      onStep={setStep}
      busy={busy}
      canNext={step === 1 ? problem === null : step === 3 ? made !== null : true}
      last={step >= 2}
      nextLabel={
        step === 2 ? (source === "import" ? "Import draft" : "Create draft") : "Open skill"
      }
      onNext={step === 2 ? create : step === 3 ? finish : undefined}
    >
      {step === 0 && (
        <fieldset className="m-0 grid gap-2 border-0 p-0 sm:grid-cols-2">
          <legend className="sr-only">Source</legend>
          {SKILL_SOURCES.map((option) => (
            <button
              key={option.id}
              type="button"
              aria-pressed={source === option.id}
              onClick={() => choose(option.id)}
              className={cn(
                "flex cursor-pointer flex-col gap-0.5 rounded-lg border border-border bg-surface p-3 text-left font-[inherit] text-foreground",
                source === option.id && "border-ink",
              )}
            >
              <span className="text-[13px] font-semibold">{option.label}</span>
              <span className="text-[11px] text-muted-foreground">{option.hint}</span>
            </button>
          ))}
        </fieldset>
      )}
      {step === 1 && source !== "import" && (
        <>
          <Input
            aria-label="Skill name"
            placeholder={frontMatterName(body) ?? "name"}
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
            className="min-h-64"
            placeholder={source === "paste" ? "Paste the SKILL.md here" : undefined}
          />
          <p className="m-0 text-[11px] text-muted-foreground">
            The text between the two <code>---</code> lines is YAML; the rest is Markdown. When the
            name is left empty, the front matter's is used.
          </p>
        </>
      )}
      {step === 1 && source === "import" && (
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
          <p className="m-0 text-[11px] text-muted-foreground sm:col-span-2">
            Read at the commit the branch points to now, as a draft.
          </p>
        </div>
      )}
      {step === 1 && problem && <p className="m-0 text-xs text-muted-foreground">{problem}</p>}
      {step === 2 && (
        <dl className="m-0 grid grid-cols-[8rem_1fr] gap-1 text-xs">
          <dt className="text-muted-foreground">Source</dt>
          <dd className="m-0">{SKILL_SOURCES.find((option) => option.id === source)?.label}</dd>
          <dt className="text-muted-foreground">Name</dt>
          <dd className="m-0">{effectiveName || "the folder's"}</dd>
          {source === "import" ? (
            <>
              <dt className="text-muted-foreground">From</dt>
              <dd className="m-0">
                {repository}
                {path ? `/${path}` : ""} @ {branch || "default branch"}
              </dd>
            </>
          ) : (
            <>
              <dt className="text-muted-foreground">Text</dt>
              <dd className="m-0">{body.split("\n").length} lines</dd>
            </>
          )}
          <dt className="text-muted-foreground">Then</dt>
          <dd className="m-0">A draft: nothing is approved, and no agent receives it.</dd>
        </dl>
      )}
      {step === 3 && made && <ScanResult skill={made} />}
      {failure && (
        <p role="alert" className="m-0 text-xs text-destructive">
          {failure}
        </p>
      )}
      {step === 2 && !busy && failure && (
        <Button size="sm" onClick={create}>
          Try again
        </Button>
      )}
    </Wizard>
  );
}

function ScanResult({ skill }: { skill: SkillResponse }) {
  const scan = useSkillScan(skill.id);
  const findings = scan.data?.findings ?? [];
  return (
    <section aria-label="Scan" className="flex flex-col gap-1">
      <p className="m-0 text-xs">
        <strong>{skill.name}</strong> is a draft, version {skill.version}.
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
          Edit the text in the skills centre; a new version is scanned again.
        </p>
      )}
    </section>
  );
}
