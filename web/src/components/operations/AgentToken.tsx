/**
 * What issuing an agent token takes and hands back, shared by the Agents
 * screen and the setup wizard: the call to the identity service, and the
 * files to paste, shown once since Magentos keeps only the token's hash.
 */
import { Copy } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError, api } from "@/api/client";
import { Button } from "@/components/ui/button";
import type { EnrolledFile } from "@/domain/enroll";
import type { AgentTokenResponse } from "@/gen/AgentTokenResponse";
import { copy } from "@/lib/clipboard";
import { cn } from "@/lib/utils";

/** How long to wait for the identity service to learn of a new agent. */
const AGENT_KNOWN_WITHIN_MS = 20_000;

/**
 * Issues a key at the identity service. It learns of a new agent from the
 * control plane's events, seconds after it was created, and answers
 * `AGENT_UNKNOWN` until then: retry under the same idempotency key.
 */
export async function issueKey(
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

const copyFile = (file: string, text: string) =>
  void copy(text).then((ok) => ok && toast.success(`${file} copied`));

/** One file to paste, with its name, what it holds, and a copy button. */
export function Snippet({ file, note, text }: { file: string; note: string; text: string }) {
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center gap-2 text-xs">
        <span className="font-mono text-foreground">{file}</span>
        <span className="text-faint">{note}</span>
        <span className="flex-1" />
        <Button size="sm" onClick={() => copyFile(file, text)}>
          <Copy className="size-3" aria-hidden /> Copy
        </Button>
      </div>
      <pre className="m-0 max-h-48 overflow-auto rounded-md border border-border bg-panel px-2.5 py-2 font-mono text-[11px] leading-[17px] text-soft">
        {text}
      </pre>
    </div>
  );
}

/** Several files to paste, one tab each, the token's file first. */
export function FileTabs({ files }: { files: readonly EnrolledFile[] }) {
  const [shown, setShown] = useState(0);
  const file = files[shown] ?? files[0];
  if (!file) return null;
  return (
    <div className="overflow-hidden rounded-lg border border-border-strong">
      <div className="flex items-center justify-between gap-2 border-b border-border bg-surface-2 py-1 pr-1.5 pl-1">
        <div role="tablist" aria-label="Files to paste" className="flex min-w-0 gap-0.5">
          {files.map((each, index) => (
            <button
              key={each.path}
              type="button"
              role="tab"
              aria-selected={index === shown}
              onClick={() => setShown(index)}
              className={cn(
                "h-7 cursor-pointer truncate rounded-md border-0 bg-transparent px-2.5 font-mono text-[11.5px] text-muted-foreground",
                index === shown && "bg-surface font-semibold text-foreground",
              )}
            >
              {each.path.split("/").pop()}
            </button>
          ))}
        </div>
        <Button size="sm" onClick={() => copyFile(file.path, file.text)}>
          <Copy className="size-3" aria-hidden /> Copy
        </Button>
      </div>
      <div role="tabpanel" className="flex flex-col">
        <p className="m-0 border-b border-border px-3 py-1.5 font-mono text-[11px] text-faint">
          {file.path} · {file.note}
        </p>
        <pre className="m-0 max-h-60 overflow-auto bg-panel px-3 py-2.5 font-mono text-[11.5px] leading-[18px] text-soft">
          {file.text}
        </pre>
      </div>
    </div>
  );
}
