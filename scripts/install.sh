#!/bin/sh
# Puts the herdr-choose-tree binary at bin/herdr-choose-tree.
#
# `herdr plugin install` runs this as the build step; `herdr plugin link` does not, so
# run it yourself in a local checkout. It downloads the prebuilt binary for the version
# in herdr-plugin.toml, checks it against the release's SHA256SUMS, and builds with
# cargo when there is no binary for this machine or the download fails.
#
#   HERDR_CHOOSE_TREE_BUILD=source   skip the download and build with cargo
set -u

ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd) || exit 1
cd "$ROOT" || exit 1
NAME=herdr-choose-tree
TARGET="$ROOT/bin/$NAME"
RELEASES="https://github.com/laperlej/$NAME/releases/download"

say() { printf '%s: %s\n' "$NAME" "$*" >&2; }

version=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' herdr-plugin.toml | head -n 1)
[ -n "$version" ] || { say "cannot read the version from herdr-plugin.toml"; exit 1; }

asset_name() {
    case "$(uname -s)" in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *) return 1 ;;
    esac
    arch=$(uname -m)
    # Under Rosetta uname reports x86_64 on Apple silicon; prefer the native build.
    if [ "$os" = macos ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then
        arch=aarch64
    fi
    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) return 1 ;;
    esac
    echo "$NAME-$os-$arch"
}

fetch() { # url destination
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 2 --connect-timeout 15 --max-time 300 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -T 30 --tries=2 -O "$2" "$1"
    else
        say "neither curl nor wget is available"
        return 1
    fi
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    else
        shasum -a 256 "$1" | awk '{print $1}'
    fi
}

# Moves the file into place with one rename so a running tree never sees half a binary.
put_in_place() { # file
    mkdir -p "$ROOT/bin" || return 1
    staged="$ROOT/bin/.$NAME.$$"
    cp "$1" "$staged" && chmod 755 "$staged" || { rm -f "$staged"; return 1; }
    # Run it from bin/ rather than $TMPDIR, which can be mounted noexec.
    reported=$("$staged" --version 2>/dev/null)
    if [ "$reported" != "$NAME $version" ]; then
        rm -f "$staged"
        say "binary reports '$reported', expected '$NAME $version'"
        return 1
    fi
    mv -f "$staged" "$TARGET"
}

download() {
    asset=$(asset_name) || { say "no prebuilt binary for $(uname -s) $(uname -m)"; return 1; }
    tmp=$(mktemp -d) || return 1
    say "downloading $asset $version"
    status=1
    if fetch "$RELEASES/v$version/$asset" "$tmp/$asset" &&
        fetch "$RELEASES/v$version/SHA256SUMS" "$tmp/SHA256SUMS"; then
        expected=$(awk -v name="$asset" '$2 == name {print $1; exit}' "$tmp/SHA256SUMS")
        actual=$(sha256 "$tmp/$asset")
        if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
            say "checksum mismatch for $asset"
        elif put_in_place "$tmp/$asset"; then
            status=0
        fi
    else
        say "download failed"
    fi
    rm -rf "$tmp"
    return $status
}

build_from_source() {
    command -v cargo >/dev/null 2>&1 || { say "cargo is not installed"; return 1; }
    say "building from source with cargo"
    cargo build --release --locked && put_in_place "$ROOT/target/release/$NAME"
}

if [ "${HERDR_CHOOSE_TREE_BUILD:-}" != source ] && download; then
    say "installed $TARGET"
    exit 0
fi
if build_from_source; then
    say "installed $TARGET"
    exit 0
fi
say "could not install $NAME $version: no prebuilt binary, and building from source failed."
say "Install Rust from https://rustup.rs, then run: herdr plugin install laperlej/$NAME"
exit 1
