# TermFarm2 - WasmGameQueue Example Game (C# Game Logic)

`termfarm2` is the same game as [`termfarm`](../termfarm/README.md) (the mechanics and balance of [**indium114/termfarm**](https://github.com/indium114/termfarm)) with the same [`wit/game-queue.wit`](../../wit/game-queue.wit) contract. The difference is the language of the game logic: `termfarm` writes it in **Rust**, `termfarm2` writes it in **C#**. In both examples the front-ends use several languages and host the same `.wasm` artifact.

| Part | `termfarm` | `termfarm2` |
| --- | --- | --- |
| Game logic (WebAssembly Component) | **Rust** (`wit-bindgen`, `wasm32-unknown-unknown`) | **C#** (`componentize-dotnet`, NativeAOT-LLVM, `wasi-wasm`) |
| Static balance data + live-ops overlays | **Rust** (`gamelogic/data`) | **C#** (`gamelogic/data`) |
| Terminal UI on the Rust runtime | Rust + ratatui | Rust + ratatui |
| Terminal UI on the .NET runtime | C# + Termina | C# + Termina |
| Desktop UI on the .NET runtime | C# + WinUI 3 | - |

```text
examples/termfarm2/
  model/                     termfarm2.wit: commands, events, farm view and static data, plus generated .NET codecs
    termfarm2.wit            The game data model (input of tools/wit-model-gen)
    generate.ps1             Regenerates the Rust, C# guest and C# host codecs
    TermFarm2.Model          Generated .NET codecs used by the client and the data packager
  gamelogic/                 100% C#: game rules, balance data, packaging
    logic/                   TermFarm2.Logic   -> termfarm2_logic.wasm (WASM Component, exports guest-logic)
    data/                    TermFarm2.Data    -> canonical WGQ-VAL packs (base crops/economy + Harvest Festival overlay)
    packager/                TermFarm2.Packager -> artifacts/ (wasm + data/*.wgqv + catalog.json)
    build.ps1                Build everything end to end
  artifacts/                 Pre-built, digest-verified artifacts (checked in)
  frontend/                  Front-ends
    rust/                    Rust front-end on runtimes/rust
      crates/client/         termfarm2-client  - game-data-free session controller over runtimes/rust
      crates/cli/            termfarm2-cli     - ratatui terminal UI (binary: `termfarm2`)
    dotnet/                  .NET front-end on runtimes/dotnet
      src/TermFarm2.Client/  game-data-free session controller
      src/TermFarm2.Cli/     Termina terminal UI
      src/TermFarm2.Logic.InProcess/  in-process build of the C# guest, for debugging
```

## Typed game data (`model/termfarm2.wit`)

The game data that crosses the WIT boundary inside `structured-value` arenas is declared once in [`model/termfarm2.wit`](model/termfarm2.wit): the `command` and `event` variants, the `farm-view` response and the `crop-catalog` / `economy-config` static data packs. [`tools/wit-model-gen`](../../tools/wit-model-gen/README.md) generates typed codecs from it:

| Generated file | Used by |
| --- | --- |
| `gamelogic/logic/TermFarm2.Model.generated.cs` | The C# guest (decodes commands and data packs, encodes events and the farm view) |
| `model/TermFarm2.Model.generated.cs` (`TermFarm2.Model` project) | The .NET client and the static data packager |
| `frontend/rust/crates/client/src/model.generated.rs` | The Rust client |

The component still exports only `wasm-game-queue:core/guest-logic`, and `wit/game-queue.wit` is unchanged. `generate.ps1` passes `--binary`, so every record is a tightly packed binary blob (no field names on the wire) carried as the single `bytes-val` node of its `structured-value`; the layout is described in the [generator README](../../tools/wit-model-gen/README.md#binary-encoding---binary). The static data packs are about 6x smaller (the crops pack went from 1,817 to 241 bytes). The encoding is positional, so the guest, the clients and the data packs must be regenerated and rebuilt together, and queues or saves recorded before this change no longer decode. The guest's own `structured-state` snapshot is not part of the model and keeps its keyed encoding. After editing the WIT, run `pwsh model/generate.ps1` (needs Rust; on Windows dot-source `frontend/rust/env.ps1` first), then rebuild the guest. `generate.ps1 -Check` fails if a generated file is out of date.

## How the C# guest works

- `logic/` implements `wasm-game-queue:core/guest-logic` with `BytecodeAlliance.Componentize.DotNet`. The generated WIT bindings call into `GuestLogicExportsImpl`; rules live in `FarmSimulation.cs` / `Commands.cs`.
- The guest is a faithful port of the Rust TermFarm guest, including the SplitMix64/Xoshiro256** PRNG and domain-separated SHA-256 state hash. A test in `frontend/rust/crates/client/tests/` runs one command script against **both** guests and asserts the resulting farm views are identical (both examples use the same binary encoding).
- NativeAOT-LLVM components import WASI. `build.ps1` plugs [`tools/wasi-deterministic-stub`](../../tools/wasi-deterministic-stub) into the component with `wac`, leaving a component whose only import is the type-only `wasm-game-queue:core/types` interface, which satisfies the sandbox's zero-ambient-authority rule.
- The static data packs are written by the C# packager using the same generated model codecs as the guest and the clients; they are byte-for-byte identical to the packs written by the Rust packager in `termfarm` (same model, same binary encoding).

Guest-side notes learned the hard way under NativeAOT-LLVM (wasi-wasm):

- `uint.ToString()` / default interpolated-string number formatting does not terminate. Guest messages use the hand-written `MsgHandler` in `logic/Msg.cs`.
- The first guest call initializes the managed runtime and needs far more fuel than a Rust guest, so the Rust client's `InitSession` profile sets `fuel_per_call = 200,000,000` (see `frontend/rust/crates/client/src/controller.rs`). The profile is part of the recorded queue, so server replays use the same budget.
- SHA-256 is implemented in-guest (`logic/Sha256.cs`) so no platform crypto provider is needed.

## Quick Start

### Run the Rust ratatui terminal UI

```powershell
cd examples/termfarm2/frontend/rust
. ./env.ps1        # Windows only: discovers MSVC/Windows SDK library paths if LIB is unset
cargo run --release -p termfarm2-cli -- [options]
```

Options: `--new`, `--seed <u64>`, `--save <path>`, `--no-save`, `--paused`, `--artifacts <dir>`, `--help`. Artifacts are found automatically (or via `$TERMFARM2_ARTIFACTS`). Saves are portable `.wgqi` archives shared with the session controller.

Keys: `F1-F4`/`Tab` tabs, `1/2/3` buy (`Shift` x5), `[`/`]` select seed, `P` plant, `H` harvest, `S` sell, `N` buy plot, `R` rotate market, `Space` pause, `M`/`W`/`T` time warp (+1m / +5m / +rotation), `V` server replay validation, `O` live-ops overlay, `C` snapshot, `X` new farm, `Q` quit.

### Run the .NET Termina terminal UI (C# guest on the .NET runtime)

```powershell
dotnet run --project examples/termfarm2/frontend/dotnet/src/TermFarm2.Cli/TermFarm2.Cli.csproj -- [options]
dotnet test examples/termfarm2/frontend/dotnet/TermFarm2.slnx
```

Same front-end as `termfarm/dotnet` (Termina TUI, same keys), but it hosts the C# `termfarm2` component on `runtimes/dotnet`. Its `InitSession` profile uses the same 200,000,000 fuel per call as the Rust client.

#### Debugging the C# game logic (in-process guest)

`--in-process-guest` (or the *TermFarm2.Cli (in-process guest, debuggable)* launch profile) runs the live session's game logic as ordinary .NET code instead of `termfarm2_logic.wasm`, so breakpoints in `gamelogic/logic/*.cs` are hit. `src/TermFarm2.Logic.InProcess` compiles those same source files (linked, not copied) and imports the shared [`WasmGameQueue.Guest.InProcess.targets`](../../runtimes/dotnet/guest/WasmGameQueue.Guest/InProcess/WasmGameQueue.Guest.InProcess.targets). That file generates the WIT types and adds the game-agnostic `InProcessGuestInstance` adapter, which `WasmGameQueue.Runtime.Sandbox.InProcessGuestSandboxFactory` loads. Each guest instance is loaded into its own `AssemblyLoadContext` because the guest keeps state in static fields.

This mode is for debugging only: there are no fuel or memory limits, it always runs the current source whatever `LoadLogic` digest was recorded, and NativeAOT-LLVM-only problems won't show up. Server validation (`V`) still replays on the sandboxed artifact, and a test checks that both paths produce identical transcripts.

### Run the tests (Rust runtime executes the C# component)

```powershell
cd examples/termfarm2/frontend/rust
. ./env.ps1
cargo test
```

### Rebuild the C# game logic and artifacts

Requires the .NET SDK, plus `Microsoft.NET.ILLink.Tasks`, the NativeAOT-LLVM packs and the WASI SDK that `componentize-dotnet` downloads on first build (see [`nuget.config`](gamelogic/nuget.config)).

```powershell
pwsh -NoProfile -File examples/termfarm2/gamelogic/build.ps1
```
