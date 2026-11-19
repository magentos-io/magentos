# Web shell

A terminal in the web console, like a cloud provider's browser shell: `bash`
in a container that has the `magentos` command line, `git`, and `jq`, already
pointed at the API and signed in with your token. What you type goes to the
container and what it prints comes back, over one WebSocket.

It is **off unless a deployment turns it on twice**:

| Flag | Where | Effect |
| --- | --- | --- |
| `MAGENTOS_SHELL=1` | Build (`docker build --build-arg`, Compose variable) | Builds `magentos-shell`, the API's `shell` feature, and the console's Shell screen (`VITE_MAGENTOS_SHELL=1`). Without it, none of them exists: the screen is not in the bundle, and the API never offers the shell |
| `MAGENTOS_SHELL_ENABLED=true` | API environment | Lists `io.magentos.shell.use` in `GET /v1/me`, for the operator only. Without it, the console hides the screen and the shell refuses every session |

The API's answer is the only switch the shell reads, so turning
`MAGENTOS_SHELL_ENABLED` off closes the shell to new sessions without
touching its container.

## Run it

```bash
MAGENTOS_SHELL=1 MAGENTOS_SHELL_ENABLED=true \
  docker compose --profile shell up --build api web shell
# open http://127.0.0.1:8081/shell, or press g x
```

The `web` container forwards `/shell/ws` to the `shell` service. The API's
own console on `:8080` does not, so the screen says no shell answers there.

To work on it from source, with the API built with `--features shell`:

```bash
cargo run -p magentos-api --features shell        # with MAGENTOS_SHELL_ENABLED=true
cargo build -p magentos-cli                       # the `magentos` the sessions run
PATH="$PWD/target/debug:$PATH" MAGENTOS_API_URL=http://127.0.0.1:8080 \
  cargo run -p magentos-shell                      # listens on 127.0.0.1:8083
cd web && VITE_MAGENTOS_SHELL=1 npm run dev        # proxies /shell/ws to :8083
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
- `crates/magentos-api`: the `shell` feature and `MAGENTOS_SHELL_ENABLED`,
  in `routes/v1/me.rs`.
- `web/src/features/shell/ShellPage.tsx`, `web/src/api/shell.ts`, and
  `web/src/domain/shell.ts`: the screen, the socket, and its states.
