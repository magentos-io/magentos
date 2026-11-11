/**
 * Reads the unified diff of one file, as the Git host sends it, into lines a
 * screen can colour. It decides nothing: the host and the API own the diff.
 */

export type PatchLineKind = "hunk" | "added" | "removed" | "context" | "note";

export type PatchLine = {
  kind: PatchLineKind;
  /** The line as the host sent it, marker included. */
  text: string;
};

/** The lines of `patch`, in order. Hosts send hunks without file headers, so
 * a line is read by its first character alone. */
export function patchLines(patch: string): PatchLine[] {
  const lines = patch.split("\n");
  // A patch ends with a newline; that is not a line of its own.
  if (lines.at(-1) === "") lines.pop();
  return lines.map((text): PatchLine => {
    if (text.startsWith("@@")) return { kind: "hunk", text };
    if (text.startsWith("+")) return { kind: "added", text };
    if (text.startsWith("-")) return { kind: "removed", text };
    // "\ No newline at end of file".
    if (text.startsWith("\\")) return { kind: "note", text };
    return { kind: "context", text };
  });
}

/** Lines added and removed across `files`, from the counts the host gave. */
export function totals(files: { additions: number; deletions: number }[]): {
  additions: number;
  deletions: number;
} {
  return files.reduce(
    (sum, file) => ({
      additions: sum.additions + file.additions,
      deletions: sum.deletions + file.deletions,
    }),
    { additions: 0, deletions: 0 },
  );
}
