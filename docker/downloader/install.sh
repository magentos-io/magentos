#!/bin/sh
# Installs the Magentos command line client from a Magentos downloader.
#
#   curl -fsSL __MAGENTOS_DOWNLOAD_URL__/install.sh | sh
#   curl -fsSL __MAGENTOS_DOWNLOAD_URL__/install.sh | sh -s -- --tui
#
# --tui installs the build with the terminal console (`magentos tui`) and the
# agent runner (`magentos run`). MAGENTOS_DOWNLOAD_URL and MAGENTOS_INSTALL_DIR
# override the server and the directory (default ~/.local/bin).
set -eu

base="${MAGENTOS_DOWNLOAD_URL:-__MAGENTOS_DOWNLOAD_URL__}"
dir="${MAGENTOS_INSTALL_DIR:-$HOME/.local/bin}"
flavor=cli

fail() {
    echo "magentos install: $*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case "$1" in
        --tui) flavor=tui ;;
        --cli) flavor=cli ;;
        --dir)
            [ $# -ge 2 ] || fail "--dir needs a directory"
            dir="$2"
            shift
            ;;
        -h | --help)
            echo "usage: install.sh [--cli | --tui] [--dir DIR]"
            exit 0
            ;;
        *) fail "unknown option $1 (expected --cli, --tui, or --dir DIR)" ;;
    esac
    shift
done

os="$(uname -s)"
case "$os" in
    Linux) ;;
    Darwin)
        fail "this server has Linux and Windows builds only. On macOS, download
the macos-arm64 asset of a GitHub release (https://github.com/magentos-io/magentos/releases)
or build it: cargo install --git https://github.com/magentos-io/magentos magentos-cli --features tui,runner"
        ;;
    *) fail "no build for $os; on Windows, run install.ps1 from PowerShell" ;;
esac

case "$(uname -m)" in
    x86_64 | amd64) platform=linux-x86_64 ;;
    aarch64 | arm64) platform=linux-arm64 ;;
    *) fail "no build for $(uname -m) Linux" ;;
esac

if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -q -O "$2" "$1"; }
else
    fail "curl or wget is required"
fi

if command -v sha256sum >/dev/null 2>&1; then
    digest() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
    digest() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
    fail "sha256sum or shasum is required to verify the download"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

url="$base/downloads/$flavor/$platform/magentos"
echo "Downloading $url"
fetch "$url" "$tmp/magentos" || fail "cannot download $url"
fetch "$url.sha256" "$tmp/magentos.sha256" || fail "cannot download $url.sha256"
fetch "$base/version" "$tmp/version" 2>/dev/null || true

expected="$(cut -d ' ' -f 1 <"$tmp/magentos.sha256")"
actual="$(digest "$tmp/magentos")"
[ "$expected" = "$actual" ] || fail "checksum mismatch for $url (expected $expected, got $actual)"

mkdir -p "$dir"
chmod 0755 "$tmp/magentos"
mv -f "$tmp/magentos" "$dir/magentos"
version="$(cat "$tmp/version" 2>/dev/null || true)"
echo "Installed magentos ${version:+$version }($flavor) to $dir/magentos"

case ":$PATH:" in
    *":$dir:"*) ;;
    *) echo "Add $dir to your PATH to run \`magentos\`." ;;
esac
