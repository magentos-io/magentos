/** Paths, refs, and remotes of the code browser. Pure: no React, no network. */

/** A step of a breadcrumb: its name and the path that leads to it. */
export type Crumb = { name: string; path: string };

/** `src/api/mod.rs` → `src`, `src/api`: every directory above the last name,
 * plus the name itself. The empty path is the repository root and has none. */
export function crumbs(path: string): Crumb[] {
  const names = path.split("/").filter(Boolean);
  return names.map((name, index) => ({ name, path: names.slice(0, index + 1).join("/") }));
}

/** The directory that holds `path`: `src/api/mod.rs` → `src/api`. */
export function parentPath(path: string): string {
  const cut = path.lastIndexOf("/");
  return cut < 0 ? "" : path.slice(0, cut);
}

/** `src` and `lib.rs` → `src/lib.rs`; the root has an empty name. */
export function joinPath(directory: string, name: string): string {
  return directory ? `${directory}/${name}` : name;
}

/** `1.2 KB`, `3.4 MB`: sizes as the file list shows them. */
export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

/** A full commit SHA: 40 hex digits, or 64 for a SHA-256 repository. The API
 * takes one as it is and resolves anything else as a branch. */
export function isCommitSha(ref: string | undefined): boolean {
  return ref !== undefined && /^([0-9a-f]{40}|[0-9a-f]{64})$/i.test(ref);
}

/** The lines of a file as the viewer numbers them. A final line break ends
 * the last line; it does not start another. */
export function fileLines(text: string): string[] {
  if (text === "") return [];
  const lines = text.split(/\r\n|\n/);
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/** Normalizes a Git remote for comparison: `https://github.com/Acme/App.git/`
 * and `https://github.com/acme/app` name the same repository. */
export function remoteKey(remote: string): string {
  return remote
    .trim()
    .toLowerCase()
    .replace(/\/+$/, "")
    .replace(/\.git$/, "");
}

/** The clone URL of a repository the host listed by its web address, or null
 * when the host gave none. */
export function remoteOf(webUrl: string | null): string | null {
  if (!webUrl) return null;
  const trimmed = webUrl.replace(/\/+$/, "");
  return trimmed.endsWith(".git") ? trimmed : `${trimmed}.git`;
}

/** `refs/heads/main` → `main`. */
export function branchName(ref: string): string {
  return ref.replace(/^refs\/heads\//, "");
}

/** Whether `url` is safe to send the browser to: an `http` or `https`
 * address, never `javascript:` or `data:`. The API names the provider's page
 * the operator must open to authorize, and the console follows it blindly
 * otherwise. */
export function isWebUrl(url: string): boolean {
  try {
    const { protocol } = new URL(url);
    return protocol === "https:" || protocol === "http:";
  } catch {
    return false;
  }
}
