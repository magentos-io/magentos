/**
 * Enroll an agent: what `magentos agents enroll` does, from the console. It
 * reuses the project's agent of that name or registers one, issues it a
 * token that expires, and shows the `.env` and `.mcp.json` to paste.
 *
 * Each step gets one idempotency key, made when the dialog opens and reused
 * on every retry, so a retry after a lost answer creates nothing twice. The
 * token's secret comes only in the first answer: a lost one is lost for good,
 * and the dialog says to revoke the token and enroll again.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Copy } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError, api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { enrollCommand } from "@/domain/commands";
import { envFile, mcpConfig, TOKEN_LIFETIMES } from "@/domain/enroll";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AgentTokenResponse } from "@/gen/AgentTokenResponse";
import { copy } from "@/lib/clipboard";
import { cn } from "@/lib/utils";
import { CommandLine, OperationError, OperationFooter } from "./OperationDialog";

/** Longest agent name, harness, or model the API accepts. */
const LONGEST = 100;

type Enrolled = { agent: AgentResponse; token: AgentTokenResponse };

/** Makes an agent ready to work in a working copy. */
/** How long to wait for the identity service to learn of a new agent. */
const AGENT_KNOWN_WITHIN_MS = 20_000;

/**
 * Issues a key at the identity service. It learns of a new agent from the
 * control plane's events, seconds after it was created, and answers
 * `AGENT_UNKNOWN` until then: retry under the same idempotency key.
 */
async function issueKey(
  agentId: string,
  seconds: number | null,
  key: string,
): Promise<AgentTokenResponse> {
  const deadline = Date.now() + AGENT_KNOWN_WITHIN_MS;
  for (let wait = 250; ; wait = Math.min(wait * 2, 2_000)) {
    try {
      return await api.post<AgentTokenResponse>(
        `/identity/v1/agents/${agentId}/tokens`,
        { expires_in_seconds: seconds },
        key,
      );
    } catch (error) {
      if (!(error instanceof ApiError) || error.code !== "AGENT_UNKNOWN" || Date.now() > deadline) {
        throw error;
      }
      await new Promise((resolve) => setTimeout(resolve, wait));
    }
  }
}

export function EnrollAgentDialog({
  projectId,
  agents,
  open,
  onOpenChange,
}: {
  projectId: string;
  agents: AgentResponse[];
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  // The content mounts on every opening, so each opening is a new intent.
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-2xl">
        <EnrollAgent projectId={projectId} agents={agents} />
      </DialogContent>
    </Dialog>
  );
}

function EnrollAgent({ projectId, agents }: { projectId: string; agents: AgentResponse[] }) {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const [harness, setHarness] = useState("");
  const [model, setModel] = useState("");
  const [lifetime, setLifetime] = useState<(typeof TOKEN_LIFETIMES)[number]>(TOKEN_LIFETIMES[1]);
  const [createKey] = useState(() => newIdempotencyKey("io.magentos.agent.create"));
  const [tokenKey] = useState(() => newIdempotencyKey("io.magentos.agent.token.issue"));

  const trimmed = name.trim();
  const existing = agents.find((agent) => agent.name === trimmed);
  const tooLong = [trimmed, harness.trim(), model.trim()].some(
    (text) => [...text].length > LONGEST,
  );
  const problem =
    trimmed === ""
      ? "Name the agent, such as claude-1."
      : tooLong
        ? `Names, harnesses, and models hold at most ${LONGEST} characters.`
        : existing?.disabled_at
          ? `${existing.name} is disabled; enroll another name.`
          : null;

  const enroll = useMutation({
    mutationFn: async (): Promise<Enrolled> => {
      const agent =
        existing ??
        (await api.post<AgentResponse>(
          `/v1/projects/${projectId}/agents`,
          {
            name: trimmed,
            harness: harness.trim() || undefined,
            model: model.trim() || undefined,
          },
          createKey,
        ));
      const token = await issueKey(agent.id, lifetime.seconds, tokenKey);
      return { agent, token };
    },
    onSuccess: ({ agent }) => {
      toast.success(`${agent.name} is enrolled`);
      void queryClient.invalidateQueries({ queryKey: keys.agents(projectId) });
      void queryClient.invalidateQueries({ queryKey: keys.agentTokens(agent.id) });
    },
  });
  // A retry repeats the same requests under the same keys: they cannot change.
  const frozen = enroll.isPending || enroll.isError || enroll.isSuccess;

  if (enroll.data) return <EnrolledFiles {...enroll.data} />;

  return (
    <>
      <DialogTitle>Enroll an agent</DialogTitle>
      <DialogDescription>
        An agent of this name is reused; otherwise it is registered. Its token expires on its own.
      </DialogDescription>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
        <Field label="Name" value={name} onChange={setName} readOnly={frozen} mono />
        <Field
          label="Harness"
          value={existing ? (existing.harness ?? "") : harness}
          onChange={setHarness}
          readOnly={frozen || existing !== undefined}
          placeholder="claude-code"
        />
        <Field
          label="Model"
          value={existing ? (existing.model ?? "") : model}
          onChange={setModel}
          readOnly={frozen || existing !== undefined}
          placeholder="qwen3-coder-30b"
        />
      </div>
      <fieldset className="m-0 flex flex-wrap items-center gap-1.5 border-0 p-0 text-xs text-soft">
        <legend className="mb-1.5 p-0">Token works for</legend>
        {TOKEN_LIFETIMES.map((option) => (
          <Button
            key={option.ttl}
            size="sm"
            variant={option.ttl === lifetime.ttl ? "primary" : "outline"}
            aria-pressed={option.ttl === lifetime.ttl}
            disabled={frozen}
            onClick={() => setLifetime(option)}
          >
            {option.label}
          </Button>
        ))}
      </fieldset>
      {existing && !existing.disabled_at && (
        <p className="m-0 text-xs text-soft">
          {existing.name} exists: it gets a new token, and its profile stays as it is.
        </p>
      )}

      <CommandLine>
        {enrollCommand(projectId, {
          name: trimmed || "<name>",
          harness: existing ? undefined : harness.trim() || undefined,
          model: existing ? undefined : model.trim() || undefined,
          ttl: lifetime.ttl,
        })}
      </CommandLine>

      <OperationError call={enroll} problem={problem} />
      <OperationFooter
        call={enroll}
        onConfirm={() => enroll.mutate()}
        label="Enroll"
        retryLabel="Retry enrolment"
        variant="primary"
        disabled={problem !== null}
        plain
      />
    </>
  );
}

