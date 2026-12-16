# Language packs

A language is data. A **pack** is a TOML document that says how to recognise a
language in a repository, which commands build and test it, which tool
versions it needs, which image it starts from, and which package hosts it may
reach. Adding a language means adding a document: no code, no rebuild.

Python, Rust, Go, C and C++ (CMake and Make), and Java (Maven and Gradle) are
built in. `docs/packs/elixir.pack.toml` is an example of one that is not.

```toml
[pack]
id = "io.magentos.lang.elixir"   # reverse domain, at least three lower case segments
version = "1.0.0"                # major.minor.patch
name = "Elixir"
# extends = "io.magentos.lang.other"   # start from another pack's sections

[detect]
files = ["mix.exs"]              # names at the top of the repository
extensions = [".ex", ".exs"]     # anywhere in it
priority = 100                   # the highest is the main pack; ties go to the lowest id

[commands]                       # argv lists, never shell strings
setup = [{ when_file = "mix.exs", argv = ["mix", "deps.get"] }]
build = [["mix", "compile", "--warnings-as-errors"]]
test = [["mix", "test"]]
lint = [["mix", "format", "--check-formatted"]]

[requires]                       # become software requirements for placement
elixir = ">=1.17"

[image]
base = "docker.io/library/elixir:1.17"
apt = []                         # name or name=version
tools = []                       # { name = "...", version = "..." } from the registry
env = {}

[network]
presets = ["hex-packages"]       # named host lists

[results]
format = "plain"                 # plain | junit | tap | json-lines
path = "..."                     # for junit
```

A repository in several languages matches several packs. The highest priority
is the main one; each other detected pack comes beside it as `also` in the
answer of `POST /v1/kits/profile`, with its own profile, tools, and image,
because each pack starts from its own language image and no single image holds
both toolchains. Packs that are variants of one language (one extends the
other, or they detect the same extension, as C++ with CMake or Make) count
once, as the highest priority of them. Setting `pack` in the repository's
`.magentos.toml` names the only pack to use.

A document may also define network presets (`[presets.name]` with `hosts`)
and tools (`[[tools]]` with `name`, `version`, and a `[[tools.downloads]]` per
platform holding `platform`, an https `url`, and the `sha256` of what it
serves). A download without a checksum is refused.

## Where documents come from

| Origin | Source | May |
| --- | --- | --- |
| built in | embedded in the program | define packs and presets |
| operator | `*.toml` in the directory `MAGENTOS_KITS_DIR` names | add packs, presets, and tools, and replace a pack at the same or a higher version |
| repository | `[kit]` in its `.magentos.toml` | only narrow: a different pack of the deployment, its own commands (programs the kit already allows), fewer hosts, tighter limits |

`magentos kits packs reload` (administrators) reads the directory again. The
catalog changes only if every document loads; otherwise the error says which
one is wrong and nothing changes. A run that already started keeps what it
started with.

Try a pack before installing it, with the rules the server applies:

```bash
magentos kits packs validate elixir.pack.toml
magentos kits packs detect ./my-project --pack elixir.pack.toml
```

## What is checked

An id is a reverse-domain name; a version is `major.minor.patch`; every
command is a non-empty argv with no control characters, and one that runs a
shell with `-c` is refused; `requires` values are valid version constraints;
paths stay inside the repository; environment names are upper case and none
starts with `MAGENTOS_`; presets and tools a pack names must exist.

A pack grants nothing. Its commands run through the same checks as any other
(see [KITS.md](KITS.md)), so a pack that lists `curl` is refused unless the
scopes allow it.
