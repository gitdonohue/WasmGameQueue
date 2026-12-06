# TermFarm web front-end

TermFarm in the browser. The `termfarm-client` session controller (the same one the Rust CLI uses) runs on the [WasmGameQueue browser runtime](../../../../runtimes/web/README.md), compiled to WebAssembly with `wasm-bindgen`. It loads the same `artifacts/` (game logic component, static data packs, catalog), and the game logic runs on the browser's WebAssembly engine.

- `src/lib.rs`: the `TermFarmWeb` class exposed to JavaScript.
- `www/worker.js`: hosts the session in a Web Worker and downloads the artifacts.
- `www/main.js`, `index.html`, `style.css`: the UI. It has Farm, Barn, Market and Queue & validation tabs, uses the same keys as the CLIs, and offers time warps, live-ops overlays, snapshots and server validation. The session autosaves to `localStorage` as a `.wgqi` archive, and you can export it or import one.

`.wgqi` archives work on every host: a session exported from the browser replays on the native Rust and .NET runtimes, and the reverse also works.

## Build and run locally

Needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the version in `Cargo.lock` (on `PATH`, or in `WASM_BINDGEN`).

```powershell
examples/termfarm/build-web.bat          # or: pwsh examples/termfarm/frontend/web/build.ps1
python -m http.server -d examples/termfarm/frontend/web/dist 8000
node examples/termfarm/frontend/web/tests/smoke.mjs   # headless check of the built site
```

## GitHub Pages

`.github/workflows/pages.yml` builds the site, runs the tests and deploys it on every push to `master` that touches the example or the runtimes. To turn it on, open the repository settings, go to **Pages > Build and deployment > Source** and choose **GitHub Actions**. The site is then served at `https://<owner>.github.io/WasmGameQueue/termfarm/`.
