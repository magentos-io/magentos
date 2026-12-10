#!/usr/bin/env python
"""A stateful fake of the GitHub REST API, for end-to-end runs of Magentos.

Python standard library only. It serves the endpoints that Magentos's GitHub
Git host adapter calls (refs, compare, pull requests, check runs, merge) over
an in-memory commit graph, the issues its tracker adapter opens and reads, plus a small control API under ``/_fake`` that a
test driver uses to create repositories, push commits, move branches, add
check runs, and read the request log.

It is a development tool: it binds to 127.0.0.1 only, keeps everything in
memory, and never stores or logs the credential it is sent. Magentos reaches it
through a GitHub connection whose ``provider_config`` sets
``{"base_url": "http://127.0.0.1:<port>"}``; the API must run with
``MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS=1`` to allow that.

Usage::

    python scripts/fake_github.py [--port 0] [--port-file PATH] [--token TOKEN]

``--port 0`` picks a free port; ``--port-file`` receives the chosen port.
With ``--token``, GitHub routes require ``Authorization: Bearer <token>`` and
answer 401 otherwise; the control API never requires it.

Control API (JSON in and out):

``POST /_fake/repos`` ``{"owner", "name", "default_branch"?}``
    Creates a repository whose default branch holds one root commit.
    Returns ``{"full_name", "root_sha"}``.
``POST /_fake/repos/{owner}/{repo}/commits`` ``{"parents": [sha], "branch"?}``
    Creates a commit (``parents`` may also name a branch). With ``branch``,
    the branch is created or moved to the new commit. Returns ``{"sha"}``.
``PUT /_fake/repos/{owner}/{repo}/branches/{branch}`` ``{"sha"}``
    Creates or force-moves a branch.
``POST /_fake/repos/{owner}/{repo}/check-runs``
    ``{"head_sha", "name", "app_slug"?, "status"?, "conclusion"?}``
    Records a check run, as a CI application would.
``GET /_fake/requests`` / ``DELETE /_fake/requests``
    Reads or clears the log of GitHub-route requests: method, path, query,
    status, and whether an Authorization header was present.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import threading
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlsplit

SHA_PATTERN = re.compile(r"^[0-9a-f]{40}$")


def now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class HttpError(Exception):
    """An HTTP error answer in GitHub's ``{"message": ...}`` shape."""

    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status
        self.message = message


class Repository:
    def __init__(self, owner: str, name: str, default_branch: str, root_sha: str):
        self.owner = owner
        self.name = name
        self.default_branch = default_branch
        self.commits: dict[str, list[str]] = {root_sha: []}
        self.branches: dict[str, str] = {default_branch: root_sha}
        self.pulls: list[dict] = []
        self.check_runs: list[dict] = []
        self.issues: list[dict] = []

    @property
    def full_name(self) -> str:
        return f"{self.owner}/{self.name}"

    def resolve(self, revision: str) -> str:
        """Returns the commit a SHA or branch name designates."""
        revision = revision.lower() if SHA_PATTERN.match(revision.lower()) else revision
        if revision in self.commits:
            return revision
        if revision in self.branches:
            return self.branches[revision]
        raise HttpError(404, "Not Found")

    def ancestors(self, sha: str) -> set[str]:
        """Returns ``sha`` and every commit reachable from it."""
        seen: set[str] = set()
        pending = [sha]
        while pending:
            current = pending.pop()
            if current in seen:
                continue
            seen.add(current)
            pending.extend(self.commits.get(current, []))
        return seen

    def compare(self, base: str, head: str) -> dict:
        base_sha, head_sha = self.resolve(base), self.resolve(head)
        head_side, base_side = self.ancestors(head_sha), self.ancestors(base_sha)
        ahead_by = len(head_side - base_side)
        behind_by = len(base_side - head_side)
        if base_sha == head_sha:
            status = "identical"
        elif base_sha in head_side:
            status = "ahead"
        elif head_sha in base_side:
            status = "behind"
        else:
            status = "diverged"
        return {
            "status": status,
            "ahead_by": ahead_by,
            "behind_by": behind_by,
            "total_commits": ahead_by,
            "base_commit": {"sha": base_sha},
            "merge_base_commit": {"sha": base_sha if status != "diverged" else None},
            "commits": [],
            "files": [],
        }

    def pull_head(self, pull: dict) -> str:
        """An open pull request follows its branch; a finished one is frozen."""
        if pull["state"] == "open" and pull["head_ref"] in self.branches:
            return self.branches[pull["head_ref"]]
        return pull["head_sha"]

    def pull_json(self, pull: dict) -> dict:
        head_sha = self.pull_head(pull)
        return {
            "number": pull["number"],
            "html_url": f"https://github.example/{self.full_name}/pull/{pull['number']}",
            "state": pull["state"],
            "title": pull["title"],
            "body": pull["body"],
            "merged": pull["merged_at"] is not None,
            "merged_at": pull["merged_at"],
            "merge_commit_sha": pull["merge_commit_sha"],
            "mergeable": pull["state"] == "open",
            "created_at": pull["created_at"],
            "head": {
                "ref": pull["head_ref"],
                "sha": head_sha,
                "repo": {"full_name": self.full_name},
            },
            "base": {
                "ref": pull["base_ref"],
                "sha": self.branches.get(pull["base_ref"]),
                "repo": {"full_name": self.full_name},
            },
        }


