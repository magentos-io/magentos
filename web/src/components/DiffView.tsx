import { describeError } from "@/api/client";
import { useChangeDiff } from "@/api/queries";
import { Empty } from "@/components/ui/empty";
import { type PatchLineKind, patchLines, totals } from "@/domain/diff";
import { shortSha } from "@/domain/format";
import type { ChangedFileResponse } from "@/gen/ChangedFileResponse";
import { cn } from "@/lib/utils";

const LINE: Record<PatchLineKind, string> = {
  hunk: "bg-surface text-faint",
  added: "bg-status-done/10 text-status-done",
  removed: "bg-destructive/10 text-destructive",
  context: "text-soft",
  note: "text-faint italic",
};

/** Files with more lines than this start closed, so one huge file does not
 * push the others out of sight. */
const OPEN_UP_TO = 400;

/**
 * What a change does to its base: its commits, then each file's patch, as the
 * Git host compares them. The API asks the host, so this can fail while the
 * rest of the screen works.
 */
export function DiffView({ changeId }: { changeId: string }) {
  const diff = useChangeDiff(changeId);

  if (diff.isPending) return <Empty>Asking the Git host for the diff…</Empty>;
  if (diff.isError) {
    return (
      <Empty>
        <span role="alert">No diff: {describeError(diff.error)}</span>
      </Empty>
    );
  }

  const { commits, files, truncated, base_sha, result_sha } = diff.data;
  const { additions, deletions } = totals(files);

  return (
    <div className="flex flex-col">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-row px-3.5 py-2.5 text-xs text-muted-foreground">
        <span className="font-mono">
          {shortSha(base_sha)} → {shortSha(result_sha)}
        </span>
        <span>
          {commits.length} commit{commits.length === 1 ? "" : "s"} · {files.length} file
          {files.length === 1 ? "" : "s"}
        </span>
        <span className="font-mono">
          <span className="text-status-done">+{additions}</span>{" "}
          <span className="text-destructive">−{deletions}</span>
        </span>
      </div>

      {commits.length > 0 && (
        <ul className="m-0 flex list-none flex-col gap-1 border-b border-row px-3.5 py-2.5 text-xs">
          {commits.map((commit) => (
            <li key={commit.sha} className="grid grid-cols-[64px_1fr_auto] items-baseline gap-2.5">
              <span className="font-mono text-faint">{shortSha(commit.sha)}</span>
              <span className="truncate text-foreground">{commit.summary}</span>
              {commit.author && <span className="text-muted-foreground">{commit.author}</span>}
            </li>
          ))}
        </ul>
      )}

      {files.length === 0 && <Empty>This change touches no file.</Empty>}
      {files.map((file) => (
        // A diff names each path once, a renamed file by its new one.
        <FileDiff key={file.path} file={file} />
      ))}

      {truncated && (
        <p className="m-0 px-3.5 py-2.5 text-[11px] text-status-stale">
          The change is too large: the Git host left files out. Review the rest on the host.
        </p>
      )}
    </div>
  );
}

function FileDiff({ file }: { file: ChangedFileResponse }) {
  const lines = file.patch === null ? [] : patchLines(file.patch);
  return (
    <details
      open={lines.length <= OPEN_UP_TO}
      className="border-b border-row last:border-b-0 [&[open]>summary]:border-b [&[open]>summary]:border-row"
    >
      <summary className="flex min-h-9 cursor-pointer items-center gap-2.5 px-3.5 py-1.5 text-xs hover:bg-hover">
        <span className="min-w-0 truncate font-mono text-foreground">{file.path}</span>
        <span className="rounded-full border border-border-strong px-2 text-[11px] leading-5 text-muted-foreground">
          {file.status}
        </span>
        <span className="flex-1" />
        <span className="font-mono">
          <span className="text-status-done">+{file.additions}</span>{" "}
          <span className="text-destructive">−{file.deletions}</span>
        </span>
      </summary>
      {file.patch === null ? (
        <p className="m-0 px-3.5 py-2.5 text-xs text-muted-foreground">
          No patch: the host left it out, as for a binary or a very large file.
        </p>
      ) : (
        <pre className="m-0 overflow-x-auto py-1 font-mono text-xs leading-[18px]">
          {lines.map((line, index) => (
            <div
              // A patch has no stable line identity; its order is fixed.
              // biome-ignore lint/suspicious/noArrayIndexKey: lines never reorder
              key={index}
              className={cn("min-w-max px-3.5 whitespace-pre", LINE[line.kind])}
            >
              {line.text || " "}
            </div>
          ))}
        </pre>
      )}
    </details>
  );
}
