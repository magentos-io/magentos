import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useVirtualizer } from "@tanstack/react-virtual";
import { File, FileSymlink, Folder, FolderGit2, RefreshCw } from "lucide-react";
import { type FormEvent, useRef, useState } from "react";
import { toast } from "sonner";
import { describeError } from "@/api/client";
import { useCodeFile, useCodeTree, useRepositories } from "@/api/queries";
import { Button } from "@/components/ui/button";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Empty } from "@/components/ui/empty";
import { Input, Select } from "@/components/ui/input";
import { branchName, crumbs, fileLines, formatSize, isCommitSha, parentPath } from "@/domain/code";
import { shortSha } from "@/domain/format";
import type { CodeEntryResponse } from "@/gen/CodeEntryResponse";
import type { CodeFileResponse } from "@/gen/CodeFileResponse";
import { copy } from "@/lib/clipboard";
import { cn } from "@/lib/utils";
import { CODE_READ } from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

const LINE_HEIGHT = 20;

/**
 * A repository's code, read from its Git host through the API: nothing is
 * cloned or stored. The first read resolves the branch to a commit, and every
 * click after it reads that commit, so the files shown belong to one tree.
 */
export function CodePage() {
  const { can, projectId } = useWorkspace();
  const search = useSearch({ from: "/code" });
  const navigate = useNavigate({ from: "/code" });
  const repositories = useRepositories(projectId);

  const browsable = (repositories.data?.repositories ?? []).filter((repo) => repo.connection_id);
  const repository = browsable.find((repo) => repo.id === search.repo) ?? browsable[0] ?? null;
  const dir = search.dir ?? "";

  // The commit every read uses: the one browsing pinned, or the one asked for.
  const requested = search.at ?? search.ref;
  const tree = useCodeTree(repository?.id ?? null, requested, dir);
  const pinned = search.at ?? (isCommitSha(search.ref) ? search.ref : tree.data?.commit_sha);
  // Wait for the pin: a file read before it could come from a newer commit.
  const file = useCodeFile(repository?.id ?? null, pinned, pinned ? (search.file ?? null) : null);

  if (!can(CODE_READ)) {
    return (
      <div className="px-[22px] py-6">
        <Empty>Reading code needs the operator token.</Empty>
      </div>
    );
  }

  const go = (next: Partial<typeof search>) =>
    void navigate({ search: (prev) => ({ ...prev, at: pinned, ...next }) });
  const open = (entry: CodeEntryResponse) => {
    if (entry.kind === "directory") go({ dir: entry.path, file: undefined });
    else if (entry.kind === "file") go({ file: entry.path });
  };

  return (
    <div className="flex flex-col gap-4 px-[22px] pt-[18px] pb-8">
      <div className="flex flex-wrap items-center gap-2.5">
        <h1 className="m-0 text-lg font-semibold tracking-[-0.01em]">Code</h1>
        <span className="text-xs text-muted-foreground">read from the Git host, at one commit</span>
      </div>

      {repositories.isPending ? (
        <Empty>Loading repositories…</Empty>
      ) : repository === null ? (
        <Card aria-label="No repository">
          <Empty>
            No repository of this project has a connection to its Git host.{" "}
            <Link to="/connections" className="text-foreground underline">
              Connect GitHub
            </Link>{" "}
            and register one.
          </Empty>
        </Card>
      ) : (
        <>
          <Toolbar
            key={`${repository.id}:${search.ref ?? ""}`}
            repositories={browsable.map((repo) => ({ id: repo.id, name: repo.name }))}
            repositoryId={repository.id}
            defaultBranch={branchName(repository.default_ref)}
            reference={search.ref}
            commit={tree.data?.commit_sha ?? pinned}
            pinned={search.at !== undefined}
            loading={tree.isFetching}
            onRepository={(id) =>
              void navigate({
                search: { repo: id },
              })
            }
            onRef={(ref) =>
              void navigate({ search: (prev) => ({ repo: prev.repo, ref: ref || undefined }) })
            }
            onRefresh={() => go({ at: undefined })}
          />

          <div className="grid min-w-0 gap-4 lg:grid-cols-[minmax(280px,360px)_minmax(0,1fr)]">
            <Card aria-label="Files">
              <CardHeader className="flex-nowrap">
                <Breadcrumb dir={dir} onGo={(path) => go({ dir: path, file: undefined })} />
              </CardHeader>
              {tree.isPending ? (
                <Empty>Asking the Git host…</Empty>
              ) : tree.isError ? (
                <Empty>
                  <span role="alert">{describeError(tree.error)}</span>
                </Empty>
              ) : (
                <Entries
                  dir={dir}
                  entries={tree.data.entries}
                  truncated={tree.data.truncated}
                  selected={search.file}
                  onOpen={open}
                  onUp={() => go({ dir: parentPath(dir), file: undefined })}
                />
              )}
            </Card>

            <Card aria-label="File" className="min-h-[240px]">
              {search.file === undefined ? (
                <Empty className="py-16">Pick a file to read it.</Empty>
              ) : !pinned || file.isPending ? (
                <Empty className="py-16">Reading {search.file}…</Empty>
              ) : file.isError ? (
                <Empty className="py-16">
                  <span role="alert">{describeError(file.error)}</span>
                </Empty>
              ) : (
                <Viewer file={file.data} />
              )}
            </Card>
          </div>
        </>
      )}
    </div>
  );
}

