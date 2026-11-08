#!/usr/bin/env bash
# End-to-end run of the real Magentos binaries against a throwaway database and
# the fake GitHub in scripts/fake_github.py.
#
# Usage: scripts/e2e.sh
#
# Needs bash, curl, Python 3 (standard library only), cargo, and a PostgreSQL
# whose role may create databases; the local Docker Compose one qualifies:
#   docker compose up -d postgres
#
# Environment:
#   E2E_ADMIN_DATABASE_URL  server used to create and drop the throwaway database
#                           (default postgres://magentos:magentos@127.0.0.1:5432/magentos)
#   E2E_PSQL                command that runs psql against that server; default:
#                           local psql if installed, else psql in the compose container
#   E2E_SKIP_BUILD=1        reuse the binaries already in target/debug
#   E2E_KEEP=1              keep the database and the work directory for inspection
#
# Exits 0 only when every check passes. Nothing here touches real GitHub, the
# development database, or the CLI's selected-user file.

set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$ROOT"

ADMIN_URL=${E2E_ADMIN_DATABASE_URL:-postgres://magentos:magentos@127.0.0.1:5432/magentos}
RUN="e2e_$(date +%s)_$$"
DATABASE="magentos_${RUN}"
DATABASE_URL="${ADMIN_URL%/*}/${DATABASE}"
# Relative, so that native Windows programs and Git Bash read the same path.
WORK="target/e2e/${RUN}"
mkdir -p "$WORK/config"

PYTHON=""
for candidate in python3 python; do
  if command -v "$candidate" >/dev/null 2>&1 &&
    "$candidate" -c 'import sys; sys.exit(sys.version_info < (3, 9))' >/dev/null 2>&1; then
    PYTHON=$candidate
    break
  fi
done
[[ -n $PYTHON ]] || { echo "e2e: Python 3.9 or later is required" >&2; exit 2; }

if [[ -n ${E2E_PSQL:-} ]]; then
  read -r -a PSQL <<<"$E2E_PSQL"
elif command -v psql >/dev/null 2>&1; then
  PSQL=(psql "$ADMIN_URL")
else
  PSQL=(docker compose exec -T postgres psql -U magentos -d magentos)
fi
sql() { "${PSQL[@]}" -v ON_ERROR_STOP=1 -qtAc "$1"; }

API_PID=""
FAKE_PID=""
# stop PID: ends a background process. Git Bash's `kill` does not reach a
# native Windows program, so there it goes through taskkill.
stop() {
  [[ -n $1 ]] || return 0
  if [[ -r /proc/$1/winpid ]] && command -v taskkill >/dev/null 2>&1; then
    taskkill //F //T //PID "$(cat "/proc/$1/winpid")" >/dev/null 2>&1 || true
  else
    kill "$1" 2>/dev/null || true
  fi
  wait "$1" 2>/dev/null || true
}
cleanup() {
  local status=$?
  stop "$API_PID"
  stop "$FAKE_PID"
  if [[ ${E2E_KEEP:-} == 1 ]]; then
    echo "e2e: kept database ${DATABASE} and ${WORK}" >&2
  else
    sql "DROP DATABASE IF EXISTS ${DATABASE} WITH (FORCE)" >/dev/null 2>&1 || true
    rm -rf "$WORK"
  fi
  exit "$status"
}
trap cleanup EXIT

# --- helpers -----------------------------------------------------------------

cat >"$WORK/read_field.py" <<'PY'
import json, sys
value = json.load(open(sys.argv[1], encoding="utf-8"))
for part in filter(None, sys.argv[2].split(".")):
    if isinstance(value, list):
        value = value[int(part)] if -len(value) <= int(part) < len(value) else None
    elif isinstance(value, dict):
        value = value.get(part)
    else:
        value = None
if value is None:
    print("null")
elif isinstance(value, (dict, list, bool)):
    print(json.dumps(value))
else:
    print(value)
PY

PASSED=0
FAILED=0
pass() { PASSED=$((PASSED + 1)); printf '  ok   %s\n' "$1"; }
fail() { FAILED=$((FAILED + 1)); printf '  FAIL %s\n' "$1"; [[ -n ${2:-} ]] && printf '       %s\n' "$2"; return 0; }

# check NAME ACTUAL EXPECTED
check() {
  if [[ $2 == "$3" ]]; then pass "$1"; else fail "$1" "expected '$3', got '$2'"; fi
}

uuid() { "$PYTHON" -c 'import uuid; print(uuid.uuid4())'; }
free_port() {
  "$PYTHON" -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

# api METHOD PATH [BODY] [IDEMPOTENCY_KEY]: sets STATUS; the body lands in $WORK/body.
api() {
  local args=(-sS -o "$WORK/body" -w '%{http_code}' -X "$1" "$API$2"
    -H 'content-type: application/json' -H "x-request-id: ${REQUEST_ID:-$RUN}")
  [[ -n ${3:-} ]] && args+=(--data "$3")
  [[ -n ${4:-} ]] && args+=(-H "Idempotency-Key: $4")
  STATUS=$(curl "${args[@]}")
}
# field PATH: reads a dotted path from the last response body.
field() { "$PYTHON" -I "$WORK/read_field.py" "$WORK/body" "${1:-}"; }

# fake METHOD PATH [BODY]: drives the fake GitHub's control API.
fake() {
  local args=(-sS -o "$WORK/body" -w '%{http_code}' -X "$1" "$FAKE/_fake$2" -H 'content-type: application/json')
  [[ -n ${3:-} ]] && args+=(--data "$3")
  STATUS=$(curl "${args[@]}")
}
github_requests() { fake GET /requests; "$PYTHON" -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["requests"]))' "$WORK/body"; }

# cli ARGS...: the real CLI, isolated from the developer's selected user.
cli() {
  MAGENTOS_API_URL="$API" MAGENTOS_USER_ID="" XDG_CONFIG_HOME="$WORK/config" \
    "$CLI" "$@" >"$WORK/body"
}

wait_for() { # wait_for DESCRIPTION COMMAND...
  local description=$1
  shift
  for _ in $(seq 1 120); do
    if "$@" >/dev/null 2>&1; then return 0; fi
    sleep 0.5
  done
  echo "e2e: timed out waiting for ${description}" >&2
  return 1
}

# --- start everything --------------------------------------------------------

if [[ ${E2E_SKIP_BUILD:-} != 1 ]]; then
  echo "e2e: building magentos-api and magentos-cli" >&2
  cargo build --quiet -p magentos-api -p magentos-cli
fi
CLI=target/debug/magentos-cli
SERVER=target/debug/magentos-api

sql "CREATE DATABASE ${DATABASE}" >/dev/null

TOKEN="fake_token_$(uuid | tr -d '-')"
"$PYTHON" scripts/fake_github.py --port-file "$WORK/fake.port" --token "$TOKEN" 2>"$WORK/fake.log" &
FAKE_PID=$!
wait_for "the fake GitHub" test -s "$WORK/fake.port"
FAKE="http://127.0.0.1:$(cat "$WORK/fake.port")"

API_PORT=$(free_port)
API="http://127.0.0.1:${API_PORT}"
DATABASE_URL="$DATABASE_URL" \
  MAGENTOS_BIND_ADDRESS="127.0.0.1:${API_PORT}" \
  MAGENTOS_SECRET_KEY="$("$PYTHON" -c 'import base64, os; print(base64.b64encode(os.urandom(32)).decode())')" \
  MAGENTOS_SECRET_KEY_VERSION=e2e \
  MAGENTOS_TRACKER_ALLOW_PRIVATE_HOSTS=1 \
  RUST_LOG="${RUST_LOG:-magentos_api=info}" \
  "$SERVER" >"$WORK/api.log" 2>&1 &
API_PID=$!
wait_for "the API" curl -fsS "$API/readyz"

echo "e2e: database ${DATABASE}, API ${API}, fake GitHub ${FAKE}" >&2

# --- setup -------------------------------------------------------------------

echo "setup"
api GET /readyz
check "the API is ready on a freshly migrated database" "$STATUS" 204

cli organizations create --name e2e
ORGANIZATION=$(field id)
cli projects create --name e2e --owner-type organization --owner-id "$ORGANIZATION"
PROJECT=$(field id)
check "an organization and its project are created through the CLI" "$(field owner.owner_id)" "$ORGANIZATION"

fake POST /repos '{"owner": "acme", "name": "app"}'
BASE_SHA=$(field root_sha)

printf '%s' "$TOKEN" | cli connections create --name fake-github --owner-type project \
  --owner-id "$PROJECT" --provider github --auth-method personal-access-token \
  --provider-config "{\"base_url\": \"$FAKE\"}" --credential-stdin
CONNECTION=$(field id)
if grep -q "$TOKEN" "$WORK/body"; then
  fail "creating a connection does not echo its credential"
else
  pass "creating a connection does not echo its credential"
fi

cli repositories create --project-id "$PROJECT" --name app \
  --git-remote-url https://github.com/acme/app.git --connection-id "$CONNECTION"
REPOSITORY=$(field id)
check "the repository uses the connection" "$(field connection_id)" "$CONNECTION"

cli tasks create --repository-id "$REPOSITORY" --title "first task" --base-sha "$BASE_SHA"
TASK=$(field id)
check "a task starts ready" "$(field status)" ready

AGENT_A=$(uuid)
AGENT_B=$(uuid)

# --- leases ------------------------------------------------------------------

echo "leases"
api POST "/v1/tasks/$TASK/claim" "{\"agent_id\": \"$AGENT_A\", \"requested_lease_seconds\": 120}" claim-a
check "agent A claims the task at epoch 1" "$STATUS $(field lease_epoch)" "200 1"
FIRST_EXPIRY=$(field expires_at)

api POST "/v1/tasks/$TASK/claim" "{\"agent_id\": \"$AGENT_A\", \"requested_lease_seconds\": 120}" claim-a
check "a repeated claim replays the same lease" "$STATUS $(field lease_epoch) $(field expires_at)" "200 1 $FIRST_EXPIRY"

api POST "/v1/tasks/$TASK/claim" "{\"agent_id\": \"$AGENT_B\", \"requested_lease_seconds\": 120}" claim-b
check "agent B cannot claim a leased task" "$STATUS $(field code)" "409 CONFLICT"

api POST "/v1/tasks/$TASK/renew" "{\"agent_id\": \"$AGENT_B\", \"lease_epoch\": 1, \"requested_lease_seconds\": 120}" renew-b
check "agent B cannot renew agent A's lease" "$STATUS $(field code)" "409 CONFLICT"

api POST "/v1/tasks/$TASK/renew" "{\"agent_id\": \"$AGENT_A\", \"lease_epoch\": 2, \"requested_lease_seconds\": 120}" renew-stale
check "a wrong epoch is refused as stale" "$STATUS $(field code)" "409 STALE_LEASE"

api POST "/v1/tasks/$TASK/renew" "{\"agent_id\": \"$AGENT_A\", \"lease_epoch\": 1, \"requested_lease_seconds\": 120}" renew-a
check "the holder renews at its epoch" "$STATUS $(field lease_epoch)" "200 1"

# --- proposing a change ------------------------------------------------------

echo "changes"
propose_body() { # AGENT EPOCH SHA BRANCH
  printf '{"agent_id": "%s", "lease_epoch": %s, "result_sha": "%s", "branch": "%s"}' "$1" "$2" "$3" "$4"
}
BRANCH=magentos/task-1

fake POST /repos/acme/app/commits "{\"parents\": [\"$BASE_SHA\"]}"
DANGLING=$(field sha)
BEFORE=$(github_requests)
api POST "/v1/tasks/$TASK/changes" "$(propose_body "$AGENT_B" 1 "$DANGLING" "$BRANCH")" propose-b
check "a caller without the lease is refused" "$STATUS $(field code)" "409 CONFLICT"
check "... before Magentos calls the Git host" "$(github_requests)" "$BEFORE"

api POST "/v1/tasks/$TASK/changes" "$(propose_body "$AGENT_A" 1 "$DANGLING" "$BRANCH")" propose-missing
check "a branch the host does not know is not found" "$STATUS $(field code)" "404 NOT_FOUND"

fake POST /repos/acme/app/commits "{\"parents\": [\"$BASE_SHA\"], \"branch\": \"$BRANCH\"}"
RESULT_SHA=$(field sha)
api POST "/v1/tasks/$TASK/changes" "$(propose_body "$AGENT_A" 1 "$DANGLING" "$BRANCH")" propose-wrong
check "a result the branch does not point at is a conflict" "$STATUS $(field code)" "409 CONFLICT"
if field message | grep -q "$RESULT_SHA"; then
  pass "... that names where the branch points"
else
  fail "... that names where the branch points" "$(field message)"
fi

REQUEST_ID="${RUN}-propose" api POST "/v1/tasks/$TASK/changes" \
  "$(propose_body "$AGENT_A" 1 "$RESULT_SHA" "$BRANCH")" propose-a
CHANGE=$(field id)
check "the holder proposes the branch's commit" "$STATUS $(field status)" "201 proposed"

fake POST /repos/acme/app/commits "{\"parents\": [\"$RESULT_SHA\"], \"branch\": \"$BRANCH\"}"
BEFORE=$(github_requests)
api POST "/v1/tasks/$TASK/changes" "$(propose_body "$AGENT_A" 1 "$RESULT_SHA" "$BRANCH")" propose-a
check "a retry after the branch moved replays the change" "$STATUS $(field id)" "201 $CHANGE"
check "... without asking the Git host again" "$(github_requests)" "$BEFORE"

api POST "/v1/tasks/$TASK/changes" "$(propose_body "$AGENT_A" 1 "$RESULT_SHA" "$BRANCH")" propose-again
check "a second proposal with a new key is a conflict" "$STATUS $(field code)" "409 CONFLICT"

cli tasks get --task-id "$TASK"
check "the task moved to change_proposed" "$(field status)" change_proposed

cli changes get --change-id "$CHANGE"
check "the change pins the task's base and the result" "$(field base_sha) $(field result_sha)" "$BASE_SHA $RESULT_SHA"

api GET "/v1/logs?request_id=${RUN}-propose&operation=changes.propose&table=changes"
check "the change log attributes the proposal to its request" "$(field entries.0.record_key)" "$CHANGE"

# --- changing a repository's connection ----------------------------------------

echo "repository connection"
printf '%s' "wrong_token" | cli connections create --name wrong-token --owner-type project \
  --owner-id "$PROJECT" --provider github --auth-method personal-access-token \
  --provider-config "{\"base_url\": \"$FAKE\"}" --credential-stdin
WRONG=$(field id)

cli repositories set-connection --repository-id "$REPOSITORY" --connection-id "$WRONG"
check "the CLI points the repository at another connection" "$(field connection_id)" "$WRONG"

api GET "/v1/logs/repository/$REPOSITORY?operation=repositories.set_connection"
check "the change log keeps the old and the new connection" \
  "$(field entries.0.delta.connection_id.before) $(field entries.0.delta.connection_id.after)" \
  "$CONNECTION $WRONG"

cli tasks create --repository-id "$REPOSITORY" --title "second task" --base-sha "$BASE_SHA"
SECOND=$(field id)
api POST "/v1/tasks/$SECOND/claim" "{\"agent_id\": \"$AGENT_B\", \"requested_lease_seconds\": 120}" claim-second
fake POST /repos/acme/app/commits "{\"parents\": [\"$BASE_SHA\"], \"branch\": \"magentos/task-2\"}"
SECOND_SHA=$(field sha)
api POST "/v1/tasks/$SECOND/changes" "$(propose_body "$AGENT_B" 1 "$SECOND_SHA" magentos/task-2)" propose-second-1
check "the next Git host call uses the new connection's credential" "$STATUS $(field code)" "502 PROVIDER_ERROR"

cli repositories set-connection --repository-id "$REPOSITORY" --connection-id "$CONNECTION"
api POST "/v1/tasks/$SECOND/changes" "$(propose_body "$AGENT_B" 1 "$SECOND_SHA" magentos/task-2)" propose-second-2
check "switching back restores verification" "$STATUS $(field status)" "201 proposed"

api POST /v1/projects '{"name": "other", "owner": {"owner_type": "organization", "owner_id": "'"$ORGANIZATION"'"}}' other-project
OTHER_PROJECT=$(field id)
printf '%s' "$TOKEN" | cli connections create --name foreign --owner-type project \
  --owner-id "$OTHER_PROJECT" --provider github --auth-method personal-access-token \
  --provider-config "{\"base_url\": \"$FAKE\"}" --credential-stdin
FOREIGN=$(field id)
api PUT "/v1/repositories/$REPOSITORY/connection" "{\"connection_id\": \"$FOREIGN\"}" set-foreign
check "a connection of another project is refused" "$STATUS $(field code)" "409 CONFLICT"

api GET "/v1/connections/$CONNECTION"
if grep -q "$TOKEN" "$WORK/body"; then
  fail "reading a connection never returns its credential"
else
  pass "reading a connection never returns its credential"
fi

# --- summary -----------------------------------------------------------------

echo
echo "e2e: ${PASSED} passed, ${FAILED} failed"
if ((FAILED > 0)); then
  echo "e2e: API log in ${WORK}/api.log (kept: rerun with E2E_KEEP=1 to inspect)" >&2
  exit 1
fi
