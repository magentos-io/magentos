/**
 * A person's own defaults: the flow a new task starts with and what to be
 * told about. They grant and limit nothing, so saving them needs no approval
 * (`PUT /v1/me/preferences`).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import type { DocumentResponse } from "@/gen/DocumentResponse";
import { DOCUMENT_SAVE } from "@/gen/ops";

const PREFERENCES = ["me", "preferences"] as const;

type Notify = { on_approval: boolean; on_decision: boolean; on_split_proposal: boolean };
type Preferences = {
  default_flow?: string | null;
  default_repository_id?: string | null;
  notify?: Partial<Notify>;
};

const TOLD_ABOUT: { key: keyof Notify; label: string }[] = [
  { key: "on_approval", label: "A flow waits for me to approve a step" },
  { key: "on_decision", label: "A feature brief has a decision for me" },
  { key: "on_split_proposal", label: "An agent proposed a split of my task" },
];

export function PreferencesCard() {
  const queryClient = useQueryClient();
  const saved = useQuery({
    queryKey: PREFERENCES,
    queryFn: ({ signal }) => api.get<DocumentResponse>("/v1/me/preferences", undefined, signal),
  });
  const [flow, setFlow] = useState("");
  const [notify, setNotify] = useState<Notify>({
    on_approval: false,
    on_decision: false,
    on_split_proposal: false,
  });
  const [intent, setIntent] = useState(() => newIdempotencyKey(DOCUMENT_SAVE.id));
  const document = (saved.data?.document ?? {}) as Preferences;

  // Start from what is saved, and again whenever another revision arrives.
  useEffect(() => {
    if (!saved.data) return;
    const current = saved.data.document as Preferences;
    setFlow(current.default_flow ?? "");
    setNotify({
      on_approval: current.notify?.on_approval ?? false,
      on_decision: current.notify?.on_decision ?? false,
      on_split_proposal: current.notify?.on_split_proposal ?? false,
    });
  }, [saved.data]);

  const save = useMutation({
    mutationFn: () =>
      api.put<DocumentResponse>(
        "/v1/me/preferences",
        {
          document: {
            ...document,
            default_flow: flow.trim() === "" ? null : flow.trim(),
            notify,
          },
          expected_revision: saved.data?.revision ?? 0,
        },
        intent,
      ),
    onSuccess: (next) => {
      toast.success(`Preferences saved (revision ${next.revision})`);
      setIntent(newIdempotencyKey(DOCUMENT_SAVE.id));
      queryClient.setQueryData(PREFERENCES, next);
    },
    onError: (error) => toast.error(describeError(error)),
  });

  return (
    <Card aria-label="My preferences">
      <CardHeader>
        <CardTitle>My preferences</CardTitle>
        <CardDescription>
          Your own layer: they grant and limit nothing, and only you can change them
        </CardDescription>
      </CardHeader>
      <div className="flex flex-col gap-3 px-3.5 py-3">
        <label className="flex flex-col gap-1 text-xs">
          <span className="text-faint">Flow a new task starts with</span>
          <Input
            aria-label="Default flow"
            placeholder="none"
            value={flow}
            maxLength={100}
            onChange={(event) => setFlow(event.target.value)}
          />
        </label>
        <div className="flex flex-col gap-2">
          <span className="text-xs text-faint">Tell me when</span>
          {TOLD_ABOUT.map(({ key, label }) => (
            <div key={key} className="flex items-center gap-2 text-xs">
              <Switch
                id={`notify-${key}`}
                aria-label={label}
                checked={notify[key]}
                onCheckedChange={(checked) => setNotify({ ...notify, [key]: checked })}
              />
              <label htmlFor={`notify-${key}`}>{label}</label>
            </div>
          ))}
        </div>
      </div>
      <div className="flex flex-wrap gap-2 border-t border-border px-3.5 py-3">
        <Button
          size="lg"
          disabled={saved.isPending || save.isPending}
          onClick={() => save.mutate()}
        >
          Save preferences
        </Button>
      </div>
    </Card>
  );
}