class FakeGithub:
    """All state, guarded by one lock: requests are handled one at a time."""

    def __init__(self, token: str | None):
        self.token = token
        self.lock = threading.Lock()
        self.repositories: dict[str, Repository] = {}
        self.requests: list[dict] = []
        self.counter = 0

    def new_sha(self) -> str:
        self.counter += 1
        return hashlib.sha1(f"fake-github-commit-{self.counter}".encode()).hexdigest()

    def repository(self, owner: str, name: str) -> Repository:
        repository = self.repositories.get(f"{owner}/{name}")
        if repository is None:
            raise HttpError(404, "Not Found")
        return repository

    # Control API -----------------------------------------------------------

    def control(self, method: str, segments: list[str], body: dict | None):
        body = body or {}
        if segments == ["requests"]:
            if method == "GET":
                return 200, {"requests": self.requests}
            if method == "DELETE":
                self.requests = []
                return 200, {"requests": []}
        if segments == ["repos"] and method == "POST":
            owner, name = body.get("owner"), body.get("name")
            if not owner or not name:
                raise HttpError(422, "owner and name are required")
            if f"{owner}/{name}" in self.repositories:
                raise HttpError(422, "repository already exists")
            root = self.new_sha()
            repository = Repository(owner, name, body.get("default_branch", "main"), root)
            self.repositories[repository.full_name] = repository
            return 201, {"full_name": repository.full_name, "root_sha": root}
        if len(segments) >= 4 and segments[0] == "repos":
            repository = self.repository(segments[1], segments[2])
            rest = segments[3:]
            if rest == ["commits"] and method == "POST":
                parents = [repository.resolve(parent) for parent in body.get("parents", [])]
                if not parents:
                    raise HttpError(422, "a commit needs at least one parent")
                sha = self.new_sha()
                repository.commits[sha] = parents
                if body.get("branch"):
                    repository.branches[body["branch"]] = sha
                return 201, {"sha": sha}
            if rest[0] == "branches" and len(rest) > 1 and method == "PUT":
                sha = repository.resolve(str(body.get("sha", "")))
                repository.branches["/".join(rest[1:])] = sha
                return 200, {"ref": f"refs/heads/{'/'.join(rest[1:])}", "sha": sha}
            if rest == ["check-runs"] and method == "POST":
                head_sha = repository.resolve(str(body.get("head_sha", "")))
                status = body.get("status", "completed")
                run = {
                    "id": len(repository.check_runs) + 1,
                    "name": body.get("name", "ci"),
                    "head_sha": head_sha,
                    "status": status,
                    "conclusion": body.get("conclusion", "success" if status == "completed" else None),
                    "started_at": now(),
                    "completed_at": now() if status == "completed" else None,
                    "app": {"slug": body.get("app_slug", "github-actions")},
                }
                repository.check_runs.append(run)
                return 201, run
        raise HttpError(404, "unknown control route")

    # GitHub API ------------------------------------------------------------

    def github(self, method: str, segments: list[str], query: dict, body: dict | None):
        if len(segments) < 4 or segments[0] != "repos":
            raise HttpError(404, "Not Found")
        repository = self.repository(segments[1], segments[2])
        rest = segments[3:]

        if method == "GET" and rest[:3] == ["git", "ref", "heads"] and len(rest) > 3:
            branch = "/".join(rest[3:])
            sha = repository.branches.get(branch)
            if sha is None:
                raise HttpError(404, "Not Found")
            return 200, {
                "ref": f"refs/heads/{branch}",
                "object": {"sha": sha, "type": "commit"},
            }

        if method == "GET" and rest[0] == "compare" and len(rest) >= 2:
            basehead = "/".join(rest[1:])
            if "..." not in basehead:
                raise HttpError(404, "Not Found")
            base, head = basehead.split("...", 1)
            return 200, repository.compare(base, head)

        if rest == ["pulls"] and method == "GET":
            pulls = list(repository.pulls)
            state = query.get("state", "open")
            if state != "all":
                pulls = [pull for pull in pulls if pull["state"] == state]
            if "head" in query:
                owner, _, branch = query["head"].partition(":")
                if owner != repository.owner:
                    pulls = []
                pulls = [pull for pull in pulls if pull["head_ref"] == branch]
            if "base" in query:
                pulls = [pull for pull in pulls if pull["base_ref"] == query["base"]]
            pulls.sort(key=lambda pull: pull["number"], reverse=query.get("direction", "desc") == "desc")
            per_page = int(query.get("per_page", "30"))
            return 200, [repository.pull_json(pull) for pull in pulls[:per_page]]

        if rest == ["pulls"] and method == "POST":
            body = body or {}
            head_ref, base_ref = body.get("head", ""), body.get("base", "")
            if head_ref not in repository.branches or base_ref not in repository.branches:
                raise HttpError(422, "Validation Failed: head or base branch does not exist")
            if any(p["head_ref"] == head_ref and p["state"] == "open" for p in repository.pulls):
                raise HttpError(422, f"A pull request already exists for {repository.owner}:{head_ref}.")
            pull = {
                "number": len(repository.pulls) + 1,
                "title": body.get("title", ""),
                "body": body.get("body"),
                "state": "open",
                "head_ref": head_ref,
                "head_sha": repository.branches[head_ref],
                "base_ref": base_ref,
                "merged_at": None,
                "merge_commit_sha": None,
                "created_at": now(),
            }
            repository.pulls.append(pull)
            return 201, repository.pull_json(pull)

        if rest[0] == "pulls" and len(rest) >= 2 and rest[1].isdigit():
            number = int(rest[1])
            pull = next((p for p in repository.pulls if p["number"] == number), None)
            if pull is None:
                raise HttpError(404, "Not Found")
            if len(rest) == 2 and method == "GET":
                return 200, repository.pull_json(pull)
            if len(rest) == 2 and method == "PATCH":
                state = (body or {}).get("state")
                if state in ("open", "closed") and pull["merged_at"] is None:
                    if state == "closed":
                        pull["head_sha"] = repository.pull_head(pull)
                    pull["state"] = state
                return 200, repository.pull_json(pull)
            if rest[2:] == ["merge"] and method == "PUT":
                return self.merge(repository, pull, body or {})

        if rest == ["issues"] and method == "POST":
            body = body or {}
            if not str(body.get("title", "")).strip():
                raise HttpError(422, "Validation Failed: title is missing")
            number = len(repository.pulls) + len(repository.issues) + 1
            issue = {
                "number": number,
                "title": body["title"],
                "body": body.get("body"),
                "state": "open",
                "html_url": f"https://github.com/{repository.full_name}/issues/{number}",
                "labels": [],
                "assignees": [],
                "updated_at": now(),
            }
            repository.issues.append(issue)
            return 201, issue

        if rest == ["issues"] and method == "GET":
            return 200, list(repository.issues)

        if rest[0] == "issues" and len(rest) == 2 and rest[1].isdigit() and method == "GET":
            issue = next((i for i in repository.issues if i["number"] == int(rest[1])), None)
            if issue is None:
                raise HttpError(404, "Not Found")
            return 200, issue

        if (
            method == "GET"
            and rest[0] == "commits"
            and len(rest) == 3
            and rest[2] == "check-runs"
        ):
            sha = repository.resolve(rest[1])
            runs = [run for run in repository.check_runs if run["head_sha"] == sha]
            # Newest first, as GitHub lists them.
            runs.sort(key=lambda run: run["id"], reverse=True)
            return 200, {"total_count": len(runs), "check_runs": runs}

        raise HttpError(404, "Not Found")

    def merge(self, repository: Repository, pull: dict, body: dict):
        if pull["state"] != "open":
            raise HttpError(405, "Pull Request is not mergeable")
        head_sha = repository.pull_head(pull)
        expected = str(body.get("sha", "")).lower()
        if expected and expected != head_sha:
            raise HttpError(409, "Head branch was modified. Review and try the merge again.")
        base_ref = pull["base_ref"]
        base_sha = repository.branches[base_ref]
        # The pilot repository requires branches to be up to date before merging.
        if base_sha not in repository.ancestors(head_sha):
            raise HttpError(405, "Head branch is out of date. Update it and try again.")
        method = body.get("merge_method", "merge")
        if method not in ("merge", "squash", "rebase"):
            raise HttpError(422, "Invalid merge_method")
        merged = self.new_sha()
        repository.commits[merged] = [base_sha, head_sha] if method == "merge" else [base_sha]
        repository.branches[base_ref] = merged
        pull.update(
            state="closed",
            head_sha=head_sha,
            merged_at=now(),
            merge_commit_sha=merged,
        )
        return 200, {"sha": merged, "merged": True, "message": "Pull Request successfully merged"}


