// SessionStart and Stop hook: an agent cannot finish a turn on red checks.
//
//   node stop-checks.mjs baseline   at session start, remembers which files were
//                                   already dirty, so the developer's own pending
//                                   work is not blamed on the agent
//   node stop-checks.mjs check      when the agent stops, checks what changed since:
//                                   cargo fmt, clippy on the touched crates, and the
//                                   web console's lint and typecheck
//
// The tests are not run here: they need PostgreSQL and minutes. `cargo xtask
// check` runs everything; CI is the final judge. Set MAGENTOS_SKIP_STOP_CHECKS=1
// to switch this hook off for a session.

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

import { ROOT, answer, git, readInput } from "./lib.mjs";

/** After this many refusals in a row the agent may stop, with a warning. */
const MAX_BLOCKS = 3;
const TAIL_LINES = 80;

const mode = process.argv[2];
const input = readInput();
const stateFile = path.join(os.tmpdir(), "magentos-claude-hooks", `${input.session_id ?? "unknown"}.json`);

function loadState() {
  try {
    return JSON.parse(readFileSync(stateFile, "utf8"));
  } catch {
    return null;
  }
}

function saveState(state) {
  mkdirSync(path.dirname(stateFile), { recursive: true });
  writeFileSync(stateFile, JSON.stringify(state));
}

/** Each dirty or untracked file, with its modification time. */
function snapshot() {
  const status = git(["status", "--porcelain=v1", "-z", "--untracked-files=all"]) ?? "";
  const entries = status.split("\0");
  const files = {};
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    if (entry.length < 4) continue;
    const code = entry.slice(0, 2);
    files[entry.slice(3)] = mtime(entry.slice(3));
    if (code.startsWith("R") || code.startsWith("C")) i++; // the original path follows
  }
  return files;
}

function mtime(file) {
  const absolute = path.join(ROOT, file);
  return existsSync(absolute) ? statSync(absolute).mtimeMs : "deleted";
}

function run(label, command, args, cwd = ROOT) {
  const result = spawnSync(command, args, {
    cwd,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    shell: process.platform === "win32" && command === "npm",
    env: { ...process.env, CARGO_TERM_COLOR: "never", FORCE_COLOR: "0", NO_COLOR: "1" },
  });
  const output = `${result.stdout ?? ""}${result.stderr ?? ""}`.replace(/\u001b\[[0-9;]*m/g, "").trim();
  return { label, ok: result.status === 0, output };
}

/** The checks that cover `files`, cheapest first. */
function plan(files) {
  const rust = files.filter((file) => /\.rs$|(^|\/)Cargo\.(toml|lock)$|^clippy\.toml$|^\.cargo\//.test(file));
  const web = files.filter((file) => file.startsWith("web/") && !file.startsWith("web/dist/"));
  const steps = [];
  if (rust.length > 0) {
    // A crate's folder is its package name: crates/<layer>/<package>/… or xtask/….
    const packageOf = (file) =>
      file.startsWith("crates/") ? file.split("/")[2] : file.startsWith("xtask/") ? "xtask" : undefined;
    const workspace = rust.some((file) => packageOf(file) === undefined);
    const crates = [...new Set(rust.map(packageOf).filter(Boolean))];
    steps.push(["cargo fmt --check", "cargo", ["fmt", "--check"]]);
    const select = workspace ? ["--workspace"] : crates.flatMap((name) => ["--package", name]);
    steps.push([`cargo clippy ${select.join(" ")}`, "cargo", ["clippy", ...select, "--all-targets", "--", "-D", "warnings"]]);
    if (workspace || crates.includes("magentos-cli") || crates.includes("magentos-tui")) {
      steps.push(["cargo clippy (tui feature)", "cargo", ["clippy", "--package", "magentos-cli", "--features", "tui", "--all-targets", "--", "-D", "warnings"]]);
    }
    if (workspace || crates.includes("magentos-api")) {
      steps.push(["cargo clippy (console feature)", "cargo", ["clippy", "--package", "magentos-api", "--features", "console", "--all-targets", "--", "-D", "warnings"]]);
    }
  }
  if (web.length > 0 && existsSync(path.join(ROOT, "web", "node_modules"))) {
    steps.push(["web: npm run lint", "npm", ["run", "lint"], path.join(ROOT, "web")]);
    steps.push(["web: npm run typecheck", "npm", ["run", "typecheck"], path.join(ROOT, "web")]);
  }
  return steps;
}

function tail(text) {
  const lines = text.split(/\r?\n/);
  return lines.slice(-TAIL_LINES).join("\n");
}

if (mode === "baseline") {
  saveState({ baseline: snapshot(), blocks: 0 });
  process.exit(0);
}

if (mode !== "check" || process.env.MAGENTOS_SKIP_STOP_CHECKS === "1") process.exit(0);

// Without a baseline (the hook was installed mid-session), every dirty file counts.
const state = loadState() ?? { baseline: {}, blocks: 0 };
const current = snapshot();
const changed = Object.keys(current).filter((file) => state.baseline[file] !== current[file]);
const steps = plan(changed);
if (steps.length === 0) process.exit(0);

const failed = [];
const passed = [];
for (const [label, command, args, cwd] of steps) {
  const result = run(label, command, args, cwd);
  (result.ok ? passed : failed).push(result);
  if (!result.ok) break; // later checks would mostly repeat the same error
}

if (failed.length === 0) {
  saveState({ baseline: current, blocks: 0 });
  answer({ systemMessage: `Stop checks passed: ${passed.map((step) => step.label).join(", ")}` });
}

const blocks = (state.blocks ?? 0) + 1;
saveState({ ...state, blocks });
const [failure] = failed;
const hint = failure.label === "cargo fmt --check" ? "Run `cargo fmt`, then stop again." : "Fix it, then stop again.";
if (blocks > MAX_BLOCKS) {
  saveState({ ...state, blocks: 0 });
  answer({
    systemMessage:
      `Stop checks still fail after ${MAX_BLOCKS} attempts (${failure.label}); stopping anyway. ` +
      "Run `cargo xtask check` before committing.",
  });
}
answer({
  decision: "block",
  reason: `\`${failure.label}\` fails on the files changed in this session. ${hint}\n\n${tail(failure.output)}`,
});
