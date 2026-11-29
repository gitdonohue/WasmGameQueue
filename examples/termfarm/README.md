# TermFarm — WasmGameQueue Example Game

An end-to-end idle farming game built on **WasmGameQueue**, adapting the game mechanics and crop/market balance of [**indium114/termfarm**](https://github.com/indium114/termfarm) into a multi-language WebAssembly Component architecture:

- **Guest Game Logic (`examples/termfarm/rust/logic/`)**: Authored in **Rust** (`wasm32-unknown-unknown` + `wit-bindgen`) implementing [`wit/game-queue.wit`](../../wit/game-queue.wit) (`wasm-game-queue:core@0.1.0`) with zero ambient WASI or host function imports, compiled into [`artifacts/termfarm_logic.wasm`](artifacts/termfarm_logic.wasm).
- **In-Band Static Data (`TermFarmStaticData.cs`)**: All 13 `termfarm` crops (`wheat`, `carrot`, `corn`, `potato`, `tomato`, `strawberry`, `grape`, `watermelon`, `broccoli`, `avocado`, `mango`, `cantaloupe`, `lemon`) and economy/plot/market parameters are delivered at runtime via `LoadStaticData` queue commands—plus an in-app **Harvest Festival** `DataLoadMode.Overlay` live-ops patch that adds `🎃 pumpkin` and boosts seasonal crop prices mid-session without recompiling `.wasm`.
- **Next-Event Sparse Fast-Forwarding**: Every command and autonomous step returns `event-schedule::after-ticks(delta)` pointing to the earliest maturing crop or 4-hour (`14,400`s) market rotation. Live 1 Hz client ticks make **zero** WASM calls on idle seconds, and server validation replays hours of offline play in milliseconds.
- **Front-End UI (`examples/termfarm/dotnet/src/TermFarm.App/`)**: Native `.NET 10` **Windows App SDK (WinUI 3)** unpackaged desktop app with **Farm**, **Inventory**, **Rotating Market**, and **Queue & Server Validation** tabs, keyboard shortcuts (`H`, `N`, `S`, `R`, `1`/`2`/`3`), time-warp controls (`+1m`, `+5m`, `+20m`, `+4h`), automatic `.wgqi` session persistence, and one-click clean-room server replay verification.

## Quick Start

### Run the Windows App SDK (WinUI 3) Desktop Game

```powershell
dotnet run --project examples/termfarm/dotnet/src/TermFarm.App/TermFarm.App.csproj
```

### Run End-to-End Integration Tests (Rust WASM Component + .NET Runtime)

```powershell
dotnet test examples/termfarm/dotnet/tests/TermFarm.Tests/TermFarm.Tests.csproj
```

### Rebuild the Rust WebAssembly Component (`termfarm_logic.wasm`)

A pre-compiled `artifacts/termfarm_logic.wasm` is included. After editing `examples/termfarm/rust/logic/src/lib.rs`, rebuild and re-encode the component with:

```powershell
pwsh -NoProfile -File examples/termfarm/rust/build-component.ps1
```
