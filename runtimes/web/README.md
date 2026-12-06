# WasmGameQueue browser runtime (`runtimes/web`)

Runs WasmGameQueue sessions inside a web page. It reuses the Rust runtime (`runtimes/rust`: protocol, sequencer, artifact store, catalog), built for `wasm32-unknown-unknown` without Wasmtime (`default-features = false`), and adds `BrowserComponentSandboxFactory`, a `GameComponentSandboxFactory` that runs game logic components on the browser's own WebAssembly engine.

## How the sandbox works

Browsers cannot run WebAssembly components directly, so the sandbox does what a Component Model host would do for the fixed `wit/game-queue.wit` contract:

1. Validates the component with the same `WasmDeterministicValidator` as the native runtimes (no WASI/host imports, no shared memory).
2. Extracts the component's single core module, compiles it with `WebAssembly.Module` and instantiates it with no imports.
3. Implements the Canonical ABI on the host side (`src/abi.rs`: layout, flattening, `cabi_realloc` lowering, lifting, `cabi_post_*` cleanup, UTF-8 strings), with the WIT types and protocol conversions in `src/wit.rs`.

The browser front-ends of [TermFarm](../../examples/termfarm/frontend/web/README.md) and [BosWars Web](../../examples/boswars/README.md) use it. A session recorded in the browser replays on the native Rust runtime with the same transcript hash.

## Limits

- **Run it in a Web Worker.** The sequencer API is synchronous, and browsers only compile modules larger than 4 KiB synchronously off the main thread.
- **Single core module, zero imports.** Components built by `wit-bindgen` from `wasm32-unknown-unknown` (such as TermFarm's Rust logic) qualify. Components with adapter or stub modules (such as the NativeAOT-LLVM C# logic of `termfarm2`) are rejected with `ComponentInstantiationFailed`.
- **No fuel and no stack limit.** Browsers do not expose them, so `fuel_per_call` and `max_wasm_stack_bytes` are ignored. `max_linear_memory_pages` is checked after every call.
- **No NaN canonicalization.** Browsers keep the NaN bits the CPU produces. Guest logic must keep NaN out of its state to stay deterministic across hosts.

## Use

```toml
[dependencies]
wasm-game-queue-web = { path = "runtimes/web" }
```

```rust
use std::rc::Rc;
use wasm_game_queue_web::{BrowserComponentSandboxFactory, runtime::{QueueSequencer, QueueSequencerOptions}};

let sequencer = QueueSequencer::new(artifact_store, Rc::new(BrowserComponentSandboxFactory::new()), QueueSequencerOptions::default());
```

`cargo test` runs the Canonical ABI unit tests natively.
