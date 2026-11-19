# Web shell

A terminal in the web console, like a cloud provider's browser shell: `bash`
in a container that has the `magentos` command line, `git`, and `jq`, already
pointed at the API and signed in with your token. What you type goes to the
container and what it prints comes back, over one WebSocket.

It is a **service of its own**, `magentos-shell`, with its own image and
release. The API and the console know nothing of it at build time; they share
only the protocol in `crates/magentos-contracts/src/shell.rs`:

```text
browser ──/shell/ws──► console's origin (nginx in `web`, Vite in dev)
                              │ forwards the WebSocket
                              ▼
                       magentos-shell ──GET /v1/me──► magentos-api
                              │ one terminal per session
                              ▼
                       bash + magentos ──REST──► magentos-api
```

It is **off until the deployment turns it on**, at run time:

| Switch | Where | Effect |
| --- | --- | --- |
| The `shell` service runs | Its own container | Serves `/shell/ws`, routed to it from the console's origin |
| `MAGENTOS_SHELL_ENABLED=true` | API environment | Lists `io.magentos.shell.use` in `GET /v1/me`, for the operator only. Without it, the console hides the Shell screen and the shell refuses every session |

The API's answer is the only switch the shell reads, so turning
`MAGENTOS_SHELL_ENABLED` off closes the shell to new sessions without
touching its container, and stopping the container leaves the API and the
console as they were. The console loads the terminal (xterm.js) only when
someone opens the Shell screen.

## Run it

With Compose, `web` and `api` as they are:

```bash
MAGENTOS_SHELL_ENABLED=true docker compose --profile shell up -d --build shell api
# open http://127.0.0.1:8081/shell, or press g x
```

The `web` container forwards `/shell/ws` to the `shell` service. The API's
own console on `:8080` does not, so the screen says no shell answers there.

Elsewhere, such as Kubernetes:

1. Build the image: `docker build -f docker/shell/Dockerfile -t magentos-shell .`
2. Run it with `MAGENTOS_API_URL` pointing at the API, listening on
   `0.0.0.0:8083`, unprivileged and read-only with a writable `/tmp`.
3. Route `/shell/ws` on the console's origin to it, WebSocket upgrades
   included, as `web/docker/nginx.conf` does. Behind another origin, list the
   console's in `MAGENTOS_SHELL_ALLOWED_ORIGINS`.
4. Set `MAGENTOS_SHELL_ENABLED=true` on the API.

It scales by adding replicas: a session lives on one connection, so the
load balancer needs no stickiness beyond the WebSocket itself.

From source:

```bash
MAGENTOS_SHELL_ENABLED=true cargo run -p magentos-api
cargo build -p magentos-cli                       # the `magentos` the sessions run
PATH="$PWD/target/debug:$PATH" MAGENTOS_API_URL=http://127.0.0.1:8080 \
  cargo run -p magentos-shell                      # listens on 127.0.0.1:8083
cd web && npm run dev                              # proxies /shell/ws to :8083
```

Sessions search the shell server's `PATH`. Outside the container the binary
is `magentos-cli`: run it under that name, or link it as `magentos`.

## Settings

| Variable | Default | Meaning |
| --- | --- | --- |
| `MAGENTOS_API_URL` | `http://localhost:8080` | The API, as the shell and its sessions reach it |
| `MAGENTOS_SHELL_LISTEN` | `127.0.0.1:8083` | Where it listens; Compose sets `0.0.0.0:8083` on its own network |
| `MAGENTOS_SHELL_MAX_SESSIONS` | `16` | Sessions at once; more are refused |
| `MAGENTOS_SHELL_IDLE_TIMEOUT_SECONDS` | `1800` | A session without input for this long is closed |
| `MAGENTOS_SHELL_ALLOWED_ORIGINS` | none | Browser origins that may connect (comma-separated). Unset, the `Origin` must match the `Host` the browser connected to |
| `MAGENTOS_SHELL_PROGRAM` | `/bin/bash` | What each session runs |

## How a session runs

1. The console opens `/shell/ws` on its own origin with the subprotocol
   `io.magentos.shell.v1`.
2. Its first message is `{"type":"start","token":…,"user":…,"cols":…,"rows":…}`.
   The token travels there, never in the URL, so no proxy or server logs it.
3. The shell asks `GET /v1/me` with that token and goes on only if the answer
   lists `io.magentos.shell.use`.
4. It starts the program in a new terminal, in a fresh home directory, with
   an environment built from nothing: `MAGENTOS_API_URL`, `MAGENTOS_TOKEN`,
   `MAGENTOS_USER_ID` when the operator acts as a user, `TERM`, `HOME`, and
   the server's `PATH`. No other variable of the server reaches it.
5. Keystrokes go as binary frames, output comes back as binary frames, and
   `{"type":"resize"}` follows the browser's window. `{"type":"exit","code"}`
   or `{"type":"error","code","message"}` ends the session.
6. When the program exits, the tab closes, or the idle timeout passes, the
   shell ends the program, hangs up its terminal, and deletes its home.

The messages are `ShellClientMessage` and `ShellServerMessage` in
`crates/magentos-contracts/src/shell.rs`, generated into `web/src/gen`.
Error codes: `UNAUTHORIZED`, `FORBIDDEN`, `TOO_MANY_SESSIONS`,
`INVALID_MESSAGE`, `IDLE_TIMEOUT`, `API_UNAVAILABLE`, `SPAWN_FAILED`.

## Security

- **Same power as the token.** A session can do what its operator token can
  through the API, and nothing more: the container holds no database URL, no
  root key, and no token of its own.
- **Operators only.** Agent tokens never get `io.magentos.shell.use`:
  runners are untrusted and never get a shell.
- **One container for every session.** Sessions are separate processes with
  separate homes, as the same unprivileged user. Anyone allowed in is trusted
  with the operator token already; do not offer the shell where that is not
  true.
- **Contained.** In Compose the `shell` service is read-only, with tmpfs for
  `/tmp` and its home, no capabilities, `no-new-privileges`, a process and
  memory limit, and a network shared only with `api` and `web`.
- **Cross-site.** The `Origin` check keeps a page on another site from
  opening a session in a visitor's browser.

## Code

- `crates/magentos-shell`: the server (`authorize` asks the API, `pty` runs
  the program, `session` relays the socket). A front end: it depends on
  `magentos-client` and `magentos-contracts`, never on the server crates.
- `crates/magentos-api`: `MAGENTOS_SHELL_ENABLED`, read in `main.rs`, and
  the capability in `routes/v1/me.rs`.
- `docker/shell/Dockerfile`: the service's image, built apart from the
  others.
- `web/src/features/shell/ShellPage.tsx`, `web/src/api/shell.ts`, and
  `web/src/domain/shell.ts`: the screen, the socket, and its states.
