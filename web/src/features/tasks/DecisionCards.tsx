/**
 * What waits for a person on a task: the step of its flow that asks for an
 * approval, and the splits agents proposed. Each is one decision with one
 * button, under a key made when the person commits to it.
 *
 * Approving a step is `POST /v1/tasks/{task}/flow/approve`; answering a split
 * is `POST /v1/tasks/{task}/split-proposals/{id}/answer`, which creates the
 * subtasks when accepted. Nothing here decides for a person: an agent only
 * proposes.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { ApiError, api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import type { FlowRunResponse } from "@/gen/FlowRunResponse";
import type { ListSplitProposalsResponse } from "@/gen/ListSplitProposalsResponse";
import { FLOW_APPROVE, TASK_SPLIT_ANSWER } from "@/gen/ops";
import type { SplitProposalResponse } from "@/gen/SplitProposalResponse";
import { useWorkspace } from "@/workspace/context";

const flowKey = (task: string) => ["flow-run", task] as const;
const splitKey = (task: string) => ["split-proposals", task] as const;

/** The flow run of a task, or `null` when it has none. */
function useFlowRun(task: string) {
  return useQuery({
    queryKey: flowKey(task),
    queryFn: async ({ signal }) => {
      try {
        return await api.get<FlowRunResponse>(`/v1/tasks/${task}/flow`, undefined, signal);
      } catch (error) {
        if (error instanceof ApiError && error.code === "NOT_FOUND") return null;
        throw error;
      }
    },
    enabled: task !== "",
  });
}

function useSplitProposals(task: string) {
  return useQuery({
    queryKey: splitKey(task),
    queryFn: ({ signal }) =>
      api.get<ListSplitProposalsResponse>(`/v1/tasks/${task}/split-proposals`, undefined, signal),
    enabled: task !== "",
  });
}

/** The step a flow waits for, with the button that approves it. */
export function FlowCard({ taskId }: { taskId: string }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const run = useFlowRun(taskId);
  const [intent, setIntent] = useState(() => newIdempotencyKey(FLOW_APPROVE.id));
  const approve = useMutation({
    mutationFn: () => api.post<FlowRunResponse>(`/v1/tasks/${taskId}/flow/approve`, {}, intent),
    onSuccess: (next) => {
      toast.success(`Approved; the flow moves to ${next.step_id}`);
      setIntent(newIdempotencyKey(FLOW_APPROVE.id));
      void queryClient.invalidateQueries({ queryKey: flowKey(taskId) });
      void queryClient.invalidateQueries({ queryKey: keys.task(taskId) });
    },
  });
  const flow = run.data;
  if (!flow) return null;
  const waiting = flow.status === "waiting_approval";
  return (
    <Card aria-label="Flow">
      <CardHeader>
        <CardTitle>Flow {flow.flow}</CardTitle>
        <CardDescription>
          step {flow.step + 1}: {flow.step_id} · {flow.status.replace("_", " ")}
        </CardDescription>
      </CardHeader>
      {waiting && (
        <div className="flex flex-col gap-2 px-3.5 py-3">
          <p className="m-0 text-[13px] leading-5">
            The step <strong>{flow.step_id}</strong> asks for a person's approval before it starts.
          </p>
          {offers(FLOW_APPROVE) ? (
            <div className="flex items-center gap-3">
              <Button
                variant="primary"
                disabled={approve.isPending}
                onClick={() => approve.mutate()}
              >
                Approve step
              </Button>
              {approve.error && (
                <span className="text-xs text-status-failed">{describeError(approve.error)}</span>
              )}
            </div>
          ) : (
            <p className="m-0 text-xs text-muted-foreground">
              Someone who may create tasks here approves it.
            </p>
          )}
        </div>
      )}
    </Card>
  );
}

function ProposalRow({ taskId, proposal }: { taskId: string; proposal: SplitProposalResponse }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const [intent, setIntent] = useState(() => newIdempotencyKey(TASK_SPLIT_ANSWER.id));
  const answer = useMutation({
    mutationFn: (accept: boolean) =>
      api.post<SplitProposalResponse>(
        `/v1/tasks/${taskId}/split-proposals/${proposal.id}/answer`,
        { accept },
        intent,
      ),
    onSuccess: (done) => {
      toast.success(done.status === "accepted" ? "Split accepted" : "Split rejected");
      setIntent(newIdempotencyKey(TASK_SPLIT_ANSWER.id));
      void queryClient.invalidateQueries({ queryKey: splitKey(taskId) });
      void queryClient.invalidateQueries({ queryKey: keys.task(taskId) });
    },
  });
  return (
    <div className="flex flex-col gap-2 border-b border-row px-3.5 py-3 last:border-b-0">
      <p className="m-0 text-[13px]">
        An agent proposes {proposal.subtasks.length} subtask
        {proposal.subtasks.length === 1 ? "" : "s"}
        {proposal.reason ? `: ${proposal.reason}` : "."}
      </p>
      <ol className="m-0 flex flex-col gap-0.5 pl-5 text-[13px]">
        {proposal.subtasks.map((subtask, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: the list never changes and its order is the plan: dependencies name positions
          <li key={`${index}-${subtask.title}`}>
            {subtask.title}
            {subtask.depends_on && subtask.depends_on.length > 0 && (
              <span className="text-xs text-muted-foreground">
                {" "}
                · after {subtask.depends_on.map((position) => position + 1).join(", ")}
              </span>
            )}
          </li>
        ))}
      </ol>
      {offers(TASK_SPLIT_ANSWER) ? (
        <div className="flex items-center gap-2">
          <Button variant="primary" disabled={answer.isPending} onClick={() => answer.mutate(true)}>
            Create the subtasks
          </Button>
          <Button disabled={answer.isPending} onClick={() => answer.mutate(false)}>
            Reject
          </Button>
          {answer.error && (
            <span className="text-xs text-status-failed">{describeError(answer.error)}</span>
          )}
        </div>
      ) : (
        <p className="m-0 text-xs text-muted-foreground">
          Someone who may create tasks here answers it.
        </p>
      )}
    </div>
  );
}

/** The splits agents proposed that still wait for an answer. */
export function SplitProposalCard({ taskId }: { taskId: string }) {
  const proposals = useSplitProposals(taskId);
  const pending = (proposals.data?.proposals ?? []).filter(
    (proposal) => proposal.status === "pending",
  );
  if (pending.length === 0) return null;
  return (
    <Card aria-label="Proposed split">
      <CardHeader>
        <CardTitle>Proposed split</CardTitle>
        <CardDescription>nothing is created until a person accepts it</CardDescription>
      </CardHeader>
      {pending.map((proposal) => (
        <ProposalRow key={proposal.id} taskId={taskId} proposal={proposal} />
      ))}
    </Card>
  );
}
