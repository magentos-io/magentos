# Kits

A **kit** is a language pack as a scope enables and limits it. Each scope
(deployment, organisation, project, repository) keeps versioned
`KitSettings`; a task and the repository's `.magentos.toml` narrow further.
`magentos_domain::run_profile::resolve` adds them all up into one
`RunProfile`, which the runner follows and the CLI, the terminal UI, and the
web console show.

```bash
magentos kits catalog
magentos kits settings set --organization <id> --enable --kit io.magentos.lang.rust \
  --exec-mode allowlist --network-host crates.io --network-host index.crates.io
magentos kits settings set --project <id> --memory-mib 2048 --timeout 20m
magentos kits layers --repository <id>           # who set what
magentos kits profile --repository <id> --path . --check cargo test
```

Kits are off until a scope turns them on. With them off, a task runs exactly as
before: the repository's `[[checks]]` in the host's shell.

## Narrowing only

Every setting follows one rule: a scope can only take away from what the
scopes above it allow.

| Setting | A lower scope may | May not |
| --- | --- | --- |
| kits on or off | turn off | turn on what a scope above turned off |
| a pack | switch it off, a ceiling no scope below lifts; switch it on where nothing above forbids | turn on a pack that is off above |
| `exec_mode` | go from `any` to `allowlist` to `preset` | go the other way |
| `network_hosts`, `exec_allow`, `tools` | remove entries | add one the scopes above lack |
| limits | lower them | raise them |
| image additions | add packages and registry tools | change the base image |

Setting something wider is refused when it is saved. What a repository or a
task asks for beyond that is dropped when the profile is resolved, and the
profile lists it in `ignored`, so the person who wrote it learns why.

An organisation's kits therefore work as defaults (`enabled` is inherited down)
and as ceilings (`enabled = false` blocks everything below).

## Running commands

Every command a run starts, whether the kit's or the repository's, passes
`permits(profile, argv, has_exec_any)` first:

| Mode | A command may run if | Needs |
| --- | --- | --- |
| `preset` (the default) | it is one of the kit's or the repository's own commands, as written | `io.magentos.exec.run` (agents have it) |
| `allowlist` | its program is one the kit's commands use or a scope lists | the same |
| `any` | always, still in the sandbox | `io.magentos.exec.any` in a container |

Commands are argv lists, never shell strings: a repository's shell-line
`[[checks]]` run only under `any`, and are otherwise refused with the reason.
An agent that is refused, where the capability can be requested, is told
which one to request ([DELEGATION.md](DELEGATION.md)). `any` is never granted
on the host: without a container it falls back to `allowlist`.

## The sandbox

With the Docker executor, a kit's container is closed:

- no Linux capabilities (`--cap-drop=ALL`), no new privileges, a read-only
  root with a scratch `/tmp`, the profile's memory, CPU, and process limits;
- no Magentos token, no host socket (as before);
- no network at all (`--network none`) unless the agent holds
  `io.magentos.exec.network` and the kit allows hosts. Then the container
  reaches the hosts that grant, the profile's `network_hosts`, and the
  presets allow, and only through the runner's **egress proxy**: one per
  sandbox, with a random credential, serving exact host names on ports 80 and
  443, refusing any name that resolves to a private, loopback, or link-local
  address, and recording every request, allowed or refused.

The proxy is as strong as the container is closed. A program that ignores
`HTTP_PROXY` and `HTTPS_PROXY` can still use the default bridge. A deployment
that needs a boundary the program cannot go around points
`runner.executor.network` at a Docker network whose only way out is the proxy.
The host executor cannot restrict the network at all.

## Tools

A run's tools come from the registry (see [PACKS.md](PACKS.md)). One the
kit's image lacks is installed by the runner before the first command, into a
cache keyed by name, version, and checksum, which the container mounts
read-only: the runner downloads over https, refuses a download whose SHA-256
is not the registry's, and refuses an archive entry that is absolute or
climbs with `..`. Only `.tar.gz` archives and plain binaries are supported.
System packages are never installed by a run; only an image build installs
them.

## Images

```bash
magentos kits image request io.magentos.lang.rust --project <id>
magentos kits image list --project <id>
magentos kits image build [--registry registry.example.com/kits]   # as an agent that may build
```

The server renders a Dockerfile from the kit (`magentos_domain::image`) and
keeps its hash. An agent that holds `io.magentos.kit.image.build` claims the
build, builds that Dockerfile with Docker, and reports the hash of what it
built, the image's reference, and its digest. The server accepts the image
(`verified`) only when the hash matches the rendered one; a mismatch is
`rejected`. Runs use the newest verified image of the pack, narrowest scope
first, instead of the pack's base image.

Not implemented: scanning the image for vulnerabilities, an SBOM, and
signatures. The control plane's gate today is the hash comparison, so a
deployment that needs those runs them in its registry.
