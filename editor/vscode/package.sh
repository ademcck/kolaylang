#!/bin/sh
# Packages the extension with the kolay program inside: sh package.sh <kolay file> <win32-x64 | linux-x64 | linux-arm64 | darwin-arm64>
# Without arguments it has no program inside and works on every system where Kolay is installed.
set -e
cd "$(dirname "$0")"
rm -rf bin
if [ $# = 2 ]; then
    case "$2" in win32*) name=kolay.exe ;; *) name=kolay ;; esac
    mkdir bin; cp "$1" "bin/$name"; chmod 755 "bin/$name"
fi
cp ../../LICENSE-MIT LICENSE.txt
cp ../../LICENSE-APACHE ../../THIRD-PARTY.txt ../../CHANGELOG.md .
npm run -s build
npx vsce package ${2:+--target "$2"} --no-dependencies -o "../kolay-${2:-any}.vsix"
