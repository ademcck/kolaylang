#!/bin/sh
# Packages the extension with the kolay program inside: sh package.sh <kolay file> <win32-x64 | linux-x64 | darwin-arm64>
set -e
cd "$(dirname "$0")"
rm -rf bin; mkdir bin
case "$2" in win32*) name=kolay.exe ;; *) name=kolay ;; esac
cp "$1" "bin/$name"; chmod 755 "bin/$name"
npm run -s build
npx vsce package --target "$2" --no-dependencies --allow-missing-repository --skip-license -o "../kolay-$2.vsix"
