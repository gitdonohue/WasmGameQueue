#!/usr/bin/env bash
# Downloads the third-party dependencies of the C++ runtime and the TermFarm C++ front-end into
# runtimes/cpp/third_party/ (ignored by git):
#   - the Wasmtime C API (prebuilt release for this platform)
#   - termbox2.h, the single-header TUI library used by the TermFarm front-end
# Usage: runtimes/cpp/scripts/fetch-deps.sh [wasmtime-version]   (default v51.0.0)
set -euo pipefail

version="${1:-v51.0.0}"
third_party="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/third_party"
mkdir -p "$third_party"

case "$(uname -m)" in
    arm64|aarch64) cpu=aarch64 ;;
    *) cpu=x86_64 ;;
esac
case "$(uname -s)" in
    Darwin) target="$cpu-macos" ;;
    *) target="$cpu-linux" ;;
esac

name="wasmtime-$version-$target-c-api"
if [ -f "$third_party/$name/include/wasmtime.h" ]; then
    echo "Wasmtime C API already present: $third_party/$name"
else
    url="https://github.com/bytecodealliance/wasmtime/releases/download/$version/$name.tar.xz"
    echo "Downloading $url"
    curl -fL "$url" -o "$third_party/$name.tar.xz"
    tar -xf "$third_party/$name.tar.xz" -C "$third_party"
    rm "$third_party/$name.tar.xz"
fi

if [ -f "$third_party/termbox2.h" ]; then
    echo "termbox2.h already present: $third_party/termbox2.h"
else
    echo "Downloading termbox2.h"
    curl -fL "https://raw.githubusercontent.com/termbox/termbox2/master/termbox2.h" -o "$third_party/termbox2.h"
fi
