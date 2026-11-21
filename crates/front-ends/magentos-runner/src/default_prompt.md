# Task: {{task.title}}

You are working in a Git worktree of this repository, on branch `{{branch}}`, created from commit `{{task.base_sha}}`. Another program, the runner, handles everything around your work: it holds the task for you, pushes your branch, and proposes it for review.

## What to do

{{task.description}}

{{resume}}{{history}}## How to work

1. Read the code you need before changing it, and keep the change focused on this task.
2. Run the checks below and fix what fails.
3. Commit your work on the current branch with a clear message. Several commits are fine.
4. Stop when the task is done and committed.

Do not push, do not switch or create branches, and do not call Magentos: the runner does those.

{{checks}}{{check_failure}}
