/**
 * Name rules of environments and variables, as the API checks them
 * (docs/SECRETS.md), so the form can say why before sending.
 */
import { secretNameProblem } from "./project-settings";

/** Why `name` is not an environment name, or null when it is: 1 to 63
 * lower-case letters, digits, or `-`, starting with a letter. */
export function environmentNameProblem(name: string): string | null {
  if (!/^[a-z][a-z0-9-]{0,62}$/.test(name)) {
    return "Lower-case letters, digits, and -, starting with a letter (63 at most).";
  }
  return null;
}

/** A variable becomes an environment variable like a secret: same name rules. */
export function variableNameProblem(name: string): string | null {
  return secretNameProblem(name);
}