function Toolbar({
  repositories,
  repositoryId,
  defaultBranch,
  reference,
  commit,
  pinned,
  loading,
  onRepository,
  onRef,
  onRefresh,
}: {
  repositories: { id: string; name: string }[];
  repositoryId: string;
  defaultBranch: string;
  reference: string | undefined;
  commit: string | undefined;
  pinned: boolean;
  loading: boolean;
  onRepository: (id: string) => void;
  onRef: (ref: string) => void;
  onRefresh: () => void;
}) {
  const [draft, setDraft] = useState(reference ?? "");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onRef(draft.trim());
  };
  return (
    <div className="flex flex-wrap items-center gap-2">
      <FolderGit2 className="size-4 text-muted-foreground" aria-hidden />
      <label className="sr-only" htmlFor="code-repository">
        Repository
      </label>
      <Select
        id="code-repository"
        value={repositoryId}
        onChange={(event) => onRepository(event.target.value)}
      >
        {repositories.map((repo) => (
          <option key={repo.id} value={repo.id}>
            {repo.name}
          </option>
        ))}
      </Select>
      <form className="flex items-center gap-2" onSubmit={submit}>
        <label className="sr-only" htmlFor="code-ref">
          Branch or commit
        </label>
        <Input
          id="code-ref"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          placeholder={`${defaultBranch} (default), a branch, or a commit`}
          autoComplete="off"
          spellCheck={false}
          className="w-[280px] max-w-full font-mono"
        />
        <Button type="submit" size="lg">
          Open
        </Button>
      </form>
      {commit && (
        <span className="font-mono text-xs text-muted-foreground" title={commit}>
          @ {shortSha(commit)}
        </span>
      )}
      {pinned && (
        <Button
          size="lg"
          onClick={onRefresh}
          disabled={loading}
          title="Read the branch again and pin the commit it points to now"
        >
          <RefreshCw className={cn("size-3.5", loading && "animate-spin")} aria-hidden />
          Latest
        </Button>
      )}
    </div>
  );
}

function Breadcrumb({ dir, onGo }: { dir: string; onGo: (path: string) => void }) {
  const steps = crumbs(dir);
  return (
    <nav aria-label="Path" className="flex min-w-0 flex-wrap items-center gap-1 text-xs">
      <button
        type="button"
        className="cursor-pointer border-0 bg-transparent p-0 font-[inherit] font-semibold text-foreground hover:underline"
        onClick={() => onGo("")}
      >
        /
      </button>
      {steps.map((step, index) => (
        <span key={step.path} className="flex items-center gap-1">
          <span className="text-faint">/</span>
          {index === steps.length - 1 ? (
            <span aria-current="page" className="font-mono text-foreground">
              {step.name}
            </span>
          ) : (
            <button
              type="button"
              className="cursor-pointer border-0 bg-transparent p-0 font-mono text-xs text-soft hover:underline"
              onClick={() => onGo(step.path)}
            >
              {step.name}
            </button>
          )}
        </span>
      ))}
    </nav>
  );
}

const KIND_ICON = {
  directory: Folder,
  file: File,
  symlink: FileSymlink,
  submodule: FolderGit2,
} as const;

