/** The tabs of the Task screen, as `?tab=` names them. The router accepts
 * only these, so a tab added here is a tab the URL keeps. */
export const TASK_TABS = ["changes", "history", "diff", "insights", "logs"] as const;
export type TaskTab = (typeof TASK_TABS)[number];