function Field({
  label,
  value,
  onChange,
  readOnly,
  placeholder,
  mono,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  readOnly: boolean;
  placeholder?: string;
  mono?: boolean;
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1.5 text-xs text-soft">
      <span>{label}</span>
      <Input
        value={value}
        onChange={(event) => onChange(event.target.value)}
        readOnly={readOnly}
        placeholder={placeholder}
        className={cn("h-[34px] bg-panel text-[13px]", mono && "font-mono")}
      />
    </label>
  );
}

/** The files to paste, shown once: the secret cannot be read again. */
function EnrolledFiles({ agent, token }: Enrolled) {
  const apiUrl = window.location.origin;
  if (!token.token) {
    return (
      <>
        <DialogTitle>The token's secret was lost</DialogTitle>
        <DialogDescription>
          Token {token.prefix}… was issued to {agent.name}, but its answer did not arrive, and
          Magentos shows a secret only once. Revoke it, then enroll again.
        </DialogDescription>
        <DialogFooter>
          <DialogClose asChild>
            <Button size="lg">Close</Button>
          </DialogClose>
        </DialogFooter>
      </>
    );
  }
  return (
    <>
      <DialogTitle>{agent.name} is enrolled</DialogTitle>
      <DialogDescription>
        Copy the token now: it is shown once.
        {token.expires_at && ` It works until ${new Date(token.expires_at).toLocaleString()}.`}
      </DialogDescription>
      <Snippet
        file=".env"
        note="keep it git-ignored; it holds the token"
        text={envFile(token.token, apiUrl)}
      />
      <Snippet
        file=".mcp.json"
        note="holds no secret; it can be committed"
        text={mcpConfig(apiUrl)}
      />
      <DialogFooter>
        <DialogClose asChild>
          <Button size="lg" variant="primary">
            Done
          </Button>
        </DialogClose>
      </DialogFooter>
    </>
  );
}

function Snippet({ file, note, text }: { file: string; note: string; text: string }) {
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center gap-2 text-xs">
        <span className="font-mono text-foreground">{file}</span>
        <span className="text-faint">{note}</span>
        <span className="flex-1" />
        <Button
          size="sm"
          onClick={() => void copy(text).then((ok) => ok && toast.success(`${file} copied`))}
        >
          <Copy className="size-3" aria-hidden /> Copy
        </Button>
      </div>
      <pre className="m-0 max-h-48 overflow-auto rounded-md border border-border bg-panel px-2.5 py-2 font-mono text-[11px] leading-[17px] text-soft">
        {text}
      </pre>
    </div>
  );
}
