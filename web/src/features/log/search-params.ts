/** The actor kinds the Change log screen filters by, as `?actor=` names
 * them. The router accepts only these, so a kind added here is one the URL
 * keeps. */
export const ACTOR_FILTERS = ["any", "agent", "operator", "worker", "user"] as const;
export type ActorFilter = (typeof ACTOR_FILTERS)[number];
