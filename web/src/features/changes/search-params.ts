/** The filters of the Changes screen, as `?status=` names them. The router
 * accepts only these, so a filter added here is a filter the URL keeps. */
export const CHANGE_FILTERS = ["open", "stale", "integrated", "rejected", "all"] as const;
export type ChangeFilter = (typeof CHANGE_FILTERS)[number];
