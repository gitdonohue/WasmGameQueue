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
    crates/client/             session controller + checkpointed replay timeline over runtimes/rust
    crates/session/            wasm-bindgen API for the Web Worker
    crates/ui/                 isometric canvas UI, HUD, input, persistence (Rust)
    www/                       HTML shell, CSS and the worker bootstrap
    tests/smoke.mjs            Node smoke test against the built site
    tests/crosscheck.mjs       Browser replay of a native soak upload
    tests/make-demo.mjs        Regenerates the bundled demo replay
    www/replays/demo.wgqi      Portable demo replay shipped with the site
  tools/                       boswars-tools: headless validator + deterministic bot/soak runner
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

cd ../../tools
cargo test
cargo run --release -- soak --minutes 5 --seed 42 --out soak-out
cd ../frontend/web
node tests/crosscheck.mjs ../../tools/soak-out   # compare browser vs native hashes
```

The native client tests run the same component on Wasmtime (including server replay validation and both directions of replay seeking). The Node smoke test runs the browser-runtime build of the session controller, plays a short game, applies a live-ops overlay, validates the queue, replays both the portable archive and the compact upload, seeks the replay timeline forward and backward, and checks the bundled demo replay. The tool tests spawn the validator as a separate process.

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
| `F1` / `F2` / `F3` | Battle / Queue & validation / Replay |
| In Replay: **Open replay**, timeline, `Space` | Load a `.wgqi` archive or upload, scrub, play/pause |
| **🎬 Watch replay** / **This session** | Open the session you are playing in the replay viewer, no file needed |
| **🎞 Demo replay** | Play the portable demo replay bundled with the site |

Gold is mined by workers and delivered to the HQ or a Supply Depot. Oil requires an **Oil Derrick** built on an oil field; it pumps automatically. Build a Barracks for infantry and a Factory for tanks (tanks cost oil). The enemy sends increasing waves, and the game ends when either HQ falls. Turrets defend automatically.

## WasmGameQueue integration

The front-end never executes game rules. Every order is a typed domain command appended to the `WGQI` queue; the WASM component computes the resulting state and a complete **game view** in one Canonical ABI call.

- **Deterministic simulation** — 10 ticks/second, fixed-point unit positions, grid A* with tie-breaks, SplitMix64/Xoshiro256** map generation, and a guest-computed SHA-256 of the full dynamic state.
- **Tick-complete queue** — every simulation tick records exactly one `AdvanceClock` command; player orders are typed `DomainCommand` envelopes at the current tick. Selection, camera, hover and rendering remain client-local.
- **Next-event horizon** — while anything moves, produces, builds, pumps or fights, the guest schedules the next tick. When the battlefield is completely idle it schedules only the next enemy wave, so the host makes zero WASM calls in idle spans even though the clock command is still recorded.
- **Typed game data** — `model/boswars.wit` declares commands, events, the isometric view (`tiles`, `units`, `buildings`, `resources`, `effects`, catalogs) and the complete snapshot state. `model/generate.ps1` generates the Rust guest codec, the Rust host codec and a JavaScript test decoder with `wit-model-gen --binary`.
- **Live-ops** — `Veteran Arsenal` (see [Bos Wars](https://codeberg.org/boswars/boswars) faction upgrades) unlocks the Mammoth Tank and upgrades tanks mid-session; `Fortified Line` strengthens turrets; `Oil Rush` changes pumping; `Training Ceasefire` suspends enemy waves for deterministic long economy/horizon runs. They are static data packs applied in-band with `LoadStaticData` and are replayed from the same command stream.
- **Two export formats** — *Archive* downloads a portable `.wgqi` containing commands plus bundled logic and static data for save/load and cross-runtime replay. *Server upload* downloads a compact `.wgqi` containing command envelopes only. The archive and upload are separate downloads; the UI reports the size of each.
- **IndexedDB autosave** — long sessions create thousands of queue frames, so browser autosave uses an IndexedDB `sessions/autosave` record rather than the small synchronous localStorage quota. File export/import remains the portable path.
- **Local server-style validation** — *Validate locally* replays only the compact command envelopes on a fresh sequencer with this browser's trusted catalog and compares the final state and transcript hashes bit-for-bit. It is a local replay, not a call to the recording client's sequencer.
- **Replay viewer** — the *Replay* tab opens a portable archive or a compact upload. **Watch replay** and **This session** feed the live session's recorded commands straight into the viewer with no file exchange, and a portable **Demo replay** is bundled so the web build has something to watch immediately. The timeline keeps one sequencer alive for forward seeking and captures a snapshot checkpoint every 500 ticks, so scrubbing backwards resumes from the nearest checkpoint instead of replaying from tick zero. Long scrubs are sliced in the worker, and replay commands never enter the live session's queue.
- **Headless validator** — `boswars-tools validate` performs the same check in a separate native process: it rejects bundled artifacts, verifies every referenced logic/static-data digest against the catalog, and exits non-zero on state or transcript divergence.
- **Browser runtime note** — the session runs in a Web Worker because the browser sandbox compiles the component synchronously; the Rust UI on the main thread only decodes the view and draws it.

## Headless validation and stress runs

`tools/` is a standalone native Rust binary, `boswars-tools`, built on the same session controller and runtime as the browser:

```powershell
cd examples/boswars/tools