class Handler(BaseHTTPRequestHandler):
    server_version = "fake-github/1"
    fake: FakeGithub

    def log_message(self, format: str, *args) -> None:  # noqa: A002 - stdlib signature
        sys.stderr.write(f"fake-github: {format % args}\n")

    def handle_any(self) -> None:
        parts = urlsplit(self.path)
        segments = [unquote(segment) for segment in parts.path.split("/") if segment]
        query = {key: values[-1] for key, values in parse_qs(parts.query).items()}
        body = None
        length = int(self.headers.get("Content-Length") or 0)
        if length:
            try:
                body = json.loads(self.rfile.read(length))
            except json.JSONDecodeError:
                self.answer(400, {"message": "Problems parsing JSON"})
                return

        fake = self.fake
        with fake.lock:
            is_control = bool(segments) and segments[0] == "_fake"
            try:
                if is_control:
                    status, payload = fake.control(self.command, segments[1:], body)
                else:
                    if fake.token is not None and self.headers.get("Authorization") != f"Bearer {fake.token}":
                        raise HttpError(401, "Bad credentials")
                    status, payload = fake.github(self.command, segments, query, body)
            except HttpError as error:
                status, payload = error.status, {"message": error.message}
            except (ValueError, KeyError, TypeError) as error:
                status, payload = 422, {"message": f"Validation Failed: {error}"}
            if not is_control:
                fake.requests.append(
                    {
                        "method": self.command,
                        "path": parts.path,
                        "query": parts.query,
                        "status": status,
                        "authorized": "Authorization" in self.headers,
                    }
                )
        self.answer(status, payload)

    def answer(self, status: int, payload) -> None:
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = handle_any


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--port-file")
    parser.add_argument("--token", help="require this bearer token on GitHub routes")
    args = parser.parse_args()

    Handler.fake = FakeGithub(args.token)
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    port = server.server_address[1]
    if args.port_file:
        with open(args.port_file, "w", encoding="ascii") as file:
            file.write(str(port))
    sys.stderr.write(f"fake-github: listening on http://127.0.0.1:{port}\n")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
