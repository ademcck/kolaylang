#!/bin/sh
# Installs Kolay on Linux and macOS, or moves it to the newest version:
#   curl -fsSL https://kolaylang.com/install.sh | sh
# It needs no administrator: the program goes to ~/.kolay/bin, and that folder is added to the PATH.
# KOLAY_VERSION=0.9.0 takes a certain version. To remove Kolay again: kolay uninstall
set -eu

fail() { echo "kolay was not installed: $*" >&2; exit 1; }

get() {
    if command -v curl > /dev/null; then curl -fsSL --retry 3 -o "$2" "$1"
    elif command -v wget > /dev/null; then wget -qO "$2" "$1"
    else fail "curl or wget is needed"; fi || fail "cannot download $1"
}

# Everything is in a function, so that nothing runs if only a part of this file arrived.
main() {
    case "$(uname -s) $(uname -m)" in
        "Linux x86_64" | "Linux amd64") system=linux-x64 ;;
        "Linux aarch64" | "Linux arm64") system=linux-arm64 ;;
        "Darwin arm64") system=macos-arm64 ;;
        # A terminal that runs in the Intel mode of a newer Mac
        "Darwin x86_64") [ "$(sysctl -n hw.optional.arm64 2> /dev/null || echo 0)" = 1 ] || fail "there is no ready file for Macs with Intel. To build it yourself: https://github.com/ademcck/kolaylang"
            system=macos-arm64 ;;
        *) fail "there is no ready file for $(uname -s) $(uname -m). On Windows see https://kolaylang.com/download" ;;
    esac
    [ -n "${HOME:-}" ] || fail "HOME is not set"

    from="${KOLAY_RELEASES:-https://github.com/ademcck/kolaylang/releases}"
    if [ -n "${KOLAY_VERSION:-}" ]; then from="$from/download/v${KOLAY_VERSION#v}"; else from="$from/latest/download"; fi
    file="kolay-$system.tar.gz"
    dir="$HOME/.kolay/bin"
    mkdir -p "$dir" || fail "cannot create $dir"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp" "$dir/kolay-new"' EXIT

    echo "downloading $file"
    get "$from/checksums.txt" "$tmp/checksums.txt"
    get "$from/$file" "$tmp/$file"
    want="$(awk -v f="$file" '$2 == f || $2 == "*" f { print $1 }' "$tmp/checksums.txt")"
    if command -v sha256sum > /dev/null; then got="$(sha256sum "$tmp/$file")"; else got="$(shasum -a 256 "$tmp/$file")"; fi
    [ -n "$want" ] && [ "${got%% *}" = "$want" ] || fail "$file is not what was published. Try again, the download may have been damaged"

    tar -xzf "$tmp/$file" -C "$tmp"
    # Copied beside the old one and renamed, so a kolay that is running is not disturbed.
    cp "$tmp/kolay-$system/kolay" "$dir/kolay-new"
    chmod 755 "$dir/kolay-new"
    version="$("$dir/kolay-new" --version)" || fail "it does not run on this system. It needs a Linux with glibc 2.35 or newer, or macOS on Apple silicon"
    mv -f "$dir/kolay-new" "$dir/kolay"
    echo "installed $version in $dir"
    "$dir/kolay" setup
}

main