# Validate a compact upload against a trusted artifact directory in a separate process.
cargo run --release -- validate soak-out\session.upload.wgqi `
  --artifacts ..\artifacts --json `
  --expect-state <64-hex-state-digest> --expect-transcript <64-hex-transcript-digest>

# Deterministic bot: normal, swarm, idle or peaceful; writes archive, upload and report.json.
cargo run --release -- soak --minutes 30 --seed 42 --out soak-out
cargo run --release -- soak --minutes 120 --seed 42 --scenario peaceful --out soak-long

# The planned matrix: three 30-minute seeds, a 2-hour peaceful run, a swarm run and an idle
# ceasefire run. --quick runs a shortened version.
cargo run --release -- matrix --out soak-matrix
```

`validate` rejects any upload that embeds artifacts, preflights every referenced logic and static-data digest against the trusted catalog, and replays the queue on a fresh native sequencer. It prints a JSON report with command/tick/event-step/byte counts, replay time, state and transcript hashes, expected hashes, faults and mismatches; it exits non-zero on divergence. `soak` launches `validate` as a separate process, matching the server trust boundary, and writes a report containing client and validator digests.

The bot drives the same public `SessionController` API as the browser: it mines and delivers gold, builds depots/barracks/factories/turrets/derricks, queues workers and armies, sets rally points and issues defensive attack-moves. `idle` applies the ceasefire overlay and records clocks with zero guest event calls; `peaceful` keeps the full economy running under ceasefire for long-queue storage and IndexedDB-size stress.

### Cross-runtime check

```powershell
cd examples/boswars/frontend/web
node tests/crosscheck.mjs ../../tools/soak-out
```

This loads the native compact upload in the browser runtime against the built site's catalog and compares the final state digest, transcript digest and command count with the native report. It then runs the browser's own server-style replay as a second check.

### Recorded matrix

A local Windows run of `matrix --out soak-matrix` (release build) completed the full planned matrix. The 2-hour run intentionally uses `peaceful`: the economy and queue run under the ceasefire overlay so the full 72,000-tick command log is exercised; the 30-minute normal/swarm runs cover combat. All runs matched the standalone validator bit-for-bit, and the same uploads were replayed on the browser runtime.

| Run | Seed | Ticks | Commands | Event steps | Guest calls/s (est.) | Upload bytes | Archive bytes | Replay ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| normal 30m | 42 | 18,000 | 36,562 | 18,000 | 20.3 | 1,408,705 | 1,681,334 | 3,946 |
| normal 30m | 43 | 18,000 | 36,704 | 18,000 | 20.4 | 1,419,399 | 1,692,028 | 3,707 |
| normal 30m | 44 | 18,000 | 36,534 | 17,949 | 20.3 | 1,407,455 | 1,680,084 | 3,779 |
| peaceful 120m | 42 | 72,000 | 112,725 | 38,066 | 10.9 | 3,801,270 | 4,073,899 | 5,978 |
| swarm 30m | 42 | 18,000 | 36,852 | 17,996 | 20.5 | 1,430,052 | 1,702,681 | 2,644 |
| idle 10m | 42 | 6,000 | 6,008 | 0 | 0.01 | 126,595 | 399,224 | 337 |

The idle run is the horizon test: 6,000 recorded `AdvanceClock` commands with zero guest event steps and only 7 estimated guest calls (initialization and static data). Each `report.json` also records the autonomous event count, rejected commands, units/buildings at the end, archive/upload sizes, guest-call estimate and replay time. Performance is recorded, not hard-gated; determinism and artifact integrity are hard-gated. The validator's default `fuel_per_call` was raised to 200,000,000 for BosWars long-session views and state hashes; the value is recorded in `InitSession`, so browser, native soak and validator use the same budget.

## Game logic highlights

- 40×32 procedural isometric map with grass, dirt, forests, water, rock, gold fields and oil fields. The map is generated deterministically from the session seed and kept connected by carving roads where needed.
- Workers mine gold and build; infantry, battle tanks and (with live-ops) Mammoth tanks fight. Unit supply, depot supply cap, production queues, rally points and construction progress are all guest state.
- Enemy waves spawn from the enemy HQ, path toward your base, and engage player units and defences. Turrets acquire targets automatically.
- Fog of war is stored in the snapshot as explored tiles; the view omits enemy units outside current vision.
- `compute_state_hash` hashes the entire dynamic `simulation-state` record, and `export-state` / `import-state` round-trip it through the queue's snapshot protocol.

## Front-end notes

- `crates/ui` is the whole UI: a `web-sys` canvas renderer with isometric terrain, procedurally drawn units/buildings, health bars, selection rings, order effects, fog, a minimap, a command panel, a build palette, production queues, a battle log, a queue/validation page and a replay viewer. There is no JavaScript UI logic.
- `www/worker.js` is only a small transport: it downloads the catalog, instantiates `crates/session`, runs the 100 ms clock and forwards JSON/typed-array messages. `www/main.js` just instantiates the UI wasm. The replay timeline itself lives in Rust (`crates/client/src/replay.rs`); the worker only slices long seeks.
- The UI decodes `GameView` with the generated Rust codec and interpolates unit positions between the 10 Hz simulation updates.
- IndexedDB autosave was verified with the 4,073,899-byte 2-hour archive: importing it produced a 4,076,559-byte `sessions/autosave` record and a reload resumed the replayed queue.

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
