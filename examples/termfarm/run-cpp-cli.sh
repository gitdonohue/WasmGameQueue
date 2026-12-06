#!/usr/bin/env bash
# Fetches the dependencies, builds (first run) and starts the C++ termbox2 TUI of TermFarm.
# Linux, macOS and WSL only: termbox2 needs a POSIX terminal. Options are passed to the game (see --help).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
build="$here/frontend/cpp/build"

"$here/../../runtimes/cpp/scripts/fetch-deps.sh"
cmake -S "$here/frontend/cpp" -B "$build" -DCMAKE_BUILD_TYPE=Release -DTERMFARM_BUILD_TESTS=OFF
cmake --build "$build" --target termfarm
exec "$build/termfarm" "$@"
