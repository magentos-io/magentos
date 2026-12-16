# Languages are data, and scopes only narrow

Building and testing Python, Rust, Go, C and C++, and Java, and then others,
cannot mean a release for each language, and an organisation, a project, and a
repository must each be able to limit what a run does.

## Decision

A language is a **pack**, a TOML document the server loads (built-in ones are
embedded, an operator's come from a directory). A **kit** is a pack as a scope
enables it. Each scope keeps versioned settings, and
`magentos_domain::run_profile::resolve` adds them, a task's overrides, and the
repository's own `[kit]` table into one profile. Every setting only narrows what
the scopes above it allow: the first scope that sets a value fixes it, later
ones, the repository, and the task can only take away. Setting something wider
is refused when it is saved; asking for it in a repository or a task is
dropped and reported.

Every command a run starts passes the profile's `permits` first; commands are
argv lists, never shell strings.

## Why

One merge rule, tested once, replaces one per setting. A repository is
untrusted input to the run, so what it states can lower privileges and never
raise them.

## Alternatives rejected

- **Languages in code**: a release per language.
- **A raw Dockerfile per repository**: a repository would choose its own base
  image and packages. Images are rendered from the kit instead, and a build is
  accepted only when it matches the render.

## Consequences

The egress proxy is cooperative unless the deployment's Docker network has no
other way out (see KITS.md), image scanning and signing are left to the
registry, and only `.tar.gz` archives and plain binaries are installed as tools.
