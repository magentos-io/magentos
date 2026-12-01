/**
 * What the project settings screen checks before it sends anything. The API
 * checks the same rules (magentos-contracts); the screen checks them first so
 * a form says what is wrong while it is being typed.
 */
import type { ConnectionResponse } from "@/gen/ConnectionResponse";
import type { ProjectResponse } from "@/gen/ProjectResponse";
import type { ResourceTreeNode } from "@/gen/ResourceTreeNode";
import type { SecretResponse } from "@/gen/SecretResponse";

/** The connections a repository of `project` may use: the project's own and
 * its direct owner's, the rule the API applies (`409 CONFLICT` otherwise). */
export function eligibleConnections(
  connections: readonly ConnectionResponse[],
  project: ProjectResponse,
): ConnectionResponse[] {
  return connections.filter(
    ({ owner }) =>
      (owner.owner_type === "project" && owner.owner_id === project.id) ||
      (project.owner !== null &&
        owner.owner_type === project.owner.owner_type &&
        owner.owner_id === project.owner.owner_id),
  );
}

/** How many of each kind a resource tree holds below its root, such as
 * `{ repository: 2, task: 11 }`: what deleting the root removes. */
export function descendantCounts(root: ResourceTreeNode): Partial<Record<string, number>> {
  const counts: Partial<Record<string, number>> = {};
  const walk = (node: ResourceTreeNode) => {
    for (const child of node.children) {
      counts[child.resource] = (counts[child.resource] ?? 0) + 1;
      walk(child);
    }
  };
  walk(root);
  return counts;
}

/** Bounds of `max_lease_seconds`: `MIN_MAX_LEASE_SECONDS` and `MAX_MAX_LEASE_SECONDS`. */
export const LEASE_SECONDS = { min: 60, max: 1800 } as const;

/** Most approvals a repository may ask for: `MAX_REQUIRED_APPROVALS`. */
export const MAX_REQUIRED_APPROVALS = 10;

/** Every value `required_approvals` may take, from none to the most. */
export const APPROVAL_CHOICES: readonly number[] = Array.from(
  { length: MAX_REQUIRED_APPROVALS + 1 },
  (_, n) => n,
);

export const MERGE_METHODS = ["merge", "squash", "rebase"] as const;
export type MergeMethod = (typeof MERGE_METHODS)[number];

/** Why `text` is not a lease cap the API accepts, or null when it is. */
export function leaseSecondsProblem(text: string): string | null {
  const value = Number(text.trim());
  if (!text.trim() || !Number.isInteger(value)) return "A whole number of seconds.";
  if (value < LEASE_SECONDS.min || value > LEASE_SECONDS.max) {
    return `Between ${LEASE_SECONDS.min} and ${LEASE_SECONDS.max} seconds.`;
  }
  return null;
}

/** Why `name` is not a resource name the API accepts, or null when it is. */
export function nameProblem(name: string): string | null {
  if (!name.trim()) return "A name is required.";
  // biome-ignore lint/suspicious/noControlCharactersInRegex: control characters are what it rejects.
  if ([...name].length > 200 || /[\u0000-\u001f\u007f-\u009f]/.test(name)) {
    return "At most 200 printable characters.";
  }
  return null;
}

const RESERVED_NAMES = ["PATH", "HOME", "SHELL", "USER", "PWD", "TMPDIR"];
const RESERVED_PREFIXES = ["MAGENTOS_", "LD_", "DYLD_", "GIT_"];

/** Why `name` is not a secret name the API accepts, or null when it is:
 * an upper-case environment variable no process of the runner depends on. */
export function secretNameProblem(name: string): string | null {
  if (!/^[A-Z_][A-Z0-9_]{0,127}$/.test(name)) {
    return "Upper-case letters, digits, and _, not starting with a digit.";
  }
  if (RESERVED_NAMES.includes(name)) return `${name} belongs to the runner.`;
  const prefix = RESERVED_PREFIXES.find((candidate) => name.startsWith(candidate));
  if (prefix) return `Names starting with ${prefix} are reserved.`;
  return null;
}

/** A secret as the project's agents receive it: the project's own, or one
 * its owner holds that no project secret of the same name hides. */
export type EffectiveSecret = SecretResponse & { inherited: boolean };

/** The project's secrets, then the owner's it does not override, by name. */
export function effectiveSecrets(
  own: readonly SecretResponse[],
  owner: readonly SecretResponse[],
): EffectiveSecret[] {
  const names = new Set(own.map((secret) => secret.name));
  return [
    ...own.map((secret) => ({ ...secret, inherited: false })),
    ...owner
      .filter((secret) => !names.has(secret.name))
      .map((secret) => ({ ...secret, inherited: true })),
  ].sort((a, b) => a.name.localeCompare(b.name));
}

/** The names of `owner`'s secrets that a project's own secret hides from its agents. */
export function overriddenNames(
  own: readonly SecretResponse[],
  owner: readonly SecretResponse[],
): string[] {
  const names = new Set(owner.map((secret) => secret.name));
  return own
    .filter((secret) => names.has(secret.name))
    .map((secret) => secret.name)
    .sort();
}
