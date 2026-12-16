/**
 * The actions of a task's page, ranked: the one the task's state calls for
 * comes first and alone in the accent color, editing stays in view, and the
 * rest waits in a menu, deleting last. A task asks one thing at a time: a
 * stuck lease to free, a change to decide, a failure to retry, or a working
 * agent to talk to.
 */

export type TaskAction = "release" | "review" | "requeue" | "talk" | "edit" | "delete";

export type TaskActionState = {
  /** The lease is held but no longer renewed. */
  stuck: boolean;
  /** An agent holds the lease and renews it. */
  live: boolean;
  /** The latest change still awaits a decision. */
  changeOpen: boolean;
  /** The task failed or is blocked, so it can go back to the queue. */
  requeueable: boolean;
  /** What the caller may do. */
  may: {
    release: boolean;
    review: boolean;
    requeue: boolean;
    talk: boolean;
    edit: boolean;
    delete: boolean;
  };
};

export type RankedTaskActions = {
  /** What the task's state calls for, if the caller may do it. */
  primary: TaskAction | null;
  /** In view beside it. */
  shown: TaskAction[];
  /** In the "More" menu, in order; `delete` is always last. */
  more: TaskAction[];
};

export function rankTaskActions(state: TaskActionState): RankedTaskActions {
  const { may } = state;
  const canRelease = may.release && (state.live || state.stuck);
  const canRequeue = may.requeue && state.requeueable;

  const primary: TaskAction | null =
    state.stuck && canRelease
      ? "release"
      : state.changeOpen && may.review
        ? "review"
        : canRequeue
          ? "requeue"
          : state.live && may.talk
            ? "talk"
            : null;

  const shown: TaskAction[] = may.edit ? ["edit"] : [];
  const more: TaskAction[] = [];
  if (canRelease && primary !== "release") more.push("release");
  if (canRequeue && primary !== "requeue") more.push("requeue");
  if (may.delete) more.push("delete");
  return { primary, shown, more };
}
