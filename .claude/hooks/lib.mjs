// Shared by the Claude Code hooks of this repository. See docs/AGENT_HARNESS.md.

import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The repository root, found from this file so the hook works from any cwd. */
export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

/** The hook's input: Claude Code sends one JSON object on stdin. */
export function readInput() {
  try {
    return JSON.parse(readFileSync(0, "utf8"));
  } catch {
    return {};
  }
}

/** A path relative to the repository root, with forward slashes. */
export function relative(file) {
  if (!file) return "";
  const absolute = path.isAbsolute(file) ? file : path.join(ROOT, file);
  return path.relative(ROOT, absolute).split(path.sep).join("/");
}

/** Runs `git` in the repository; returns stdout, or null when git fails. */
export function git(args) {
  const result = spawnSync("git", args, { cwd: ROOT, encoding: "utf8" });
  return result.status === 0 ? result.stdout : null;
}

/** Prints a hook's JSON answer and exits. */
export function answer(output) {
  process.stdout.write(JSON.stringify(output));
  process.exit(0);
}