function Entries({
  dir,
  entries,
  truncated,
  selected,
  onOpen,
  onUp,
}: {
  dir: string;
  entries: CodeEntryResponse[];
  truncated: boolean;
  selected: string | undefined;
  onOpen: (entry: CodeEntryResponse) => void;
  onUp: () => void;
}) {
  return (
    <ul className="m-0 flex max-h-[70vh] list-none flex-col overflow-y-auto p-0">
      {dir !== "" && (
        <li>
          <button
            type="button"
            className="flex min-h-8 w-full cursor-pointer items-center gap-2 border-0 border-b border-row bg-transparent px-3.5 text-left font-[inherit] text-xs text-muted-foreground hover:bg-surface-2"
            onClick={onUp}
          >
            <Folder className="size-4" aria-hidden />
            ..
          </button>
        </li>
      )}
      {entries.length === 0 && (
        <li>
          <Empty>This directory is empty.</Empty>
        </li>
      )}
      {entries.map((entry) => {
        const Icon = KIND_ICON[entry.kind];
        // Links and submodules are listed, never followed.
        const readable = entry.kind === "directory" || entry.kind === "file";
        return (
          <li key={entry.path}>
            <button
              type="button"
              disabled={!readable}
              title={readable ? entry.path : `${entry.path}: a ${entry.kind}, not opened`}
              aria-current={entry.path === selected ? "true" : undefined}
              className={cn(
                "flex min-h-8 w-full cursor-pointer items-center gap-2 border-0 border-b border-row bg-transparent px-3.5 text-left font-[inherit] text-xs text-soft last:border-b-0 hover:bg-surface-2 disabled:cursor-default disabled:opacity-60 disabled:hover:bg-transparent",
                entry.path === selected && "bg-surface-2 text-foreground",
              )}
              onClick={() => onOpen(entry)}
            >
              <Icon
                className={cn(
                  "size-4 flex-none",
                  entry.kind === "directory" ? "text-status-claimed" : "text-muted-foreground",
                )}
                aria-hidden
              />
              <span className="min-w-0 flex-1 truncate font-mono">{entry.name}</span>
              {entry.size !== null && entry.kind === "file" && (
                <span className="text-[11px] text-faint">{formatSize(entry.size)}</span>
              )}
            </button>
          </li>
        );
      })}
      {truncated && (
        <li className="px-3.5 py-2.5 text-[11px] text-status-stale">
          The Git host listed only the first entries of this directory.
        </li>
      )}
    </ul>
  );
}

function Viewer({ file }: { file: CodeFileResponse }) {
  const name = file.path.split("/").at(-1) ?? file.path;
  return (
    <>
      <CardHeader>
        <CardTitle className="font-mono">{name}</CardTitle>
        <CardDescription>
          {formatSize(file.size)} · <span className="font-mono">{shortSha(file.commit_sha)}</span>
        </CardDescription>
        <Button
          size="sm"
          className="ml-auto"
          onClick={() =>
            void copy(file.path).then((done) =>
              done ? toast.success("Path copied") : toast.error("The browser refused to copy."),
            )
          }
        >
          Copy path
        </Button>
      </CardHeader>
      {file.omitted === "binary" ? (
        <Empty className="py-16">Not shown: this file is not text.</Empty>
      ) : file.omitted === "too_large" ? (
        <Empty className="py-16">
          Not shown: {formatSize(file.size)} is more than the console reads. Open it on the Git
          host.
        </Empty>
      ) : (
        <Lines text={file.content ?? ""} />
      )}
    </>
  );
}

/** The file's lines, numbered. Only the rows in view are drawn, because a
 * file may have tens of thousands of lines. */
function Lines({ text }: { text: string }) {
  const lines = fileLines(text);
  const container = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({
    count: lines.length,
    getScrollElement: () => container.current,
    estimateSize: () => LINE_HEIGHT,
    overscan: 30,
  });
  if (lines.length === 0) return <Empty className="py-16">This file is empty.</Empty>;
  const gutter = `${String(lines.length).length + 1}ch`;

  return (
    <div ref={container} className="max-h-[70vh] overflow-auto">
      <div style={{ height: virtual.getTotalSize(), position: "relative", minWidth: "100%" }}>
        {virtual.getVirtualItems().map((row) => (
          <div
            key={row.key}
            className="absolute top-0 left-0 flex min-w-full font-mono text-xs"
            style={{ height: LINE_HEIGHT, transform: `translateY(${row.start}px)` }}
          >
            <span
              aria-hidden
              className="sticky left-0 flex-none bg-card pr-3 pl-3.5 text-right text-faint select-none"
              style={{ width: gutter, boxSizing: "content-box" }}
            >
              {row.index + 1}
            </span>
            <span className="pr-3.5 leading-5 whitespace-pre text-soft">
              {lines[row.index] || " "}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
