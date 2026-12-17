#!/usr/bin/env bash
# Sets the shared workspace version used by every Magentos crate.
# Called by semantic-release (prepare step) with the next release version.
set -euo pipefail

version="${1:?usage: set-version.sh <semver>}"

if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "invalid version: $version" >&2
  exit 1
fi

# Only the first top-level `version = "..."` line is rewritten: the
# [workspace.package] version inherited by all crates.
sed -i.bak -E '0,/^version = ".*"/s//version = "'"$version"'"/' Cargo.toml
rm -f Cargo.toml.bak

grep -q "^version = \"$version\"" Cargo.toml || {
  echo "failed to update Cargo.toml to $version" >&2
  exit 1
}

# The Helm chart is versioned with the release: its appVersion names the images
# it deploys by default.
chart=deploy/kubernetes/magentos/Chart.yaml
sed -i.bak -E "s/^version: .*/version: $version/; s/^appVersion: .*/appVersion: \"$version\"/" "$chart"
rm -f "$chart.bak"

# Refresh the workspace members' versions in Cargo.lock without upgrading
# any third-party dependency.
cargo update --workspace
