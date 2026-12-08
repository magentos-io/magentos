# Repositories do not configure the runner's host

A runner clones any repository of its agents' projects, so a repository's
`.magentos.toml` is written by people who may have no say over the machine.
It decides what its tasks need (checks, prompt, lease timings); how the
machine runs them (harness commands and environment, executor, mounts,
network, offer) comes only from a file on the host. Checks are still commands
the repository chooses, so isolation from them is the executor's job.
