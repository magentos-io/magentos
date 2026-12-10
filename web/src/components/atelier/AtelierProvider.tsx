/**
 * What every agent of the project is doing, read once for the whole console:
 * the attempt stream, the drains, the tasks and the changes. The Atelier, the
 * Discussions, the board and the agent panel all read it from here, so the
 * console keeps one stream open whatever the screen.
 */
import { createContext, type ReactNode, useContext, useMemo, useState } from "react";
import { useAgentDrains, useAttemptActivity } from "@/api/attempts";
import { useChanges, useTasks } from "@/api/queries";
import { softOf, tintOf } from "@/components/agent/AgentCharacter";
import { type Activity, activityOf } from "@/domain/agents";
import {
  isWorking,
  needsYou,
  type Phase,
  type Progress,
  phaseLabel,
  phaseOf,
  progressOf,
  stepIndex,
} from "@/domain/atelier";
import { changeIsOpen } from "@/domain/status";
import type { AgentResponse } from "@/gen/AgentResponse";
import type { AttemptActivity } from "@/gen/AttemptActivity";
import type { ChangeResponse } from "@/gen/ChangeResponse";
import type { TaskListItem } from "@/gen/TaskListItem";
import { useNow } from "@/hooks/use-now";
import { ATTEMPT_WATCH } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

export type AgentView = {
  agent: AgentResponse;
  phase: Phase;
  label: string;
  activity: Activity;
  /** Its runner's last report, while it holds a lease and reports. */
  attempt: AttemptActivity | undefined;
  /** The task it holds or last proposed a change for. */
  task: TaskListItem | null;
  draining: boolean;
  step: number;
  progress: Progress;
  tint: string;
  soft: string;
};

export type Atelier = {
  views: AgentView[];
  /** Attempts of the project, as their runners report them; null until the stream answers. */
  attempts: AttemptActivity[] | null;
  streamError: string | null;
  watching: boolean;
  tasks: TaskListItem[];
  changes: ChangeResponse[];
  openChanges: ChangeResponse[];
  now: number;
  view: (agentId: string) => AgentView | undefined;
  /** The agent shown in the quick-look panel, if any. */
  selected: string | null;
  openAgent: (agentId: string | null) => void;
};

const AtelierContext = createContext<Atelier | null>(null);

export function useAtelier(): Atelier {
  const atelier = useContext(AtelierContext);
  if (!atelier) throw new Error("useAtelier outside AtelierProvider");
  return atelier;
}

export function AtelierProvider({ children }: { children: ReactNode }) {
  const { agents, projectId, can } = useWorkspace();
  const watching = can(ATTEMPT_WATCH);
  const now = useNow(5000);
  const { attempts: streamed, error: streamError } = useAttemptActivity(watching);
  const drains = useAgentDrains(watching);
  const tasks = useTasks(projectId);
  const changes = useChanges(projectId);
  const [selected, openAgent] = useState<string | null>(null);

  const value = useMemo<Atelier>(() => {
    const taskList = tasks.data?.tasks ?? [];
    const changeList = changes.data?.changes ?? [];
    const open = changeList.filter(changeIsOpen);
    const attempts = streamed?.filter((attempt) => attempt.project_id === projectId) ?? null;
    const draining = new Set(drains.data?.agents ?? []);
    const byTask = new Map(taskList.map((task) => [task.id, task]));
    const views = agents.map((agent): AgentView => {
      const activity = activityOf(agent, taskList, open, now);
      const attempt = attempts?.find((candidate) => candidate.agent_id === agent.id);
      const drains = draining.has(agent.id);
      const phase = phaseOf(agent, activity, attempt, drains);
      const task =
        (attempt && byTask.get(attempt.task_id)) ??
        ("task" in activity ? activity.task : null) ??
        ("change" in activity ? (byTask.get(activity.change.task_id) ?? null) : null);
      return {
        agent,
        phase,
        label: phaseLabel(phase, drains),
        activity,
        attempt,
        task,
        draining: drains,
        step: stepIndex(phase, attempt),
        progress: progressOf(agent.id, changeList),
        tint: tintOf(agent.id),
        soft: softOf(agent.id),
      };
    });
    // Who needs a hand first, then who works, then the rest.
    const rank = (view: AgentView) =>
      needsYou(view.phase) ? 0 : isWorking(view.phase) ? 1 : view.phase === "finished" ? 2 : 3;
    views.sort((a, b) => rank(a) - rank(b) || a.agent.name.localeCompare(b.agent.name));
    return {
      views,
      attempts,
      streamError,
      watching,
      tasks: taskList,
      changes: changeList,
      openChanges: open,
      now,
      view: (agentId) => views.find((view) => view.agent.id === agentId),
      selected,
      openAgent,
    };
  }, [
    selected,
    agents,
    projectId,
    streamed,
    streamError,
    drains.data,
    tasks.data,
    changes.data,
    now,
    watching,
  ]);

  return <AtelierContext.Provider value={value}>{children}</AtelierContext.Provider>;
}
