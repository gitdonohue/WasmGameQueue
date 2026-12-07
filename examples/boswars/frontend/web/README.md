# BosWars web front-end

The Rust browser front-end for [BosWars Web](../../README.md), licensed under
[GPL-2.0-only](../../LICENSE) with the Bos Wars attribution in [NOTICE.md](../../NOTICE.md).
Two Rust WASM modules are built here:

- `crates/ui` (`boswars-web`) — the main-thread isometric canvas renderer, HUD, input and persistence, using `web-sys`.
- `crates/session` (`boswars-session`) — the Web Worker session controller on the [WasmGameQueue browser runtime](../../../../runtimes/web/README.md).

`crates/client` is the shared, game-data-free session controller and checkpointed replay timeline used by native tests, and `crates/model` holds the typed codecs generated from [`../../model/boswars.wit`](../../model/boswars.wit). `www/worker.js` is only the worker transport; `www/main.js` only instantiates the UI wasm.

```powershell
pwsh build.ps1
python -m http.server -d dist 8000
node tests/smoke.mjs
node tests/crosscheck.mjs <native-soak-run-dir>
node tests/make-demo.mjs         # regenerate www/replays/demo.wgqi from a fresh session
```

Autosave uses IndexedDB (`boswars-web` / `sessions` / `autosave`), not localStorage; explicit archive export/import remains the portable path. The Queue & validation page exposes archive and compact-upload sizes, replay time, hashes and a prominent divergence warning. The Replay page opens either a portable archive or a compact upload as a read-only timeline with play/pause, speed, scrubbing and ±50-tick steps; **Watch replay** plays the current session without exporting a file, and **Demo replay** plays the portable replay bundled at `www/replays/demo.wgqi`. Backward seeks resume a 500-tick snapshot checkpoint instead of replaying from zero. `tests/crosscheck.mjs` replays a native `boswars-tools soak` upload on the browser runtime and compares state/transcript hashes.

The build needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the version in `Cargo.lock` (on `PATH` or in `WASM_BINDGEN`). See the [example README](../../README.md) for the game rules, model generation and the full test suite.
