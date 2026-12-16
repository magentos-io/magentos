/**
 * Tests and reviews: how many agents test and review a change before it
 * merges, per organization, project, or repository. A lower scope can only ask
 * for more than it inherits, and the page shows where each value comes from.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useVerificationSettings } from "@/api/queries";
import { useScopeTarget } from "@/components/ScopeTarget";
import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/empty";
import { CARD, PAGE } from "@/components/ui/layout";
import type { VerificationSettings } from "@/gen/VerificationSettings";
import type { VerificationSettingsResponse } from "@/gen/VerificationSettingsResponse";

const FIELD =
  "h-9 w-20 rounded-[7px] border border-border-strong bg-surface px-2 text-sm text-foreground";

export function VerificationPage() {
  const target = useScopeTarget();
  const settings = useVerificationSettings(target.scope, target.scopeId);
  return (
    <div className={PAGE}>
      <p className="m-0 text-sm text-muted-foreground">
        Before a change merges, agents that opted in to the <code>test</code> and{" "}
        <code>review</code> roles check it. A lower scope can ask for more, never less.
      </p>
      {target.picker}
      {!target.allowed ? (
        <Empty>Verification is managed by an administrator.</Empty>
      ) : target.scopeId === null ? (
        <Empty>Pick what the settings belong to.</Empty>
      ) : settings.isPending ? (
        <Empty>Reading the settings…</Empty>
      ) : settings.isError ? (
        <Empty>The settings could not be read.</Empty>
      ) : (
        <Editor
          key={`${target.scope}:${target.scopeId}:${settings.data.own.version}`}
          scope={target.scope}
          scopeId={target.scopeId}
          own={settings.data.own}
          inherited={settings.data.effective.settings}
          from={settings.data.effective.from}
        />
      )}
    </div>
  );
}

function Editor({
  scope,
  scopeId,
  own,
  inherited,
  from,
}: {
  scope: VerificationSettingsResponse["scope"];
  scopeId: string;
  own: VerificationSettingsResponse;
  inherited: VerificationSettings;
  from: VerificationSettingsResponse[];
}) {
  const client = useQueryClient();
  const [draft, setDraft] = useState<VerificationSettings>(own.settings);
  const [failure, setFailure] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const set = <K extends keyof VerificationSettings>(key: K, value: VerificationSettings[K]) =>
    setDraft((current) => ({ ...current, [key]: value }));
  const agentsNeeded = Math.max(0, draft.quorum - draft.human_approvals);
  const unsatisfiable =
    draft.human_approvals > draft.quorum ||
    agentsNeeded > draft.agent_reviewers ||
    (draft.container_required && !draft.tests);
  const save = async () => {
    setSaving(true);
    setFailure(null);
    try {
      await api.put<VerificationSettingsResponse>(
        `/v1/verification/${scope}/${scopeId}`,
        draft,
        newIdempotencyKey("io.magentos.verification.set"),
      );
      await client.invalidateQueries({ queryKey: keys.verification(scope, scopeId) });
    } catch (error) {
      setFailure(error instanceof Error ? error.message : "The settings were not saved.");
    } finally {
      setSaving(false);
    }
  };
  const number = (label: string, key: "agent_reviewers" | "quorum" | "human_approvals") => (
    <label className="flex items-center justify-between gap-3 text-sm">
      <span>
        {label}
        {inherited[key] > 0 && scope !== "organization" && (
          <span className="ml-2 text-xs text-muted-foreground">in force: {inherited[key]}</span>
        )}
      </span>
      <input
        type="number"
        min={0}
        max={10}
        className={FIELD}
        value={draft[key]}
        onChange={(event) => set(key, Math.min(10, Math.max(0, Number(event.target.value))))}
      />
    </label>
  );
  return (
    <section className={`${CARD} flex max-w-xl flex-col gap-3 p-[18px]`}>
      {number("Agent reviewers to ask for", "agent_reviewers")}
      {number("Approvals needed (agents and operators)", "quorum")}
      {number("Of those, from operators", "human_approvals")}
      <p className="m-0 text-xs text-muted-foreground">
        A change needs {draft.quorum} approval(s): {draft.human_approvals} from operators and{" "}
        {agentsNeeded} from agents. Agents give theirs once they have the <b>Reviews changes</b>{" "}
        role, set on the Agents page; guardrails can ask for more of either kind.
      </p>
      <label className="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          checked={draft.tests}
          onChange={(event) => set("tests", event.target.checked)}
        />
        A passing test is needed (every check of the repository)
      </label>
      <label className="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          checked={draft.container_required}
          onChange={(event) => set("container_required", event.target.checked)}
        />
        The test must run in a fresh container
      </label>
      {from.length > 0 && (
        <p className="m-0 text-xs text-muted-foreground">
          Set by: {from.map((found) => `${found.scope} (v${found.version})`).join(", ")}. What is
          saved here can only add to what a wider scope asks.
        </p>
      )}
      {unsatisfiable && (
        <p role="alert" className="m-0 text-xs text-[#b4232a]">
          These numbers cannot be met: the approvals agents must give need that many reviewers, and
          a container needs tests.
        </p>
      )}
      {failure && (
        <p role="alert" className="m-0 text-xs text-[#b4232a]">
          {failure}
        </p>
      )}
      <div>
        <Button onClick={save} disabled={saving || unsatisfiable}>
          {saving ? "Saving…" : "Save"}
        </Button>
      </div>
    </section>
  );
}
