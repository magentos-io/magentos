#!/bin/sh
# Prepares the local OpenBao for the API (docs/SECRETS.md), and can run again:
# each step checks first. It initialises the vault once and keeps the root
# token in $STATE (a volume only this container mounts), enables KV v2 at
# magentos/, writes the magentos-api policy, which reaches that mount only,
# and creates the magentos-api AppRole. The role and secret ids go to
# $APPROLE, which the API mounts read-only.
set -eu

export BAO_ADDR="${BAO_ADDR:-http://openbao:8200}"
STATE="${STATE:-/bootstrap/state}"
APPROLE="${APPROLE:-/bootstrap/approle}"
MOUNT="${MAGENTOS_OPENBAO_MOUNT:-magentos}"

umask 077
mkdir -p "$STATE" "$APPROLE"

# `bao status` exits 1 while the server cannot be reached, 2 while sealed.
tries=0
while :; do
  code=0
  bao status >/dev/null 2>&1 || code=$?
  [ "$code" -ne 1 ] && break
  tries=$((tries + 1))
  if [ "$tries" -ge 60 ]; then
    echo "OpenBao did not answer at $BAO_ADDR" >&2
    exit 1
  fi
  sleep 1
done

if bao status -format=json | grep -q '"initialized": false'; then
  echo "initialising OpenBao"
  bao operator init -recovery-shares=1 -recovery-threshold=1 -format=json >"$STATE/init.json"
fi
if [ ! -s "$STATE/init.json" ]; then
  echo "OpenBao is initialised, but $STATE/init.json is missing: remove the openbao-data volume to start over" >&2
  exit 1
fi
BAO_TOKEN="$(sed -n 's/.*"root_token": *"\([^"]*\)".*/\1/p' "$STATE/init.json")"
export BAO_TOKEN

tries=0
until bao status -format=json | grep -q '"sealed": false'; do
  tries=$((tries + 1))
  if [ "$tries" -ge 30 ]; then
    echo "OpenBao stays sealed: check MAGENTOS_OPENBAO_SEAL_KEY" >&2
    exit 1
  fi
  sleep 1
done

if ! bao secrets list -format=json | grep -q "\"$MOUNT/\""; then
  bao secrets enable -path="$MOUNT" -version=2 kv
fi

bao policy write magentos-api - <<POLICY
path "$MOUNT/data/*" {
  capabilities = ["create", "read", "update", "delete"]
}
path "$MOUNT/metadata/*" {
  capabilities = ["read", "list", "delete"]
}
POLICY

if ! bao auth list -format=json | grep -q '"approle/"'; then
  bao auth enable approle
fi
bao write auth/approle/role/magentos-api \
  token_policies=magentos-api token_ttl=1h token_max_ttl=4h \
  secret_id_ttl=0 secret_id_num_uses=0 >/dev/null

bao read -field=role_id auth/approle/role/magentos-api/role-id >"$APPROLE/role-id"
if [ ! -s "$APPROLE/secret-id" ]; then
  bao write -f -field=secret_id auth/approle/role/magentos-api/secret-id >"$APPROLE/secret-id"
fi
# The API runs as another user: it reads the ids, nothing else.
chmod 0755 "$APPROLE"
chmod 0644 "$APPROLE/role-id" "$APPROLE/secret-id"
echo "OpenBao is ready: KV v2 at $MOUNT/, AppRole magentos-api"
