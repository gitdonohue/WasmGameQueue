# TermFarm — WasmGameQueue Example Game

An end-to-end idle farming game built on **WasmGameQueue**, adapting the game mechanics and crop/market balance of [**indium114/termfarm**](https://github.com/indium114/termfarm) into a multi-language WebAssembly Component architecture. **All game logic and static balance data is written in Rust (`examples/termfarm/gamelogic/`)**. The front-ends use several languages, and each one hosts the same `.wasm` artifact. [`termfarm2`](../termfarm2/README.md) is the same game with the logic written in C#.

| Part | Language | Location |
| --- | --- | --- |
| Game logic (WebAssembly Component) | **Rust** (`wit-bindgen`, `wasm32-unknown-unknown`) | `gamelogic/logic` |
| Static balance data + live-ops overlays | **Rust** | `gamelogic/data` |
| Terminal UI on the Rust runtime | Rust + ratatui | `frontend/rust/` |
| Terminal UI on the .NET runtime | C# + Termina | `frontend/dotnet/src/TermFarm.Cli` |
| Terminal UI on the C++ runtime | C++20 + [termbox2](https://github.com/termbox/termbox2) | `frontend/cpp/` |
| Desktop UI on the .NET runtime | C# + WinUI 3 | `frontend/dotnet/src/TermFarm.App` |
| Web UI on the browser runtime ([play online](https://gitdonohue.github.io/WasmGameQueue/termfarm/)) | Rust (`wasm-bindgen`) + JavaScript | `frontend/web/` |

- **Guest Game Logic (`examples/termfarm/gamelogic/logic/`)**: Authored in **Rust** (`wasm32-unknown-unknown` + `wit-bindgen`) implementing [`wit/game-queue.wit`](../../wit/game-queue.wit) (`wasm-game-queue:core@0.1.0`) with zero ambient WASI or host function imports, compiled into [`artifacts/termfarm_logic.wasm`](artifacts/termfarm_logic.wasm). Computes all simulation rules, derived market/barn metrics, and deterministic domain event messages.
- **Rust-Authored Static Data Packs (`examples/termfarm/gamelogic/data/`)**: All 13 `termfarm` crops (`wheat`, `carrot`, `corn`, `potato`, `tomato`, `strawberry`, `grape`, `watermelon`, `broccoli`, `avocado`, `mango`, `cantaloupe`, `lemon`), economy/plot/market parameters, and the **Harvest Festival** `DataLoadMode.Overlay` live-ops patch (adding `🎃 pumpkin` and seasonal prices) are authored in Rust and compiled by `gamelogic/packager/` into canonical binary `.wgqv` `StructuredValue` packs + [`artifacts/catalog.json`](artifacts/catalog.json). Neither the .NET nor the Rust host contains any game balance data. Both hosts load packs in-band via `LoadStaticData` queue commands with SHA-256 verification.
- **Next-Event Sparse Fast-Forwarding**: Every command and autonomous step returns `event-schedule::after-ticks(delta)` pointing to the earliest maturing crop or autonomous market rotation. Live 1 Hz client ticks make **zero** WASM calls on idle seconds, and server validation replays hours of offline play in milliseconds.
- **Cross-Platform Terminal UI CLI (`examples/termfarm/frontend/dotnet/src/TermFarm.Cli/`)**: `.NET 10` reactive Terminal UI built with [**Termina**](https://github.com/Aaronontheweb/termina) (`ReactiveViewModel` + `ReactivePage` + `ProgressBarNode`), featuring **Farm**, **Inventory**, **Market**, and **Queue & Server Validation** tabs, full keyboard controls, time-warp shortcuts, and shared `.wgqi` autosave persistence.
- **Rust Terminal UI CLI (`examples/termfarm/frontend/rust/`)**: A 100% Rust host + front-end over [`runtimes/rust`](../../runtimes/rust), built with **ratatui**, with the same tabs and keys as the Termina CLI. `crates/client` (`termfarm-client`) is the game-data-free session controller; `crates/cli` (`termfarm-cli`, binary `termfarm`) is the TUI. Its `InitSession` profile matches the .NET client, so `.wgqi` archives replay identically on either host.
- **Windows Desktop UI (`examples/termfarm/frontend/dotnet/src/TermFarm.App/`)**: Native `.NET 10` **Windows App SDK (WinUI 3)** unpackaged desktop front-end sharing the exact same thin `TermFarm.Client` controller, Rust artifacts, and `.wgqi` session archive.

## Typed game data (`model/termfarm.wit`)

The game data that crosses the WIT boundary inside `structured-value` arenas is declared once in [`model/termfarm.wit`](model/termfarm.wit): the `command` and `event` variants, the `farm-view` response and the `crop-catalog` / `economy-config` static data packs. [`tools/wit-model-gen`](../../tools/wit-model-gen/README.md) generates typed codecs from it:

| Generated file | Used by |
| --- | --- |
| `gamelogic/logic/src/model.generated.rs` | The Rust guest (decodes commands and data packs, encodes events and the farm view) |
| `gamelogic/data/src/model.generated.rs` | The static data packs |
| `frontend/rust/crates/client/src/model.generated.rs` | The Rust client |
| `model/TermFarm.Model.generated.cs` (`TermFarm.Model` project) | The .NET clients |
| `frontend/cpp/src/model.generated.hpp` | The C++ client |

The component still exports only `wasm-game-queue:core/guest-logic` and `wit/game-queue.wit` is unchanged. `generate.ps1` passes `--binary`, so every record is a tightly packed binary blob (no field names on the wire) carried as the single `bytes-val` node of its `structured-value`; the layout is described in the [generator README](../../tools/wit-model-gen/README.md#binary-encoding---binary). The static data packs are about 6x smaller (the crops pack went from 1,817 to 241 bytes). The encoding is positional, so the guest, the clients and the data packs must be regenerated and rebuilt together, and `.wgqi` archives recorded before this change no longer decode. The guest's own `structured-state` snapshot is not part of the model and keeps its keyed encoding. After editing the WIT, run `build-models.bat` (or `pwsh model/generate.ps1`), then `build-gamelogic.bat`. The model is the same as [`termfarm2`](../termfarm2/model/termfarm2.wit)'s, so both guests stay interchangeable.

## Quick Start

On Windows, each front-end has a launcher in `examples/termfarm/`. The CLI launchers pass their arguments to the game:

| Front-end | Launcher |
| --- | --- |
| Rust ratatui CLI | `run-rust-cli.bat` |
| C++ termbox2 CLI (Linux, macOS, WSL) | `run-cpp-cli.sh` |
| .NET Termina CLI | `run-dotnet-cli.bat` |
| WinUI 3 desktop app | `run-desktop.bat` |

`build-gamelogic.bat` rebuilds the game logic and static data artifacts (it runs `gamelogic/build.ps1`). `build-models.bat` regenerates the typed model code from `model/termfarm.wit` (see below); pass `-Check` to only verify it is up to date.

### Run the Cross-Platform Termina Terminal UI (CLI)

```powershell
dotnet run --project examples/termfarm/frontend/dotnet/src/TermFarm.Cli/TermFarm.Cli.csproj
```

CLI options: `--new` (start fresh), `--seed <u64>`, `--save <path>`, `--no-save`, `--paused`, `--help`.

### Run the Rust ratatui Terminal UI (CLI)

```powershell
cd examples/termfarm/frontend/rust
. ./env.ps1   # Windows only: finds MSVC/SDK libs when LIB is unset
cargo run --release -p termfarm-cli -- [options]
```

Or run `examples/termfarm/run-rust-cli.bat`. Same options as above, plus `--artifacts <dir>` (default: `examples/termfarm/artifacts`, or `$TERMFARM_ARTIFACTS`). The Rust CLI autosaves to `%LOCALAPPDATA%/WasmGameQueue/TermFarm/termfarm-session.wgqi`. Rust tests: `cargo test` in `examples/termfarm/frontend/rust`.

### Run the C++ termbox2 Terminal UI (CLI)

`frontend/cpp/` is a TermFarm front-end on the C++20 runtime ([`runtimes/cpp`](../../runtimes/cpp/README.md)) with a [termbox2](https://github.com/termbox/termbox2) TUI. It has the same tabs, keys, options and `.wgqi` autosave as the Rust and .NET CLIs, and archives replay identically across all of them. `frontend/cpp/src/controller.*` is the game-data-free session controller (its data types are generated, `frontend/cpp/src/model.generated.hpp`), `frontend/cpp/src/ui.*` draws onto an abstract cell canvas, and only `termbox_canvas.cpp` touches the terminal.

```bash
examples/termfarm/run-cpp-cli.sh [options]        # fetches the dependencies, builds and runs
```

or, by hand:

```bash
runtimes/cpp/scripts/fetch-deps.sh                # Wasmtime C API + termbox2.h into runtimes/cpp/third_party
cmake -S examples/termfarm/frontend/cpp -B examples/termfarm/frontend/cpp/build -DCMAKE_BUILD_TYPE=Release
cmake --build examples/termfarm/frontend/cpp/build
examples/termfarm/frontend/cpp/build/termfarm --new
```

termbox2 needs a POSIX terminal, so the interactive UI builds on Linux, macOS and WSL. On native Windows (MSVC) everything else builds, including the tests, and the headless mode works:

```powershell
termfarm --frame --new --keys "1pw" --tab farm --size 100x36   # play keys, print one frame as text
```

`--frame` is also handy for scripting and tests (`--keys` takes the keys of the footer; it never writes the default save unless `--save` is given). C++ tests: `ctest --test-dir examples/termfarm/frontend/cpp/build`.
### Run the Windows App SDK (WinUI 3) Desktop Game

```powershell
dotnet run --project examples/termfarm/frontend/dotnet/src/TermFarm.App/TermFarm.App.csproj
```

### Run End-to-End Integration Tests (Rust WASM Component on the .NET Runtime)

```powershell
dotnet test examples/termfarm/frontend/dotnet/tests/TermFarm.Tests/TermFarm.Tests.csproj
```

### Rebuild the Rust Game Logic & Static Data Artifacts

Pre-compiled artifacts (`artifacts/termfarm_logic.wasm`, `artifacts/data/*.wgqv`, and `artifacts/catalog.json`) are included. After editing `examples/termfarm/gamelogic/logic/` or `examples/termfarm/gamelogic/data/`, rebuild and repackage all artifacts with:

```powershell
pwsh -NoProfile -File examples/termfarm/gamelogic/build.ps1
```
