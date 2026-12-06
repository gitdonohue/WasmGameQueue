# BosWars Web — WasmGameQueue Example 3

**▶ [Play it online](https://gitdonohue.github.io/WasmGameQueue/boswars/)**

**License:** [GPL-2.0-only](LICENSE), compatible with Bos Wars. This is an independent example
inspired by Bos Wars; it contains no Bos Wars code or assets. See [NOTICE.md](NOTICE.md) for the
Bos Wars attribution and the scope of this license.

A compact, playable browser real-time strategy game in the spirit of [Bos Wars](https://codeberg.org/boswars/boswars), built to show a **Rust game-logic component**, a **Rust front-end**, and the WasmGameQueue browser runtime working together.

Everything is original code and procedural art. The example borrows Bos Wars' genre and command style (harvest gold, pump oil, build a base, train an army, destroy the enemy HQ); it contains no Bos Wars assets.

| Part | Language / technology |
| --- | --- |
| Game logic (WebAssembly Component) | **Rust**, `wit-bindgen`, `wasm32-unknown-unknown` |
| Static balance data and live-ops overlays | **Rust** (`gamelogic/data`) |
| Browser front-end | **Rust**: `web-sys` + `wasm-bindgen` canvas renderer, HUD, input, persistence |
| Session controller | **Rust**, running in a Web Worker on `runtimes/web` |
| Typed game data | `model/boswars.wit` → Rust guest/host codecs and a JavaScript decoder for tests |

## Layout

```text
examples/boswars/
  model/                       boswars.wit + generate.ps1 (wit-model-gen)
  gamelogic/                   100% Rust
    logic/                     boswars-logic  -> boswars_logic.wasm (WASM Component)
    data/                      boswars-data   -> canonical WGQ-VAL packs
    packager/                  boswars-packager -> artifacts/
    build.ps1                  Build and package everything
  artifacts/                   Checked-in logic component, data packs and catalog.json
  frontend/web/                Rust front-end workspace
    crates/model/              generated Rust host codecs
    crates/client/             session controller over runtimes/rust (native tests)
    crates/session/            wasm-bindgen API for the Web Worker
    crates/ui/                 isometric canvas UI, HUD, input, persistence (Rust)
    www/                       HTML shell, CSS and the worker bootstrap
    tests/smoke.mjs            Node smoke test against the built site
```

## Run it

Needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the version in `frontend/web/Cargo.lock` on `PATH` (or `WASM_BINDGEN` set). On Windows, `build.ps1` discovers MSVC/Windows SDK library paths automatically.

```powershell
pwsh examples/boswars/gamelogic/build.ps1       # rebuild the game component and packs (optional)
pwsh examples/boswars/frontend/web/build.ps1    # build the site into frontend/web/dist
python -m http.server -d examples/boswars/frontend/web/dist 8000
```

Open `http://localhost:8000/`. The checked-in `artifacts/` are enough for the front-end build; the first command is only needed after changing the game logic or balance.

### Tests

```powershell
cd examples/boswars/frontend/web
. ./env.ps1
cargo test -p boswars-client
node tests/smoke.mjs             # after build.ps1
```

The native client tests run the same component on Wasmtime (including server replay validation). The Node smoke test runs the browser-runtime build of the session controller, plays a short game, applies a live-ops overlay, validates the queue and replays the exported archive.

## How to play

You command the blue force in the lower-left; the red force holds the upper-right. Fog of war hides unexplored ground.

| Input | Action |
| --- | --- |
| Left click / drag | Select a unit or building / box-select units |
| Right click | Context order: enemy = attack, gold field = mine, ground = move |
| Select building, right click ground | Set its rally point |
| `A`, then left click | Attack-move selected combat units |
| `S` | Stop selected units |
| `H` | Send selected workers to the nearest gold field |
| Select workers → **Construction** | Place a Depot, Barracks, Factory, Turret or Oil Derrick |
| Select a completed HQ/Barracks/Factory → **Production** | Queue units |
| `Space` | Pause / resume |
| `1`–`4` | Simulation speed 1× / 2× / 4× / 8× |
| Arrow keys, wheel, middle-drag | Pan and zoom |
| `V` / `C` / `X` | Validate, snapshot, new battle |
| `F1` / `F2` | Battle / Queue & validation |

Gold is mined by workers and delivered to the HQ or a Supply Depot. Oil requires an **Oil Derrick** built on an oil field; it pumps automatically. Build a Barracks for infantry and a Factory for tanks (tanks cost oil). The enemy sends increasing waves, and the game ends when either HQ falls. Turrets defend automatically.

## WasmGameQueue integration

The front-end never executes game rules. Every order is a typed domain command appended to the `WGQI` queue; the WASM component computes the resulting state and a complete **game view** in one Canonical ABI call.

- **Deterministic simulation** — 10 ticks/second, fixed-point unit positions, grid A* with tie-breaks, SplitMix64/Xoshiro256** map generation, and a guest-computed SHA-256 of the full dynamic state.
- **Next-event horizon** — while anything moves, produces, builds, pumps or fights, the guest schedules the next tick. When the battlefield is completely idle it schedules only the next enemy wave, so the host makes zero WASM calls in idle spans.
- **Typed game data** — `model/boswars.wit` declares commands, events, the isometric view (`tiles`, `units`, `buildings`, `resources`, `effects`, catalogs) and the complete snapshot state. `model/generate.ps1` generates the Rust guest codec, the Rust host codec and a JavaScript test decoder with `wit-model-gen --binary`.
- **Live-ops** — `Veteran Arsenal` (see [Bos Wars](https://codeberg.org/boswars/boswars) faction upgrades) unlocks the Mammoth Tank and upgrades tanks mid-session; `Fortified Line` strengthens turrets; `Oil Rush` changes pumping. They are static data packs applied in-band with `LoadStaticData` and are replayed from the same command stream.
- **Portable sessions** — the UI autosaves a `.wgqi` archive to `localStorage` and can export/import one. The archive bundles the logic component and data packs, so it replays on any WasmGameQueue host.
- **Server validation** — the *Validate* button uploads only the compact command envelopes to a fresh sequencer with a trusted catalog and compares the final state and transcript hashes bit-for-bit.
- **Browser runtime note** — the session runs in a Web Worker because the browser sandbox compiles the component synchronously; the Rust UI on the main thread only decodes the view and draws it.

## Game logic highlights

- 40×32 procedural isometric map with grass, dirt, forests, water, rock, gold fields and oil fields. The map is generated deterministically from the session seed and kept connected by carving roads where needed.
- Workers mine gold and build; infantry, battle tanks and (with live-ops) Mammoth tanks fight. Unit supply, depot supply cap, production queues, rally points and construction progress are all guest state.
- Enemy waves spawn from the enemy HQ, path toward your base, and engage player units and defences. Turrets acquire targets automatically.
- Fog of war is stored in the snapshot as explored tiles; the view omits enemy units outside current vision.
- `compute_state_hash` hashes the entire dynamic `simulation-state` record, and `export-state` / `import-state` round-trip it through the queue's snapshot protocol.

## Front-end notes

- `crates/ui` is the whole UI: a `web-sys` canvas renderer with isometric terrain, procedurally drawn units/buildings, health bars, selection rings, order effects, fog, a minimap, a command panel, a build palette, production queues, a battle log and a queue/validation page. There is no JavaScript UI logic.
- `www/worker.js` is only a small transport: it downloads the catalog, instantiates `crates/session`, runs the 100 ms clock and forwards JSON/typed-array messages. `www/main.js` just instantiates the UI wasm.
- The UI decodes `GameView` with the generated Rust codec and interpolates unit positions between the 10 Hz simulation updates.

## License and attribution

`examples/boswars/` is licensed under the **GNU General Public License version 2 only**
(`GPL-2.0-only`). The full license text is in [`LICENSE`](LICENSE); [`NOTICE.md`](NOTICE.md)
records the Bos Wars attribution, why version 2 only is used, and which files are covered.

Bos Wars is Copyright (C) 2004–2023 Tina Petersen Jensen, Francois Beerten et al. and is free
software under the GNU GPL. The Bos Wars project distributes the game as a whole under GPL version
2 only (the Stratagus engine does not permit later versions), so this example is also version 2
only. Its unit, building and terrain art is original procedural geometry drawn by the Rust
front-end; no Bos Wars graphics, sounds, maps, scripts, code or other assets are included. The
mechanic and command style are inspired by Bos Wars, with grateful attribution.

- Bos Wars copyright and licensing: <https://codeberg.org/boswars/boswars/src/branch/master/COPYRIGHT.txt>
- Bos Wars project: <https://codeberg.org/boswars/boswars> · <https://www.boswars.org>

Hand-written source files carry `SPDX-License-Identifier: GPL-2.0-only` headers. Generated codecs
are covered by the same license through the WIT model and [`NOTICE.md`](NOTICE.md).

## GitHub Pages

The root workflow builds both web examples; BosWars is deployed at `https://<owner>.github.io/WasmGameQueue/boswars/` alongside TermFarm.
